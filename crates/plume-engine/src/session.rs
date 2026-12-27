//! One dictation: receives the audio as it comes, cuts it at silences and transcribes each chunk while the person is
//! still speaking. At the end only the last chunk is left.
//!
//! Two workers run behind a session: the transcription and the clean-up, so that one chunk can be cleaned while the
//! next is transcribed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use plume_core::lang::Lang;
use plume_core::settings::{Settings, Style};
use plume_core::{chunker, lock, names, text_rules, unicode};
use plume_speech::{Hints, Word, SAMPLE_RATE};

use crate::cleanup::{self, CleanOutcome, CleanRequest, LlmSource};
use crate::recordings::{Recordings, Writer};
use crate::transcriber::Transcribe;

/// A chunk is cut between 20 and 29 s of speech, at the longest silence found after its 14th second.
const MIN_CHUNK: usize = 20 * SAMPLE_RATE;
const MAX_CHUNK: usize = 29 * SAMPLE_RATE;
const CUT_SEARCH_FROM: usize = 14 * SAMPLE_RATE;
const CUT_EVERY: usize = SAMPLE_RATE / 4;

#[derive(Clone, Debug)]
pub struct DictationContext {
    pub settings: Arc<Settings>,
    pub style: Style,
    pub app_name: String,
    pub app_id: String,
    /// Title of the window when the dictation started, for the spelling of names.
    pub window_title: String,
    /// Short identifier of the dictation, to follow it in the log.
    pub sid: String,
    /// Language of the messages shown to the user.
    pub interface: Lang,
    /// The recording of a talk rather than a dictation: the rules only, and paragraphs.
    pub is_talk: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DictationResult {
    /// What was heard, and what is to be written.
    pub raw: String,
    pub text: String,
    /// Length of the audio.
    pub seconds: f64,
    /// Part of the audio could not be transcribed.
    pub failed: bool,
    /// What the AI did: "appliquée", "écartée (reason)"…; nothing when it was not used.
    pub ai: Option<String>,
    pub ai_problem: bool,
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
    /// Samples already sent to the transcription.
    committed: usize,
    writer: Option<Writer>,
    /// Open while the person speaks.
    submit: Option<Sender<Vec<f32>>>,
    closed: Instant,
}

/// What the person decides along the way, for the workers.
#[derive(Default)]
struct Wishes {
    cancelled: AtomicBool,
    command: AtomicBool,
}

pub struct DictationSession {
    pub ctx: Arc<DictationContext>,
    services: Services,
    buffer: Mutex<Buffer>,
    wishes: Arc<Wishes>,
    transcription: Mutex<Option<JoinHandle<Vec<Option<String>>>>>,
    cleaning: Mutex<Option<JoinHandle<Vec<CleanedChunk>>>>,
}

impl DictationSession {
    /// `recordings`: where the audio is saved while the person speaks.
    pub fn new(ctx: DictationContext, services: Services, recordings: Option<&Recordings>) -> DictationSession {
        let ctx = Arc::new(ctx);
        let wishes = Arc::new(Wishes::default());
        let (submit, audio) = mpsc::channel();
        let (heard_tx, heard) = mpsc::channel();
        let transcription = {
            let (ctx, wishes, transcriber) = (ctx.clone(), wishes.clone(), services.transcriber.clone());
            std::thread::spawn(move || transcribe_chunks(audio, heard_tx, &ctx, &wishes, transcriber.as_ref()))
        };
        let cleaning = {
            let (ctx, wishes, services) = (ctx.clone(), wishes.clone(), services.clone());
            std::thread::spawn(move || clean_chunks(heard, &ctx, &wishes, &services))
        };
        let writer = recordings.and_then(Recordings::writer);
        DictationSession {
            ctx,
            services,
            buffer: Mutex::new(Buffer { samples: Vec::new(), committed: 0, writer, submit: Some(submit), closed: Instant::now() }),
            wishes,
            transcription: Mutex::new(Some(transcription)),
            cleaning: Mutex::new(Some(cleaning)),
        }
    }

    fn buffer(&self) -> MutexGuard<'_, Buffer> {
        lock(&self.buffer)
    }

    /// Seconds of audio received so far.
    pub fn duration(&self) -> f64 {
        seconds(&self.buffer().samples)
    }

    /// Whether the microphone ever sent something: one that is muted sends zeros.
    pub fn has_sound(&self) -> bool {
        self.buffer().samples.iter().any(|v| v.abs() > 1e-5)
    }

