//! The model that turns speech into words, in memory only around a dictation.
//!
//! It loads in a fraction of a second, less than the system takes to bring back the memory of a program left idle.
//! So it is loaded when a dictation starts, while the person speaks, and freed a few minutes after the last one.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use plume_speech::{Failure, Hints, Speech, Word, SAMPLE_RATE};

use crate::EngineError;

/// How long the model stays in memory after its last use.
const KEPT_FOR: Duration = Duration::from_secs(180);
/// Silence added on each side of the audio: a word cut close is heard better.
const MARGIN: usize = SAMPLE_RATE / 4;

/// Turns a piece of a dictation into words.
pub trait Transcribe: Send + Sync {
    fn transcribe(&self, samples: &[f32], hints: Hints) -> Result<Vec<Word>, EngineError>;

    /// The same, to know what is being said: `None` when the model is in use, or when this machine would take too long.
    fn glimpse(&self, samples: &[f32], hints: Hints) -> Option<Vec<Word>>;
}

/// The files of a model on this machine. `detector`: see `Speech::load`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelFiles {
    pub model: PathBuf,
    pub detector: Option<PathBuf>,
}

trait Model: Send {
    fn run(&mut self, samples: &[f32], hints: Hints) -> Result<Vec<Word>, Failure>;
}

impl Model for Speech {
    fn run(&mut self, samples: &[f32], hints: Hints) -> Result<Vec<Word>, Failure> {
        self.transcribe(samples, hints)
    }
}

type Loader = Box<dyn Fn(&ModelFiles, bool) -> Result<Box<dyn Model>, Failure> + Send + Sync>;

/// A model in memory, and when it was last used.
type Loaded = Option<(Box<dyn Model>, Instant)>;

pub struct Transcriber {
    load: Loader,
    files: Mutex<Option<ModelFiles>>,
    /// Held during a computation: there is one at a time.
    loaded: Mutex<Loaded>,
    /// Seconds the last computation took, for one second of audio.
    pace: Mutex<f64>,
}

impl Default for Transcriber {
    fn default() -> Self {
        Transcriber::with(Box::new(|files, gpu| {
            Speech::load(&files.model, files.detector.as_deref(), gpu).map(|speech| Box::new(speech) as Box<dyn Model>)
        }))
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Transcriber {
    fn with(load: Loader) -> Transcriber {
        Transcriber { load, files: Mutex::default(), loaded: Mutex::default(), pace: Mutex::default() }
    }

    /// Chooses the model of the next dictations.
    pub fn use_model(&self, files: ModelFiles) {
        let before = lock(&self.files).replace(files.clone());
        if before != Some(files) {
            self.unload();
        }
    }

    pub fn has_model(&self) -> bool {
        lock(&self.files).is_some()
    }

    /// Brings the model into memory. Called when a dictation starts, off the thread that conducts it.
    pub fn prepare(&self) {
        if let Err(error) = self.model(&mut lock(&self.loaded), true) {
            log::warn!("{error}: tried again at the end of the dictation");
        }
    }

    /// Runs the model on silence. After an installation, the system prepares the computations of the graphics card the
    /// first time they run, which takes seconds: better now than in the first dictation. The second time tells the pace.
    pub fn rehearse(&self) {
        let started = Instant::now();
        let silence = vec![0.0; 2 * SAMPLE_RATE];
        match self.transcribe(&silence, Hints::default()).and_then(|_| self.transcribe(&silence, Hints::default())) {
            Ok(_) => log::info!("speech model ready in {:.2}s, {:.3}s for a second of speech", started.elapsed().as_secs_f64(), *lock(&self.pace)),
            Err(error) => log::error!("the speech model does not work: {error}"),
        }
    }

    /// Frees the model when it has not been used for a while. Never waits for a computation.
    pub fn rest(&self) {
        self.free_after(KEPT_FOR);
    }

    fn free_after(&self, idle: Duration) {
        let mut loaded = match self.loaded.try_lock() {
            Ok(loaded) => loaded,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return,
        };
        if loaded.as_ref().is_some_and(|(_, used)| used.elapsed() >= idle) {
            *loaded = None;
            log::info!("speech model freed");
        }
    }

    fn unload(&self) {
        *lock(&self.loaded) = None;
    }

    /// Frees the model for good: whisper.cpp wants it done before the program ends.
    pub fn close(&self) {
        *lock(&self.files) = None;
        self.unload();
    }

    fn model<'a>(&self, loaded: &'a mut Loaded, gpu: bool) -> Result<&'a mut Box<dyn Model>, Failure> {
        if loaded.is_none() {
            let files = lock(&self.files).clone().ok_or_else(|| Failure("no speech model on this machine yet".into()))?;
            let started = Instant::now();
            let model = (self.load)(&files, gpu)?;
            log::info!("speech model loaded in {:.2}s", started.elapsed().as_secs_f64());
            *loaded = Some((model, Instant::now()));
        }
        let (model, used) = loaded.as_mut().expect("just loaded");
        *used = Instant::now();
        Ok(model)
    }
}

