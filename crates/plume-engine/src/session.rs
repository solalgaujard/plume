//! One dictation: receives the audio as it comes, cuts it at silences and transcribes each chunk while the
//! person is still speaking. At the end only the last chunk is left to process: a few tenths of a second,
//! even after three minutes.
//!
//! Two workers run behind a session: the transcription (each chunk receives the end of the previous one as
//! context) and the clean-up, which can run while Whisper transcribes the next chunk.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use plume_core::lang::Lang;
use plume_core::settings::{Settings, Style};
use plume_core::{chunker, spoken_language, text_rules, unicode, vocabulary_rank};

use crate::cleanup::{self, CleanOutcome, CleanRequest, LlmSource};
use crate::recordings::{Recordings, Writer};
use crate::whisper::Stages;
use crate::EngineError;

const SAMPLE_RATE: usize = 16_000;
/// A chunk is cut between 20 and 29 s of speech, at the longest silence found after its 14th second.
const MIN_CHUNK: usize = 20 * SAMPLE_RATE;
const MAX_CHUNK: usize = 29 * SAMPLE_RATE;
const CUT_SEARCH_FROM: usize = 14 * SAMPLE_RATE;

/// What transcribes audio. `language` is the setting as stored: one code, several joined by "+", or "auto".
pub trait Transcribe: Send + Sync {
    fn transcribe(&self, samples: &[f32], language: &str, prompt: &str) -> Result<Transcript, EngineError>;
}

/// A chunk as it comes back: its text, the language used, and where the time went.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Transcript {
    pub text: String,
    pub language: String,
    pub stages: Stages,
}

impl Transcript {
    pub fn new(text: impl Into<String>, language: impl Into<String>) -> Transcript {
        Transcript { text: text.into(), language: language.into(), stages: Stages::default() }
    }
}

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
}