    /// What is said is an instruction for the command mode: the AI has nothing to clean up.
    pub fn set_command(&self) {
        self.wishes.command.store(true, Ordering::Relaxed);
    }

    pub fn is_command(&self) -> bool {
        self.wishes.command.load(Ordering::Relaxed)
    }

    /// Takes sound: 16 kHz, mono.
    pub fn append(&self, samples: &[f32]) {
        if self.wishes.cancelled.load(Ordering::Relaxed) {
            return;
        }
        let mut b = self.buffer();
        if let Some(writer) = b.writer.as_mut() {
            writer.append(samples);
        }
        let before = b.samples.len();
        b.samples.extend_from_slice(samples);
        // A cut is looked for four times a second, once there is enough speech.
        if before / CUT_EVERY == b.samples.len() / CUT_EVERY {
            return;
        }
        while b.samples.len() - b.committed >= MIN_CHUNK {
            let (start, end) = (b.committed, b.samples.len().min(b.committed + MAX_CHUNK));
            let Some(cut) = chunker::find_cut(&b.samples, start + CUT_SEARCH_FROM, end, end == start + MAX_CHUNK) else { return };
            b.committed = cut;
            if let Some(submit) = &b.submit {
                let _ = submit.send(b.samples[start..cut].to_vec());
            }
        }
    }

    /// While the person speaks, gets the AI ready once the text looks like it needs it: glances at the last words, on a
    /// machine quick enough for it.
    pub fn watch_for_ai(self: &Arc<Self>) {
        /// How much is listened to again, and how often. A glimpse is followed by five times its length of rest.
        const WINDOW: usize = 8 * SAMPLE_RATE;
        const EVERY: Duration = Duration::from_millis(500);
        if !self.ctx.settings.ai_enabled(self.ctx.style) {
            return;
        }
        let session = self.clone();
        std::thread::spawn(move || {
            let DictationSession { ctx, services, .. } = &*session;
            let hints = Hints { language: &ctx.settings.language, prompt: "" };
            let mut prepared = None;
            while let Some((audio, chunk)) = session.latest(WINDOW) {
                let started = Instant::now();
                let heard = services.transcriber.glimpse(&audio, hints).filter(|words| !is_noise(words));
                let text = join_words(&heard.unwrap_or_default());
                // The professional tone always asks the AI, and so does a long text.
                let polish = ctx.settings.polish(ctx.style) && (!text.is_empty() || seconds(&audio) > 2.0);
                let wanted = polish || text_rules::needs_ai(&text) || session.duration() > 30.0;
                let language = if text.is_empty() { ctx.interface } else { Lang::of_text(&text) };
                if wanted && !session.is_command() && prepared != Some((language, chunk)) {
                    prepared = Some((language, chunk));
                    cleanup::prepare(services.llms.as_ref(), &ctx.settings, ctx.style, language);
                }
                std::thread::sleep(EVERY.max(started.elapsed() * 5));
            }
        });
    }

    /// The last samples received, and where the current chunk starts. `None` once the person stopped speaking.
    fn latest(&self, samples: usize) -> Option<(Vec<f32>, usize)> {
        let b = self.buffer();
        b.submit.as_ref()?;
        Some((b.samples[b.samples.len().saturating_sub(samples)..].to_vec(), b.committed))
    }

    /// Throws the dictation away, its recording too.
    pub fn cancel(&self) {
        self.wishes.cancelled.store(true, Ordering::Relaxed);
        let mut b = self.buffer();
        b.submit = None;
        if let Some(writer) = b.writer.take() {
            writer.discard();
        }
    }

    /// The person stopped speaking: what is left goes to the transcription.
    pub fn close(&self) {
        let mut b = self.buffer();
        b.closed = Instant::now();
        let rest = b.samples[b.committed..].to_vec();
        b.committed = b.samples.len();
        // The queue closes with its sender: the workers finish what they have and stop.
        if let (Some(submit), false) = (b.submit.take(), rest.is_empty()) {
            let _ = submit.send(rest);
        }
    }