impl Transcriber {
    /// Runs a model on audio with its margins, and notes how long it takes.
    fn run(&self, model: &mut dyn Model, audio: &[f32], hints: Hints) -> Result<Vec<Word>, Failure> {
        let started = Instant::now();
        let words = model.run(audio, hints)?;
        *lock(&self.pace) = started.elapsed().as_secs_f64() * SAMPLE_RATE as f64 / audio.len() as f64;
        Ok(words)
    }
}

fn with_margins(samples: &[f32]) -> Vec<f32> {
    [&[0.0; MARGIN], samples, &[0.0; MARGIN]].concat()
}

impl Transcribe for Transcriber {
    fn glimpse(&self, samples: &[f32], hints: Hints) -> Option<Vec<Word>> {
        // The end of the dictation waits for the end of a glimpse.
        const LONGEST: f64 = 0.25;
        let mut loaded = self.loaded.try_lock().ok()?;
        let (model, used) = loaded.as_mut()?;
        let audio = with_margins(samples);
        if *lock(&self.pace) * audio.len() as f64 / SAMPLE_RATE as f64 > LONGEST {
            return None;
        }
        *used = Instant::now();
        let heard = self.run(model.as_mut(), &audio, hints);
        if heard.is_err() {
            *loaded = None;
        }
        heard.ok()
    }