/// A chunk after the rules and the optional AI, with what the AI did.
type CleanedChunk = (String, Option<CleanOutcome>);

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
        let (raw_tx, raw_rx) = mpsc::channel::<Option<(String, String)>>();

        let transcription = {
            let (ctx, cancelled, transcriber) = (ctx.clone(), cancelled.clone(), services.transcriber.clone());
            std::thread::spawn(move || transcribe_chunks(audio_rx, raw_tx, &ctx, &cancelled, transcriber.as_ref()))
        };
        let cleaning = {
            let (ctx, cancelled, llms) = (ctx.clone(), cancelled.clone(), services.llms.clone());
            std::thread::spawn(move || clean_chunks(raw_rx, &ctx, &cancelled, llms.as_ref()))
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
        let cleans: Vec<(String, Option<CleanOutcome>)> = join(&self.cleaning);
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

/// Transcription worker. Sends each raw text (with the language used) to the clean-up worker; `None` = failure.
fn transcribe_chunks(
    audio: Receiver<Vec<f32>>,
    out: Sender<Option<(String, String)>>,
    ctx: &DictationContext,
    cancelled: &AtomicBool,
    transcriber: &dyn Transcribe,
) -> Vec<Option<String>> {
    let mut raws: Vec<Option<String>> = Vec::new();
    let mut previous = String::new();
    for chunk in audio {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        let result = transcribe(&chunk, ctx, &previous, transcriber);
        if let Some((text, _)) = &result {
            previous = text.clone();
        }
        raws.push(result.as_ref().map(|(text, _)| text.clone()));
        let _ = out.send(result);
    }
    raws
}

/// `None` = failure (the audio is kept in the recordings), `Some("")` = nothing audible.
pub fn transcribe(audio: &[f32], ctx: &DictationContext, previous: &str, transcriber: &dyn Transcribe) -> Option<(String, String)> {
    let fallback_language = spoken_language::single(&ctx.settings.language);
    // Complete silence: nothing to send.
    if audio.len() <= SAMPLE_RATE / 4 || chunker::peak(audio) <= 0.01 {
        return Some((String::new(), fallback_language));
    }
    let audio = chunker::normalized(audio);
    let (text, language) = attempt(&audio, ctx, &whisper_prompt(&ctx.settings.vocabulary, previous), transcriber)?;
    // Whisper writes a pause as "...". Given as context to the next chunk, those dots make it answer with dots
    // again, whatever is said: a text without a word is nothing audible, and never becomes a context.
    if !has_words(&text) {
        return Some((String::new(), language));
    }
    // A voice in the room during a pause, in another alphabet than the dictation (the level of a chunk where
    // the person says nothing is raised, and what plays in the background comes to the front).
    if spoken_language::foreign_script(&text, &ctx.settings.language) {
        log::warn!("dictation {}: a chunk of {}s came back in another alphabet, left out", ctx.sid, audio.len() / SAMPLE_RATE);
        return Some((String::new(), language));
    }
    Some((text, language))
}

/// A text with at least one letter or digit: not the dots Whisper writes for a pause.
fn has_words(text: &str) -> bool {
    text.chars().any(char::is_alphanumeric)
}

/// One chunk through Whisper, tried twice. `None` = failure.
fn attempt(audio: &[f32], ctx: &DictationContext, prompt: &str, transcriber: &dyn Transcribe) -> Option<(String, String)> {
    for attempt in 1..=2 {
        let started = Instant::now();
        match transcriber.transcribe(audio, &ctx.settings.language, prompt) {
            Ok(Transcript { text, language, stages }) => {
                // The steps follow the total: when a machine is slow, they say where the time went.
                log::debug!(
                    "dictation {}: chunk of {}s transcribed in {:.2}s ({stages})",
                    ctx.sid,
                    audio.len() / SAMPLE_RATE,
                    started.elapsed().as_secs_f64()
                );
                let text = text_rules::remove_hallucinations(&text);
                return Some((unicode::trim_whitespaces_and_newlines(&text).to_string(), language));
            }
            Err(error) => {
                log::error!("dictation {}: transcription failed (attempt {attempt}): {error}", ctx.sid);
                if attempt == 1 {
                    std::thread::sleep(Duration::from_millis(800));
                }
            }
        }
    }
    log::error!("dictation {}: chunk lost after two attempts (the audio is kept in the recordings)", ctx.sid);
    None
}

/// Whisper's prompt steers the spelling (proper nouns) and the continuity between chunks. Whisper only keeps
/// about 220 prompt tokens (the last ones): bounded vocabulary, short end of the previous chunk.
pub fn whisper_prompt(vocabulary: &[String], previous: &str) -> String {
    let words: Vec<&str> = vocabulary.iter().take(vocabulary_rank::PROMPT_SIZE).map(String::as_str).collect();
    let mut prompt = words.join(", ") + ".";
    if !previous.is_empty() {
        prompt.push(' ');
        prompt.push_str(unicode::suffix(previous, 160));
    }
    prompt
}

/// Clean-up worker: each chunk receives the start of the dictation, already cleaned, as context.
fn clean_chunks(
    raws: Receiver<Option<(String, String)>>,
    ctx: &DictationContext,
    cancelled: &AtomicBool,
    llms: &dyn LlmSource,
) -> Vec<(String, Option<CleanOutcome>)> {
    let mut parts: Vec<(String, Option<CleanOutcome>)> = Vec::new();
    let mut previous = String::new();
    for raw in raws {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        let part = match raw {
            Some((text, language)) => process(&text, ctx, &previous, &language, llms),
            None => (String::new(), None),
        };
        previous = part.0.clone();
        parts.push(part);
    }
    parts
}

/// Local rules, then optional AI with its guards, then voice shortcuts.
pub fn process(raw: &str, ctx: &DictationContext, previous: &str, spoken: &str, llms: &dyn LlmSource) -> (String, Option<CleanOutcome>) {
    let s = &ctx.settings;
    let mut t = text_rules::remove_fillers(raw);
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
        let context = if ctx.window_title.is_empty() {
            ctx.app_name.clone()
        } else if Lang::for_dictation(spoken) == Lang::Fr {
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
    use crate::cleanup::fakes::{ScriptedLlm, ScriptedSource};
    use plume_core::lang::Os;
    use plume_core::settings::Engine;

    /// Answers with the number of the call and the length of the audio, and remembers the prompts.
    #[derive(Default)]
    struct FakeWhisper {
        prompts: Mutex<Vec<String>>,
        fail_first: AtomicBool,
        fail_always: bool,
    }

    impl Transcribe for FakeWhisper {
        fn transcribe(&self, samples: &[f32], language: &str, prompt: &str) -> Result<Transcript, EngineError> {
            if self.fail_always || self.fail_first.swap(false, Ordering::Relaxed) {
                return Err(EngineError::Whisper("down".into()));
            }
            let mut prompts = self.prompts.lock().unwrap();
            prompts.push(prompt.to_string());
            Ok(Transcript::new(format!("partie {} de {} secondes", prompts.len(), samples.len() / SAMPLE_RATE), language))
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

    fn services(whisper: Arc<FakeWhisper>, llm: Arc<ScriptedLlm>) -> Services {
        Services { transcriber: whisper, llms: Arc::new(ScriptedSource(llm)) }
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
        let whisper = Arc::new(FakeWhisper::default());
        let session = DictationSession::new(context(|_| {}), services(whisper.clone(), ScriptedLlm::new(vec![])), None);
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
        let whisper = Arc::new(FakeWhisper::default());
        let session = DictationSession::new(context(|_| {}), services(whisper.clone(), ScriptedLlm::new(vec![])), None);
        feed(&session, &speech(65, 5));
        let result = session.finish("");
        assert!(result.chunks >= 3, "65 s of speech in {} chunks", result.chunks);
        assert!((result.seconds - 65.0).abs() < 0.01);
        let prompts = whisper.prompts.lock().unwrap();
        // The first chunk only has the vocabulary; the next ones also carry the end of the previous text.
        assert!(!prompts[0].contains("partie"));
        assert!(prompts[1].ends_with("partie 1 de 24 secondes") || prompts[1].contains("partie 1 de"), "{}", prompts[1]);
        // No chunk is longer than the limit Whisper can read in one go.
        assert!(result.raw.split("partie").skip(1).all(|p| p.split(' ').nth(3).and_then(|n| n.parse::<usize>().ok()).unwrap() <= 29));
    }

    #[test]
    fn silence_is_not_sent_to_whisper() {
        let whisper = Arc::new(FakeWhisper::default());
        let session = DictationSession::new(context(|_| {}), services(whisper.clone(), ScriptedLlm::new(vec![])), None);
        feed(&session, &vec![0.0; 3 * SAMPLE_RATE]);
        let result = session.finish("");
        assert_eq!(result.text, "");
        assert!(!result.failed);
        assert!(whisper.prompts.lock().unwrap().is_empty());
    }

    /// Behaves like Whisper without a voice detector: a quiet chunk comes back as dots, and so does any chunk
    /// whose prompt ends with dots.
    #[derive(Default)]
    struct DottyWhisper {
        prompts: Mutex<Vec<String>>,
    }

    impl Transcribe for DottyWhisper {
        fn transcribe(&self, samples: &[f32], language: &str, prompt: &str) -> Result<Transcript, EngineError> {
            self.prompts.lock().unwrap().push(prompt.to_string());
            let text = if chunker::rms(samples) < 0.05 || prompt.ends_with("...") {
                "... ... ...".to_string()
            } else {
                format!("parole de {} secondes", samples.len() / SAMPLE_RATE)
            };
            Ok(Transcript::new(text, language))
        }
    }

    /// Speech, then a pause of 22 s with the noise of a room (a faint hum, a click every second: too loud to
    /// count as complete silence, quiet enough to be cut in), then speech again. One whole chunk falls in the pause.
    fn speech_pause_speech() -> Vec<f32> {
        let mut audio = speech(19, 0);
        audio.extend((0..22 * SAMPLE_RATE).map(|i| if i % SAMPLE_RATE == 0 { 0.05 } else { 0.004 * ((i as f32) * 0.3).sin() }));
        audio.extend(speech(13, 0));
        audio
    }

    #[test]
    fn a_pause_written_as_dots_does_not_swallow_what_is_said_after_it() {
        let whisper = Arc::new(DottyWhisper::default());
        let services = Services { transcriber: whisper.clone(), llms: Arc::new(ScriptedSource(ScriptedLlm::new(vec![]))) };
        let session = DictationSession::new(context(|_| {}), services, None);
        feed(&session, &speech_pause_speech());
        let result = session.finish("");
        assert_eq!(result.chunks, 3);
        assert!(!result.raw.contains("..."), "{}", result.raw);
        // Each chunk is read once: the one in the pause is not read again in search of words.
        assert_eq!(whisper.prompts.lock().unwrap().len(), 3);
        assert!(result.raw.starts_with("parole de") && result.raw.matches("parole de").count() >= 2, "the speech after the pause is kept: {}", result.raw);
        assert!(whisper.prompts.lock().unwrap().iter().all(|p| !p.ends_with("...")), "dots are never given as context");
    }

    /// Answers in Japanese to a quiet chunk, as Whisper did with a video playing in the room during a pause.
    struct RoomWhisper;

    impl Transcribe for RoomWhisper {
        fn transcribe(&self, samples: &[f32], language: &str, _: &str) -> Result<Transcript, EngineError> {
            let text = if chunker::rms(samples) < 0.05 { "追いかけましょうか".to_string() } else { format!("parole de {} secondes", samples.len() / SAMPLE_RATE) };
            Ok(Transcript::new(text, language))
        }
    }

    #[test]
    fn a_voice_in_the_room_in_another_alphabet_is_left_out() {
        let dictate = |language: &str| {
            let services = Services { transcriber: Arc::new(RoomWhisper), llms: Arc::new(ScriptedSource(ScriptedLlm::new(vec![]))) };
            let session = DictationSession::new(context(|s| s.language = language.to_string()), services, None);
            feed(&session, &speech_pause_speech());
            session.finish("").raw
        };
        assert!(dictate("fr").is_ascii(), "{}", dictate("fr"));
        assert_eq!(dictate("fr").matches("parole de").count(), 2);
        // With automatic detection, Japanese may be what is dictated.
        assert!(dictate("auto").contains("追いかけましょうか"));
    }

    #[test]
    fn a_failed_attempt_is_retried_once() {
        let whisper = Arc::new(FakeWhisper { fail_first: AtomicBool::new(true), ..Default::default() });
        let session = DictationSession::new(context(|_| {}), services(whisper, ScriptedLlm::new(vec![])), None);
        feed(&session, &speech(2, 0));
        let result = session.finish("");
        assert!(!result.failed);
        assert_eq!(result.raw, "partie 1 de 2 secondes");
    }

    #[test]
    fn a_lost_chunk_marks_the_dictation_as_failed() {
        let whisper = Arc::new(FakeWhisper { fail_always: true, ..Default::default() });
        let session = DictationSession::new(context(|_| {}), services(whisper, ScriptedLlm::new(vec![])), None);
        feed(&session, &speech(2, 0));
        let result = session.finish("");
        assert!(result.failed);
        assert_eq!(result.text, "");
    }

    #[test]
    fn cancel_stops_everything() {
        let whisper = Arc::new(FakeWhisper::default());
        let session = DictationSession::new(context(|_| {}), services(whisper.clone(), ScriptedLlm::new(vec![])), None);
        feed(&session, &speech(2, 0));
        session.cancel();
        feed(&session, &speech(2, 0));
        assert!((session.duration() - 2.0).abs() < 0.01, "audio received after a cancel is ignored");
        let result = session.finish("");
        assert_eq!(result.chunks, 0);
    }

    #[test]
    fn rules_run_without_ai() {
        let ctx = context(|_| {});
        let (text, outcome) = process("euh salut Marc", &ctx, "", "fr", &ScriptedSource(ScriptedLlm::new(vec![])));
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
        let (text, outcome) = process(raw, &ctx, "", "fr", &ScriptedSource(llm.clone()));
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
        let (text, outcome) = process(raw, &ctx, "", "fr", &ScriptedSource(llm));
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
        let (_, outcome) = process("salut Marc tu peux m'envoyer le devis demain non pardon lundi", &ctx, "", "fr", &ScriptedSource(llm.clone()));
        assert_eq!(outcome, None);
        assert!(llm.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn whisper_prompt_is_bounded() {
        let vocabulary: Vec<String> = (0..80).map(|i| format!("mot{i}")).collect();
        let prompt = whisper_prompt(&vocabulary, &"x".repeat(500));
        assert!(prompt.contains("mot54") && !prompt.contains("mot55"));
        assert!(prompt.ends_with(&"x".repeat(160)) && !prompt.ends_with(&"x".repeat(161)));
        assert_eq!(whisper_prompt(&["Claude".to_string()], ""), "Claude.");
    }
}