    /// Waits for the text of a dictation that was closed. `suffix`: of the recording kept.
    pub fn result(&self, suffix: &str) -> DictationResult {
        let raws: Option<Vec<Option<String>>> = join(&self.transcription);
        let closed = self.buffer().closed;
        let transcription_wait = closed.elapsed().as_secs_f64();
        let cleans: Option<Vec<CleanedChunk>> = join(&self.cleaning);
        let ai_wait = closed.elapsed().as_secs_f64() - transcription_wait;
        // Only now: a recording still open when Plume stops is transcribed at the next start.
        if let Some(writer) = self.buffer().writer.take() {
            writer.finish(suffix);
        }

        let failed = raws.as_ref().is_none_or(|raws| raws.iter().any(Option::is_none));
        let raws = raws.unwrap_or_default();
        let raw_parts: Vec<&str> = raws.iter().flatten().map(String::as_str).collect();
        // Rules that broke leave the text as it was heard.
        let cleans = cleans.unwrap_or_else(|| raw_parts.iter().map(|raw| (raw.to_string(), None)).collect());
        let text_parts: Vec<&str> = cleans.iter().map(|(text, _)| text.as_str()).collect();
        let outcomes: Vec<&CleanOutcome> = cleans.iter().filter_map(|(_, outcome)| outcome.as_ref()).collect();
        let problem = outcomes.iter().find(|outcome| !outcome.is_applied());
        let result = DictationResult {
            raw: text_rules::join_chunks(&raw_parts),
            text: if self.ctx.is_talk { text_rules::paragraphs(&text_parts) } else { text_rules::join_chunks(&text_parts) },
            seconds: self.duration(),
            failed,
            ai: problem.or(outcomes.first()).map(|outcome| outcome.note()),
            ai_problem: problem.is_some(),
            transcription_wait,
            ai_wait,
        };
        log::info!(
            "dictation {}: {:.0}s of audio in {} chunks, {} characters, failed {}, AI {}",
            self.ctx.sid,
            result.seconds,
            raws.len(),
            result.text.chars().count(),
            result.failed,
            result.ai.as_deref().unwrap_or("unused")
        );
        result
    }
}

/// Waits for a worker and takes what it produced. `None`: it broke on the way.
fn join<T>(slot: &Mutex<Option<JoinHandle<T>>>) -> Option<T> {
    lock(slot).take()?.join().ok()
}