    fn transcribe(&self, samples: &[f32], hints: Hints) -> Result<Vec<Word>, EngineError> {
        let audio = with_margins(samples);
        let mut loaded = lock(&self.loaded);
        let mut last = None;
        // A graphics card busy with something else can refuse a computation, and the model is then lost with it. A
        // new one is loaded and the piece is done again, the last time on the processor.
        for gpu in [true, true, false] {
            match self.model(&mut loaded, gpu).and_then(|model| self.run(model.as_mut(), &audio, hints)) {
                Ok(words) => {
                    if !gpu {
                        *loaded = None; // the next dictation gives the graphics card another chance
                    }
                    return Ok(words);
                }
                Err(error) => {
                    log::warn!("transcription failed on the {}: {error}", if gpu { "graphics card" } else { "processor" });
                    *loaded = None;
                    last = Some(error);
                }
            }
        }
        Err(EngineError::Transcription(last.map(|e| e.to_string()).unwrap_or_default()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    /// A model that writes the length of what it hears, or fails.
    struct Fake(bool);

    impl Model for Fake {
        fn run(&mut self, samples: &[f32], _: Hints) -> Result<Vec<Word>, Failure> {
            if self.0 {
                return Err(Failure("the graphics card refused".into()));
            }
            Ok(vec![Word { text: samples.len().to_string(), confidence: 1.0 }])
        }
    }

    /// A transcriber whose first `failures` models fail, and what each load asked for (`true`: the graphics card).
    fn failing(failures: usize) -> (Transcriber, Arc<Mutex<Vec<bool>>>) {
        let loads = Arc::new(Mutex::new(Vec::new()));
        let (seen, count) = (loads.clone(), AtomicUsize::new(0));
        let transcriber = Transcriber::with(Box::new(move |_, gpu| {
            seen.lock().unwrap().push(gpu);
            Ok(Box::new(Fake(count.fetch_add(1, Ordering::Relaxed) < failures)))
        }));
        transcriber.use_model(ModelFiles { model: "a.bin".into(), detector: None });
        (transcriber, loads)
    }

    fn hear(transcriber: &Transcriber) -> Result<String, EngineError> {
        transcriber.transcribe(&[0.1; 100], Hints::default()).map(|words| words[0].text.clone())
    }

    #[test]
    fn a_model_is_loaded_once_and_hears_the_audio_with_its_margins() {
        let (transcriber, loads) = failing(0);
        transcriber.prepare();
        assert_eq!(hear(&transcriber).unwrap(), (100 + 2 * MARGIN).to_string());
        hear(&transcriber).unwrap();
        assert_eq!(*loads.lock().unwrap(), [true]);
    }

    #[test]
    fn a_failed_graphics_card_does_not_lose_the_dictation() {
        let (transcriber, loads) = failing(1);
        assert!(hear(&transcriber).is_ok());
        assert_eq!(*loads.lock().unwrap(), [true, true]);

        // It keeps failing: the processor takes over, then the card gets another chance.
        let (transcriber, loads) = failing(2);
        assert!(hear(&transcriber).is_ok());
        assert!(hear(&transcriber).is_ok());
        assert_eq!(*loads.lock().unwrap(), [true, true, false, true]);

        assert!(hear(&failing(9).0).is_err());
    }

    #[test]
    fn a_glimpse_never_loads_nor_waits() {
        let (transcriber, loads) = failing(0);
        let glimpse = |transcriber: &Transcriber| transcriber.glimpse(&[0.1; 100], Hints::default()).is_some();
        assert!(!glimpse(&transcriber) && loads.lock().unwrap().is_empty());
        transcriber.prepare();
        assert!(glimpse(&transcriber));
        *lock(&transcriber.pace) = 10.0;
        assert!(!glimpse(&transcriber), "too slow a machine");
        *lock(&transcriber.pace) = 0.0;
        let _busy = lock(&transcriber.loaded);
        assert!(!glimpse(&transcriber));
    }

    #[test]
    fn an_idle_model_is_freed_and_a_recent_one_kept() {
        let (transcriber, loads) = failing(0);
        hear(&transcriber).unwrap();
        transcriber.rest();
        hear(&transcriber).unwrap();
        assert_eq!(loads.lock().unwrap().len(), 1);
        transcriber.free_after(Duration::ZERO);
        hear(&transcriber).unwrap();
        assert_eq!(loads.lock().unwrap().len(), 2);
    }

    #[test]
    fn another_model_replaces_the_one_in_memory() {
        let (transcriber, loads) = failing(0);
        hear(&transcriber).unwrap();
        transcriber.use_model(ModelFiles { model: "a.bin".into(), detector: None });
        hear(&transcriber).unwrap();
        transcriber.use_model(ModelFiles { model: "b.bin".into(), detector: None });
        hear(&transcriber).unwrap();
        assert_eq!(loads.lock().unwrap().len(), 2);
    }

    #[test]
    fn a_closed_transcriber_loads_nothing_more() {
        let (transcriber, loads) = failing(0);
        hear(&transcriber).unwrap();
        transcriber.close();
        assert!(hear(&transcriber).is_err());
        assert_eq!(loads.lock().unwrap().len(), 1);
    }

    #[test]
    fn without_a_model_a_transcription_fails_cleanly() {
        let transcriber = Transcriber::default();
        assert!(!transcriber.has_model());
        transcriber.prepare();
        assert!(hear(&transcriber).is_err());
    }
}
