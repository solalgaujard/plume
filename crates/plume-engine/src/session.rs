//! One dictation: receives the audio as it comes, cuts it at silences and transcribes each chunk while the person is
//! still speaking. At the end only the last chunk is left.
//!
//! Two workers run behind a session: the transcription and the clean-up, so that one chunk can be cleaned while the
//! next is transcribed.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

use plume_core::lang::Lang;
use plume_core::settings::{Settings, Style};
use plume_core::{chunker, names, text_rules, unicode};
use plume_speech::{Hints, Word, SAMPLE_RATE};

use crate::cleanup::{self, CleanOutcome, CleanRequest, LlmSource};
use crate::recordings::{Recordings, Writer};
use crate::transcriber::Transcribe;

/// A chunk is cut between 20 and 29 s of speech, at the longest silence found after its 14th second.
const MIN_CHUNK: usize = 20 * SAMPLE_RATE;
const MAX_CHUNK: usize = 29 * SAMPLE_RATE;
const CUT_SEARCH_FROM: usize = 14 * SAMPLE_RATE;

#[derive(Clone, Debug)]
pub struct DictationContext {
    pub settings: Settings,
    pub style: Style,
    pub app_name: String,
    pub app_id: String,
    /// Command mode: no AI clean-up of the instruction itself.
    pub command: bool,
    /// Title of the window when the dictation started (for the spelling of names).
    pub window_title: String,
    /// Short identifier of the dictation, to follow it in the log.
    pub sid: String,
    /// Language of the messages shown to the user.
    pub interface: Lang,
}