/// Transcription worker. Sends the words of each chunk to the clean-up worker, and gives back the texts as heard;
/// `None`: a failure (the audio is kept in the recordings).
fn transcribe_chunks(
    audio: Receiver<Vec<f32>>,
    out: Sender<Option<Vec<Word>>>,
    ctx: &DictationContext,
    wishes: &Wishes,
    transcriber: &dyn Transcribe,
) -> Vec<Option<String>> {
    let mut texts: Vec<Option<String>> = Vec::new();
    for chunk in audio {
        if wishes.cancelled.load(Ordering::Relaxed) {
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
fn clean_chunks(heard: Receiver<Option<Vec<Word>>>, ctx: &DictationContext, wishes: &Wishes, services: &Services) -> Vec<CleanedChunk> {
    let mut parts: Vec<CleanedChunk> = Vec::new();
    for words in heard {
        if wishes.cancelled.load(Ordering::Relaxed) {
            break;
        }
        let words = words.unwrap_or_default();
        let words: Vec<(&str, f32)> = words.iter().map(|w| (w.text.as_str(), w.confidence)).collect();
        let text = names::restore(&words, &ctx.settings.vocabulary, &services.is_ordinary);
        let previous = parts.last().map_or("", |(text, _)| text.as_str());
        let rules_only = ctx.is_talk || wishes.command.load(Ordering::Relaxed);
        let llms = if rules_only { None } else { Some(services.llms.as_ref()) };
        parts.push(process(&text, ctx, previous, llms));
    }
    parts
}

/// The local rules, then the AI when the text needs it and `llms` are given, then the voice shortcuts.
pub fn process(heard: &str, ctx: &DictationContext, previous: &str, llms: Option<&dyn LlmSource>) -> CleanedChunk {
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
    // The faithful tone asks the AI only for a dictation that needs it, the professional one always does.
    let wanted = s.ai_enabled(ctx.style) && (s.polish(ctx.style) || text_rules::needs_ai(&masked)) && text_rules::words(&masked).len() >= 4;
    if let (Some(llms), true) = (llms, wanted) {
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
    use plume_core::settings::Engine;

    fn words(text: &str, confidence: f32) -> Vec<Word> {
        text.split(' ').map(|w| Word { text: w.into(), confidence }).collect()
    }

    /// Waits for something that another thread does.
    fn wait_for(what: impl Fn() -> bool) {
        let started = Instant::now();
        while !what() {
            assert!(started.elapsed() < Duration::from_secs(5), "it never came");
            std::thread::sleep(Duration::from_millis(5));
        }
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

        fn glimpse(&self, _: &[f32], _: Hints) -> Option<Vec<Word>> {
            None
        }
    }

    /// Hears the same words whatever the audio.
    struct Hears(Vec<Word>);

    impl Transcribe for Hears {
        fn transcribe(&self, _: &[f32], _: Hints) -> Result<Vec<Word>, EngineError> {
            Ok(self.0.clone())
        }

        fn glimpse(&self, _: &[f32], _: Hints) -> Option<Vec<Word>> {
            Some(self.0.clone())
        }
    }

    fn context(configure: impl FnOnce(&mut Settings)) -> DictationContext {
        let mut settings = Settings { engine: Engine::Off, polish_engine: Engine::Off, ..Settings::default() };
        configure(&mut settings);
        DictationContext {
            settings: Arc::new(settings),
            style: Style::Neutral,
            app_name: "Notes".into(),
            app_id: "com.apple.Notes".into(),
            window_title: String::new(),
            sid: "abc123".into(),
            interface: Lang::Fr,
            is_talk: false,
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

    fn finish(session: &DictationSession) -> DictationResult {
        session.close();
        session.result("")
    }

    #[test]
    fn a_short_dictation_is_one_chunk() {
        let session = start(Arc::new(FakeSpeech::default()), |_| {});
        feed(&session, &speech(5, 0));
        assert!((session.duration() - 5.0).abs() < 0.01);
        let result = finish(&session);
        assert_eq!(result.raw, "partie 1 de 5 secondes");
        assert_eq!(result.text, "Partie 1 de 5 secondes");
        assert_eq!((result.failed, result.ai), (false, None));
    }

    #[test]
    fn a_long_dictation_is_cut_at_silences_and_chained() {
        let fake = Arc::new(FakeSpeech::default());
        let session = start(fake.clone(), |_| {});
        feed(&session, &speech(65, 5));
        let whole = start(Arc::new(FakeSpeech::default()), |_| {});
        whole.append(&speech(65, 5));
        assert!(finish(&whole).raw.contains("partie 3"), "a file given in one go is cut too");
        let result = finish(&session);
        assert!((result.seconds - 65.0).abs() < 0.01);
        let prompts = fake.prompts.lock().unwrap();
        assert!(prompts.len() >= 3, "65 s of speech in {} chunks", prompts.len());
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
            let result = finish(&session);
            assert_eq!((result.text.as_str(), result.raw.as_str(), result.failed), ("", "", false));
        }
    }

    #[test]
    fn a_name_heard_wrong_is_corrected_and_the_history_keeps_what_was_heard() {
        let mut heard = words("je passe chez", 1.0);
        heard.extend(words("Ormozy demain.", 0.5));
        let session = start(Arc::new(Hears(heard)), |s| s.vocabulary = vec!["Hormozi".into()]);
        feed(&session, &speech(3, 0));
        let result = finish(&session);
        assert_eq!(result.text, "Je passe chez Hormozi demain.");
        assert_eq!(result.raw, "je passe chez Ormozy demain.");
    }

    #[test]
    fn a_lost_chunk_marks_the_dictation_as_failed() {
        let session = start(Arc::new(FakeSpeech { down: true, ..Default::default() }), |_| {});
        feed(&session, &speech(2, 0));
        let result = finish(&session);
        assert!(result.failed);
        assert_eq!(result.text, "");
    }

    #[test]
    fn a_rule_that_breaks_leaves_the_text_as_it_was_heard() {
        let mut heard = words("je passe chez", 1.0);
        heard.extend(words("Ormozy demain.", 0.5));
        let broken = Services { transcriber: Arc::new(Hears(heard)), llms: Arc::new(ScriptedSource(ScriptedLlm::new(vec![]))), is_ordinary: |_| panic!("broken") };
        let session = DictationSession::new(context(|s| s.vocabulary = vec!["Hormozi".into()]), broken, None);
        feed(&session, &speech(3, 0));
        let result = finish(&session);
        assert_eq!((result.text.as_str(), result.failed), ("je passe chez Ormozy demain.", false));
    }

    #[test]
    fn a_transcription_that_breaks_is_a_failure_not_a_silence() {
        struct Breaks;
        impl Transcribe for Breaks {
            fn transcribe(&self, _: &[f32], _: Hints) -> Result<Vec<Word>, EngineError> {
                panic!("broken")
            }

            fn glimpse(&self, _: &[f32], _: Hints) -> Option<Vec<Word>> {
                None
            }
        }
        let session = start(Arc::new(Breaks), |_| {});
        feed(&session, &speech(3, 0));
        assert!(finish(&session).failed);
    }

    #[test]
    fn cancel_stops_everything() {
        let session = start(Arc::new(FakeSpeech::default()), |_| {});
        feed(&session, &speech(2, 0));
        session.cancel();
        feed(&session, &speech(2, 0));
        assert!((session.duration() - 2.0).abs() < 0.01, "audio received after a cancel is ignored");
        assert_eq!(finish(&session).raw, "");
    }

    #[test]
    fn rules_run_without_ai() {
        let ctx = context(|_| {});
        let (text, outcome) = process("euh salut Marc", &ctx, "", Some(&ScriptedSource(ScriptedLlm::new(vec![]))));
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
        let (text, outcome) = process(raw, &ctx, "", Some(&ScriptedSource(llm.clone())));
        assert_eq!(text, "Salut Marc, tu peux m'envoyer le devis lundi ?");
        assert!(outcome.unwrap().is_applied());
        // The app in front is given as context, only for the spelling of names.
        assert!(llm.calls.lock().unwrap()[0].1.contains("Notes"));
    }

    #[test]
    fn an_instruction_is_not_cleaned_up() {
        let heard = words("salut Marc tu peux m'envoyer le devis demain non pardon lundi", 1.0);
        let llm = ScriptedLlm::new(vec![Ok("<texte>jamais demandé</texte>")]);
        let services = Services { transcriber: Arc::new(Hears(heard)), llms: Arc::new(ScriptedSource(llm.clone())), is_ordinary: |_| true };
        let session = DictationSession::new(context(|s| s.engine = Engine::ClaudeCode), services, None);
        session.set_command();
        session.append(&speech(3, 0));
        assert!(finish(&session).text.starts_with("Salut Marc"));
        assert!(llm.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn the_ai_gets_ready_while_the_person_speaks() {
        let prepared = |heard: &str, style: Style| {
            let llm = ScriptedLlm::new(vec![]);
            let services = Services { transcriber: Arc::new(Hears(words(heard, 1.0))), llms: Arc::new(ScriptedSource(llm.clone())), is_ordinary: |_| true };
            let ctx = DictationContext { style, ..context(|s| (s.engine, s.polish_engine) = (Engine::ClaudeCode, Engine::ClaudeCode)) };
            let session = Arc::new(DictationSession::new(ctx, services, None));
            session.append(&speech(3, 0));
            session.watch_for_ai();
            std::thread::sleep(Duration::from_millis(100));
            session.close();
            wait_for(|| Arc::strong_count(&session) == 1); // it stops with the speech
            let prepared = llm.prepared.lock().unwrap().len();
            prepared
        };
        assert_eq!(prepared("on se voit demain à dix heures", Style::Chat), 0);
        assert_eq!(prepared("on se voit demain non pardon jeudi", Style::Chat), 1);
        assert_eq!(prepared("on se voit demain à dix heures", Style::Email), 1, "a professional tone always needs it");
        assert_eq!(prepared("on se voit demain non pardon jeudi", Style::Code), 0);
    }

    #[test]
    fn a_muted_microphone_is_noticed() {
        let session = start(Arc::new(FakeSpeech::default()), |_| {});
        session.append(&[0.0; 16_000]);
        assert!(!session.has_sound());
        session.append(&speech(1, 0));
        assert!(session.has_sound());
    }

    #[test]
    fn a_refused_ai_output_falls_back_to_the_rules() {
        let ctx = context(|s| {
            s.engine = Engine::ClaudeCode;
        });
        let llm = ScriptedLlm::new(vec![Ok("<texte></texte>"), Ok("<texte></texte>")]);
        let raw = "salut Marc tu peux m'envoyer le devis demain non pardon lundi";
        let (text, outcome) = process(raw, &ctx, "", Some(&ScriptedSource(llm)));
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
        let (_, outcome) = process("salut Marc tu peux m'envoyer le devis demain non pardon lundi", &ctx, "", Some(&ScriptedSource(llm.clone())));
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
