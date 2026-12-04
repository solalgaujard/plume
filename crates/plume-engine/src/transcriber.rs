//! The transcriber of the app: one Whisper model in memory, swappable, behind the `Transcribe` door of a
//! dictation. It also keeps the time of the last transcriptions, which is how Plume knows the speed of the
//! machine it runs on.

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex, RwLock};

use plume_core::spoken_language;

use crate::session::Transcribe;
use crate::whisper::{AudioContext, Timing, WhisperEngine, WhisperOptions, SAFE_FITTED_FRAMES};
use crate::EngineError;

/// How many recent transcriptions the speed is computed on.
const KEPT: usize = 40;
/// Above this wait for a short dictation with the full 30 s window, the fitted window is worth its small cost
/// in accuracy (measured: 40 to 64 % faster, 2 more word errors in 268).
const SLOW_SECONDS: f64 = 1.0;

#[derive(Default)]
pub struct Transcriber {
    engine: RwLock<Option<Arc<WhisperEngine>>>,
    timings: Mutex<VecDeque<Timing>>,
}

impl Transcriber {
    pub fn new() -> Transcriber {
        Transcriber::default()
    }

    pub fn is_loaded(&self) -> bool {
        self.engine.read().unwrap_or_else(|p| p.into_inner()).is_some()
    }

    /// Loads a model and makes it the current one. Runs a short speed test first with the full window; on a slow
    /// machine the model is loaded again with a window fitted to the audio.
    pub fn load(&self, model: &Path, vad: Option<&Path>, use_gpu: bool) -> Result<SpeedTest, EngineError> {
        let mut options = WhisperOptions { use_gpu, ..WhisperOptions::default() };
        let mut engine = WhisperEngine::load(model, vad, &options)?;
        let mut test = speed_test(&engine)?;
        if test.seconds > SLOW_SECONDS {
            options.audio_context = AudioContext::Fitted { min_frames: SAFE_FITTED_FRAMES };
            drop(engine);
            engine = WhisperEngine::load(model, vad, &options)?;
            test = SpeedTest { fitted: true, ..speed_test(&engine)? };
        }
        log::info!("whisper ready: {:.2}s for a short dictation (fitted window: {})", test.seconds, test.fitted);
        *self.engine.write().unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(engine));
        self.timings.lock().unwrap_or_else(|p| p.into_inner()).clear();
        Ok(test)
    }

    /// Frees the model. whisper.cpp must be freed before the process exits.
    pub fn unload(&self) {
        *self.engine.write().unwrap_or_else(|p| p.into_inner()) = None;
    }

    fn current(&self) -> Result<Arc<WhisperEngine>, EngineError> {
        self.engine.read().unwrap_or_else(|p| p.into_inner()).clone().ok_or_else(|| EngineError::Whisper("no model loaded".into()))
    }

    /// Seconds of audio transcribed per second over the recent dictations; `None` before the first one.
    pub fn speed(&self) -> Option<f64> {
        let timings = self.timings.lock().unwrap_or_else(|p| p.into_inner());
        let (audio, spent) = timings.iter().fold((0.0, 0.0), |(a, s), t| (a + t.audio_seconds, s + t.seconds));
        (spent > 0.0).then(|| audio / spent)
    }

    /// Median time of the recent transcriptions; `None` before the first one.
    pub fn typical_wait(&self) -> Option<f64> {
        let timings = self.timings.lock().unwrap_or_else(|p| p.into_inner());
        let mut seconds: Vec<f64> = timings.iter().map(|t| t.seconds).collect();
        if seconds.is_empty() {
            return None;
        }
        seconds.sort_by(f64::total_cmp);
        Some(seconds[seconds.len() / 2])
    }
}

impl Transcribe for Transcriber {
    fn transcribe(&self, samples: &[f32], language: &str, prompt: &str) -> Result<(String, String), EngineError> {
        let engine = self.current()?;
        // Several languages chosen ("fr+en"): the language of this chunk is decided among them only.
        let candidates = spoken_language::candidates(language);
        let language = if candidates.len() > 1 {
            let scores: HashMap<String, f32> = engine.language_scores(samples, &candidates).unwrap_or_default().into_iter().collect();
            spoken_language::pick(&candidates, &scores).unwrap_or_else(|| candidates[0].clone())
        } else {
            language.to_string()
        };
        let (text, timing, used) = engine.transcribe_detecting(samples, &language, prompt)?;
        let mut timings = self.timings.lock().unwrap_or_else(|p| p.into_inner());
        if timings.len() == KEPT {
            timings.pop_front();
        }
        timings.push_back(timing);
        Ok((text, used))
    }
}

/// How long this machine takes for a short dictation with the loaded model.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpeedTest {
    /// Seconds to transcribe six seconds of audio.
    pub seconds: f64,
    /// The model runs with a window fitted to the audio.
    pub fitted: bool,
}

/// Six seconds of a voice-like signal. What is said does not matter: the cost of Whisper is in the encoder,
/// which only depends on the size of the window. The second run is the one measured (the first one warms up
/// the GPU or the caches).
fn speed_test(engine: &WhisperEngine) -> Result<SpeedTest, EngineError> {
    let audio = test_signal(6.0);
    engine.transcribe(&audio, "en", "")?;
    let (_, timing) = engine.transcribe(&audio, "en", "")?;
    Ok(SpeedTest { seconds: timing.seconds, fitted: false })
}

/// A buzzing tone with the rhythm of syllables: enough for the voice detector to let it through.
fn test_signal(seconds: f64) -> Vec<f32> {
    let rate = 16_000.0;
    (0..(seconds * rate) as usize)
        .map(|i| {
            let t = i as f64 / rate;
            let syllable = (0.5 - 0.5 * (2.0 * std::f64::consts::PI * 4.0 * t).cos()).powf(0.5);
            let voice: f64 = (1..=6).map(|h| (2.0 * std::f64::consts::PI * 140.0 * h as f64 * t).sin() / h as f64).sum();
            (0.25 * syllable * voice) as f32
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_model_a_transcription_fails_cleanly() {
        let t = Transcriber::new();
        assert!(!t.is_loaded());
        assert!(t.transcribe(&[0.0; 1600], "fr", "").is_err());
        assert_eq!(t.speed(), None);
        assert_eq!(t.typical_wait(), None);
    }

    #[test]
    fn speed_is_audio_over_time() {
        let t = Transcriber::new();
        {
            let mut timings = t.timings.lock().unwrap();
            timings.push_back(Timing { audio_seconds: 6.0, seconds: 0.5 });
            timings.push_back(Timing { audio_seconds: 12.0, seconds: 1.0 });
            timings.push_back(Timing { audio_seconds: 2.0, seconds: 0.5 });
        }
        assert_eq!(t.speed(), Some(10.0));
        assert_eq!(t.typical_wait(), Some(0.5));
    }

    #[test]
    fn the_test_signal_is_loud_enough_and_bounded() {
        let s = test_signal(1.0);
        assert_eq!(s.len(), 16_000);
        let peak = s.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(peak > 0.1 && peak < 1.0, "{peak}");
    }
}