impl DictationContext {
    pub fn use_ai(&self) -> bool {
        !self.command && self.settings.ai_enabled(self.style)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DictationResult {
    pub raw: String,
    pub text: String,
    pub seconds: f64,
    pub chunks: usize,
    pub failed: bool,
    /// What the AI did: "appliquée", "écartée (reason)"…; empty when it was not used.
    pub ai: String,
    pub ai_problem: bool,
    /// The recording kept (none for a re-transcription).
    pub audio: Option<PathBuf>,
    /// Wait after the end of speech: what was left to transcribe, then what was left to clean up.
    pub transcription_wait: f64,
    pub ai_wait: f64,
}

/// The services a session works with.
#[derive(Clone)]
pub struct Services {
    pub transcriber: Arc<dyn Transcribe>,
    pub llms: Arc<dyn LlmSource>,
    /// Tells the words of the language from the names (see `names::restore`).
    pub is_ordinary: fn(&str) -> bool,
}

/// A chunk after the rules and the optional AI, with what the AI did.
pub type CleanedChunk = (String, Option<CleanOutcome>);

struct Buffer {
    samples: Vec<f32>,
    committed: usize,
    last_check: usize,
    writer: Option<Writer>,
    /// Open while chunks can still be submitted.
    submit: Option<Sender<Vec<f32>>>,
}

pub struct DictationSession {
    pub ctx: Arc<DictationContext>,
    buffer: Mutex<Buffer>,
    cancelled: Arc<AtomicBool>,
    transcription: Mutex<Option<JoinHandle<Vec<Option<String>>>>>,
    cleaning: Mutex<Option<JoinHandle<Vec<CleanedChunk>>>>,
}

impl DictationSession {
    /// `recordings`: where the audio is saved while speaking; `None` for a re-transcription.
    pub fn new(ctx: DictationContext, services: Services, recordings: Option<&Recordings>) -> DictationSession {
        let ctx = Arc::new(ctx);
        let cancelled = Arc::new(AtomicBool::new(false));
        let (audio_tx, audio_rx) = mpsc::channel::<Vec<f32>>();
        let (heard_tx, heard_rx) = mpsc::channel::<Option<Vec<Word>>>();

        let transcription = {
            let (ctx, cancelled, transcriber) = (ctx.clone(), cancelled.clone(), services.transcriber.clone());
            std::thread::spawn(move || transcribe_chunks(audio_rx, heard_tx, &ctx, &cancelled, transcriber.as_ref()))
        };
        let cleaning = {
            let (ctx, cancelled) = (ctx.clone(), cancelled.clone());
            std::thread::spawn(move || clean_chunks(heard_rx, &ctx, &cancelled, &services))
        };
        DictationSession {
            ctx,
            buffer: Mutex::new(Buffer {
                samples: Vec::new(),
                committed: 0,
                last_check: 0,
                writer: recordings.and_then(Recordings::writer),
                submit: Some(audio_tx),
            }),
            cancelled,
            transcription: Mutex::new(Some(transcription)),
            cleaning: Mutex::new(Some(cleaning)),
        }
    }

    fn buffer(&self) -> std::sync::MutexGuard<'_, Buffer> {
        self.buffer.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Seconds of audio received so far.
    pub fn duration(&self) -> f64 {
        self.buffer().samples.len() as f64 / SAMPLE_RATE as f64
    }

    /// Called from the audio thread with each block of 16 kHz mono samples.
    pub fn append(&self, samples: &[f32]) {
        if self.cancelled.load(Ordering::Relaxed) {
            return;
        }
        let mut b = self.buffer();
        if let Some(writer) = b.writer.as_mut() {
            writer.append(samples);
        }
        b.samples.extend_from_slice(samples);
        // Look for a cut four times a second, once there is enough speech for a chunk.
        if b.samples.len() - b.last_check < SAMPLE_RATE / 4 {
            return;
        }
        b.last_check = b.samples.len();
        let pending = b.samples.len() - b.committed;
        if pending < MIN_CHUNK {
            return;
        }
        let (from, to) = (b.committed + CUT_SEARCH_FROM, b.samples.len());
        if let Some(cut) = chunker::find_cut(&b.samples, from, to, pending >= MAX_CHUNK) {
            let chunk = b.samples[b.committed..cut].to_vec();
            b.committed = cut;
            if let Some(submit) = &b.submit {
                let _ = submit.send(chunk);
            }
        }
    }

    /// Throws the dictation away: nothing more is transcribed and the recording is deleted.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
        let mut b = self.buffer();
        b.submit = None;
        if let Some(writer) = b.writer.take() {
            writer.discard();
        }
    }

    /// Ends the dictation and waits for its text. `suffix` is added to the name of the recording kept
    /// ("_annulee" for a cancelled dictation that is long enough to keep).
    pub fn finish(&self, suffix: &str) -> DictationResult {
        let started = Instant::now();
        let (count, audio) = {
            let mut b = self.buffer();
            if b.samples.len() > b.committed {
                let rest = b.samples[b.committed..].to_vec();
                b.committed = b.samples.len();
                if let Some(submit) = &b.submit {
                    let _ = submit.send(rest);
                }
            }
            b.submit = None; // closes the queue: the workers finish what they have and stop
            let audio = b.writer.take().and_then(|w| w.finish(suffix));
            (b.samples.len(), audio)
        };
        let raws: Vec<Option<String>> = join(&self.transcription);
        let transcription_wait = started.elapsed().as_secs_f64();
        let cleans: Vec<CleanedChunk> = join(&self.cleaning);
        let ai_wait = started.elapsed().as_secs_f64() - transcription_wait;

        let failed = raws.iter().any(Option::is_none);
        let raw_parts: Vec<&str> = raws.iter().flatten().map(String::as_str).collect();
        let text_parts: Vec<&str> = cleans.iter().map(|(text, _)| text.as_str()).collect();
        let outcomes: Vec<&CleanOutcome> = cleans.iter().filter_map(|(_, o)| o.as_ref()).collect();
        let problem = outcomes.iter().find(|o| !o.is_applied());
        let ai = match (outcomes.is_empty(), problem) {
            (true, _) => String::new(),
            (false, Some(problem)) => problem.note(),
            (false, None) => "appliquée".to_string(),
        };
        let text = text_rules::join_chunks(&text_parts);
        log::info!(
            "dictation {} transcribed: {}s of audio, {} chunks, failed {}, ai {}, {} chars",
            self.ctx.sid,
            count / SAMPLE_RATE,
            raws.len(),
            failed,
            if ai.is_empty() { "unused" } else { &ai },
            text.chars().count()
        );
        DictationResult {
            raw: text_rules::join_chunks(&raw_parts),
            text,
            seconds: count as f64 / SAMPLE_RATE as f64,
            chunks: raws.len(),
            failed,
            ai_problem: problem.is_some(),
            ai,
            audio,
            transcription_wait,
            ai_wait,
        }
    }
}

/// Waits for a worker and takes what it produced (nothing if it was already taken or if it panicked).
fn join<T: Default>(slot: &Mutex<Option<JoinHandle<T>>>) -> T {
    slot.lock().unwrap_or_else(|p| p.into_inner()).take().and_then(|handle| handle.join().ok()).unwrap_or_default()
}

/// Transcription worker. Sends the words of each chunk to the clean-up worker, and gives back the texts as heard;
/// `None`: a failure (the audio is kept in the recordings).
fn transcribe_chunks(
    audio: Receiver<Vec<f32>>,
    out: Sender<Option<Vec<Word>>>,
    ctx: &DictationContext,
    cancelled: &AtomicBool,
    transcriber: &dyn Transcribe,
) -> Vec<Option<String>> {
    let mut texts: Vec<Option<String>> = Vec::new();
    for chunk in audio {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        let started = Instant::now();
        let previous = texts.last().and_then(Option::as_deref).unwrap_or_default();
        let hints = Hints { language: &ctx.settings.language, prompt: &prompt(&ctx.settings.vocabulary, previous) };
        let heard = match transcriber.transcribe(&chunk, hints) {
            Ok(words) => {
                log::debug!("dictation {}: {:.1}s of audio transcribed in {:.2}s", ctx.sid, seconds(&chunk), started.elapsed().as_secs_f64());
                Some(if is_noise(&words) { Vec::new() } else { words })
            }
            Err(error) => {
                log::error!("dictation {}: {:.1}s of audio lost, kept in the recordings: {error}", ctx.sid, seconds(&chunk));
                None
            }
        };
        texts.push(heard.as_ref().map(|words| join_words(words)));
        let _ = out.send(heard);
    }
    texts
}

fn seconds(samples: &[f32]) -> f64 {
    samples.len() as f64 / SAMPLE_RATE as f64
}

fn join_words(words: &[Word]) -> String {
    words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")
}

/// What a model writes when nobody speaks: dots, or a word it does not believe in.
fn is_noise(words: &[Word]) -> bool {
    words.iter().all(|w| w.confidence < 0.4 || !w.text.contains(char::is_alphanumeric))
}

/// What Whisper reads before the audio: names to spell, and the end of the previous chunk. It keeps the last 220
/// tokens or so.
fn prompt(vocabulary: &[String], previous: &str) -> String {
    let names = vocabulary.iter().take(55).map(String::as_str).collect::<Vec<_>>().join(", ");
    format!("{names}. {}", unicode::suffix(previous, 160))
}

/// Clean-up worker: each chunk receives the start of the dictation, already cleaned, as context.
fn clean_chunks(heard: Receiver<Option<Vec<Word>>>, ctx: &DictationContext, cancelled: &AtomicBool, services: &Services) -> Vec<CleanedChunk> {
    let mut parts: Vec<CleanedChunk> = Vec::new();
    for words in heard {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        let words = words.unwrap_or_default();
        let words: Vec<(&str, f32)> = words.iter().map(|w| (w.text.as_str(), w.confidence)).collect();
        let text = names::restore(&words, &ctx.settings.vocabulary, &services.is_ordinary);
        let previous = parts.last().map_or("", |(text, _)| text.as_str());
        parts.push(process(&text, ctx, previous, services.llms.as_ref()));
    }
    parts
}

/// Local rules, then optional AI with its guards, then voice shortcuts.
pub fn process(heard: &str, ctx: &DictationContext, previous: &str, llms: &dyn LlmSource) -> CleanedChunk {
    let s = &ctx.settings;
    let mut t = text_rules::remove_hallucinations(heard);
    t = text_rules::remove_fillers(&t);
    t = text_rules::apply_fixes(&t, &s.fixes);
    if s.spoken_commands {
        t = text_rules::apply_spoken_commands(&t);
    }
    let (masked, map) = text_rules::mask_snippets(&t, &s.snippets);
    let mut out = masked.clone();
    let mut outcome = None;
    // Faithful tone: the AI only when the dictation needs it. More professional tone: always.
    let wanted = s.polish(ctx.style) || text_rules::needs_ai(&masked);
    if ctx.use_ai() && wanted && text_rules::words(&masked).len() >= 4 {
        let started = Instant::now();
        let spoken = Lang::of_text(&masked);
        let context = if ctx.window_title.is_empty() {
            ctx.app_name.clone()
        } else if spoken == Lang::Fr {
            format!("fenêtre « {} » dans {}", ctx.window_title, ctx.app_name)
        } else {
            format!("window “{}” in {}", ctx.window_title, ctx.app_name)
        };
        let placeholders: Vec<String> = map.keys().cloned().collect();
        let result = cleanup::clean(
            llms,
            &CleanRequest {
                text: &masked,
                settings: s,
                style: ctx.style,
                context: &context,
                previous,
                placeholders: &placeholders,
                spoken,
                interface: ctx.interface,
            },
        );
        log::info!(
            "dictation {}: AI clean-up {} in {:.2}s (engine {:?}, style {:?})",
            ctx.sid,
            result.note(),
            started.elapsed().as_secs_f64(),
            s.engine_for(ctx.style),
            ctx.style
        );
        if let CleanOutcome::Applied(cleaned) = &result {
            out = text_rules::apply_fixes(cleaned, &s.fixes);
        }
        outcome = Some(result);
    }
    out = text_rules::format_lists(&out);
    (text_rules::unmask_snippets(&text_rules::tidy(&out), &map), outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EngineError;
    use crate::cleanup::fakes::{ScriptedLlm, ScriptedSource};
    use plume_core::lang::Os;
    use plume_core::settings::Engine;

    fn words(text: &str, confidence: f32) -> Vec<Word> {
        text.split(' ').map(|w| Word { text: w.into(), confidence }).collect()
    }

    /// Answers with the number of the call and the length of the audio, and remembers the prompts.
    #[derive(Default)]
    struct FakeSpeech {
        prompts: Mutex<Vec<String>>,
        down: bool,
    }

    impl Transcribe for FakeSpeech {
        fn transcribe(&self, samples: &[f32], hints: Hints) -> Result<Vec<Word>, EngineError> {
            if self.down {
                return Err(EngineError::Transcription("down".into()));
            }
            let mut prompts = self.prompts.lock().unwrap();
            prompts.push(hints.prompt.to_string());
            Ok(words(&format!("partie {} de {} secondes", prompts.len(), samples.len() / SAMPLE_RATE), 1.0))
        }
    }

    /// Hears the same words whatever the audio.
    struct Hears(Vec<Word>);

    impl Transcribe for Hears {
        fn transcribe(&self, _: &[f32], _: Hints) -> Result<Vec<Word>, EngineError> {
            Ok(self.0.clone())
        }
    }

    fn context(configure: impl FnOnce(&mut Settings)) -> DictationContext {
        let mut settings = Settings::defaults_for(Os::MacOS);
        settings.engine = Engine::Off;
        settings.polish_engine = Engine::Off;
        configure(&mut settings);
        DictationContext {
            settings,
            style: Style::Neutral,
            app_name: "Notes".into(),
            app_id: "com.apple.Notes".into(),
            command: false,
            window_title: String::new(),
            sid: "abc123".into(),
            interface: Lang::Fr,
        }
    }

    fn start(speech: Arc<dyn Transcribe>, configure: impl FnOnce(&mut Settings)) -> DictationSession {
        let services = Services { transcriber: speech, llms: Arc::new(ScriptedSource(ScriptedLlm::new(vec![]))), is_ordinary: |_| false };
        DictationSession::new(context(configure), services, None)
    }

    /// Speech at a steady level with a short silence every `period` seconds.
    fn speech(seconds: usize, pause_every: usize) -> Vec<f32> {
        (0..seconds * SAMPLE_RATE)
            .map(|i| {
                let in_pause = pause_every > 0 && (i / SAMPLE_RATE) % pause_every == pause_every - 1 && i % SAMPLE_RATE > SAMPLE_RATE / 2;
                if in_pause {
                    0.0
                } else {
                    0.3 * ((i as f32) * 0.05).sin()
                }
            })
            .collect()
    }

    fn feed(session: &DictationSession, audio: &[f32]) {
        for block in audio.chunks(SAMPLE_RATE / 4) {
            session.append(block);
        }
    }

    #[test]
    fn a_short_dictation_is_one_chunk() {
        let session = start(Arc::new(FakeSpeech::default()), |_| {});
        feed(&session, &speech(5, 0));
        assert!((session.duration() - 5.0).abs() < 0.01);
        let result = session.finish("");
        assert_eq!(result.chunks, 1);
        assert_eq!(result.raw, "partie 1 de 5 secondes");
        assert_eq!(result.text, "Partie 1 de 5 secondes");
        assert!(!result.failed);
        assert_eq!(result.ai, "");
        assert_eq!(result.audio, None);
    }

    #[test]
    fn a_long_dictation_is_cut_at_silences_and_chained() {
        let fake = Arc::new(FakeSpeech::default());
        let session = start(fake.clone(), |_| {});
        feed(&session, &speech(65, 5));
        let result = session.finish("");
        assert!(result.chunks >= 3, "65 s of speech in {} chunks", result.chunks);
        assert!((result.seconds - 65.0).abs() < 0.01);
        let prompts = fake.prompts.lock().unwrap();
        // The first chunk only has the vocabulary; the next ones also carry the end of the previous text.
        assert!(!prompts[0].contains("partie"));
        assert!(prompts[1].contains("partie 1 de"), "{}", prompts[1]);
        let longest = result.raw.split(' ').filter_map(|w| w.parse::<usize>().ok()).max().unwrap();
        assert!(longest <= 29, "a chunk of {longest} s");
    }

    #[test]
    fn what_a_model_writes_on_silence_is_dropped() {
        for noise in [words("... ... ...", 1.0), words("Well", 0.3), Vec::new()] {
            let session = start(Arc::new(Hears(noise)), |_| {});
            feed(&session, &speech(3, 0));
            let result = session.finish("");
            assert_eq!((result.text.as_str(), result.raw.as_str(), result.failed), ("", "", false));
        }
    }

    #[test]
    fn a_name_heard_wrong_is_corrected_and_the_history_keeps_what_was_heard() {
        let mut heard = words("je passe chez", 1.0);
        heard.extend(words("Ormozy demain.", 0.5));
        let session = start(Arc::new(Hears(heard)), |s| s.vocabulary = vec!["Hormozi".into()]);
        feed(&session, &speech(3, 0));
        let result = session.finish("");
        assert_eq!(result.text, "Je passe chez Hormozi demain.");
        assert_eq!(result.raw, "je passe chez Ormozy demain.");
    }

    #[test]
    fn a_lost_chunk_marks_the_dictation_as_failed() {
        let session = start(Arc::new(FakeSpeech { down: true, ..Default::default() }), |_| {});
        feed(&session, &speech(2, 0));
        let result = session.finish("");
        assert!(result.failed);
        assert_eq!(result.text, "");
    }

    #[test]
    fn cancel_stops_everything() {
        let session = start(Arc::new(FakeSpeech::default()), |_| {});
        feed(&session, &speech(2, 0));
        session.cancel();
        feed(&session, &speech(2, 0));
        assert!((session.duration() - 2.0).abs() < 0.01, "audio received after a cancel is ignored");
        assert_eq!(session.finish("").chunks, 0);
    }

    #[test]
    fn rules_run_without_ai() {
        let ctx = context(|_| {});
        let (text, outcome) = process("euh salut Marc", &ctx, "", &ScriptedSource(ScriptedLlm::new(vec![])));
        assert_eq!(text, "Salut Marc");
        assert_eq!(outcome, None);
    }

    #[test]
    fn the_ai_cleans_what_needs_it_and_reports() {
        let ctx = context(|s| {
            s.engine = Engine::ClaudeCode;
        });
        let llm = ScriptedLlm::new(vec![Ok("<texte>Salut Marc, tu peux m'envoyer le devis lundi ?</texte>")]);
        let raw = "salut Marc tu peux m'envoyer le devis demain non pardon lundi";
        assert!(text_rules::needs_ai(raw), "the test needs a dictation with a self-correction");
        let (text, outcome) = process(raw, &ctx, "", &ScriptedSource(llm.clone()));
        assert_eq!(text, "Salut Marc, tu peux m'envoyer le devis lundi ?");
        assert!(outcome.unwrap().is_applied());
        // The app in front is given as context, only for the spelling of names.
        assert!(llm.calls.lock().unwrap()[0].1.contains("Notes"));
    }

    #[test]
    fn a_refused_ai_output_falls_back_to_the_rules() {
        let ctx = context(|s| {
            s.engine = Engine::ClaudeCode;
        });
        let llm = ScriptedLlm::new(vec![Ok("<texte></texte>"), Ok("<texte></texte>")]);
        let raw = "salut Marc tu peux m'envoyer le devis demain non pardon lundi";
        let (text, outcome) = process(raw, &ctx, "", &ScriptedSource(llm));
        assert!(text.starts_with("Salut Marc"));
        assert!(matches!(outcome, Some(CleanOutcome::Rejected(_))));
    }

    #[test]
    fn code_style_skips_the_ai() {
        let mut ctx = context(|s| {
            s.engine = Engine::ClaudeCode;
        });
        ctx.style = Style::Code;
        let llm = ScriptedLlm::new(vec![Ok("<texte>jamais demandé</texte>")]);
        let (_, outcome) = process("salut Marc tu peux m'envoyer le devis demain non pardon lundi", &ctx, "", &ScriptedSource(llm.clone()));
        assert_eq!(outcome, None);
        assert!(llm.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn the_prompt_is_bounded() {
        let vocabulary: Vec<String> = (0..80).map(|i| format!("mot{i}")).collect();
        let prompt = prompt(&vocabulary, &"x".repeat(500));
        assert!(prompt.contains("mot54") && !prompt.contains("mot55"));
        assert!(prompt.ends_with(&"x".repeat(160)) && !prompt.ends_with(&"x".repeat(161)));
    }
}
