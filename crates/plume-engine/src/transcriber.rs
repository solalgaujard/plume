//! The transcriber of the app: one Whisper model in memory, swappable, behind the `Transcribe` door of a
//! dictation. It also keeps the time of the last transcriptions, which is how Plume knows the speed of the
//! machine it runs on.

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use plume_core::spoken_language;

use crate::session::{Transcribe, Transcript};
use crate::whisper::{AudioContext, Stages, Timing, WhisperEngine, WhisperOptions, Woken, SAFE_FITTED_FRAMES, WARM_FOR};
use crate::EngineError;

/// How many recent transcriptions the speed is computed on.
const KEPT: usize = 40;
/// Above this wait for a short dictation with the full 30 s window, the fitted window is worth its small cost
/// in accuracy (measured: 40 to 64 % faster, 2 more word errors in 268).
const SLOW_SECONDS: f64 = 1.0;

/// A wake-up costs about what the start-up test measures (one pass of the encoder), and a dictation shorter than
/// it waits for its end. The model is only woken when it has been left alone for this many times that cost: a
/// wake-up that was not needed can then never take more than one part in sixty of the time. 30 s on an M4 Pro
/// (0.49 s at the test), 45 s on a MacBook Air M2 (0.75 s), two and a half minutes on a processor alone (2.5 s).
const WAKE_COST_RATIO: f64 = 60.0;

#[derive(Default)]
pub struct Transcriber {
    engine: RwLock<Option<Arc<WhisperEngine>>>,
    timings: Mutex<VecDeque<Timing>>,
    /// How long after its last use the loaded model is taken as warm (see `warm_for`).
    warm_for: Mutex<Duration>,
}

/// How long the model is taken as warm after its last use, from the time of the start-up test on this machine.
fn warm_for(test_seconds: f64) -> Duration {
    Duration::from_secs_f64(test_seconds * WAKE_COST_RATIO).max(WARM_FOR)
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
        *self.warm_for.lock().unwrap_or_else(|p| p.into_inner()) = warm_for(test.seconds);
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

    /// Called when a dictation starts: if the model has been left alone, brings it back while the person speaks
    /// (see `WhisperEngine::wake`). Blocks for the time of the wake-up: call it off the thread that conducts the
    /// dictation.
    pub fn wake(&self) {
        // `PLUME_WAKE_AFTER`: seconds without a dictation after which the model is woken, in place of the delay
        // computed for this machine. For tests: with 0 every dictation wakes the model.
        let asked = std::env::var("PLUME_WAKE_AFTER").ok().and_then(|v| v.parse::<f64>().ok()).filter(|s| s.is_finite() && *s >= 0.0);
        let warm_for = asked.map_or_else(|| *self.warm_for.lock().unwrap_or_else(|p| p.into_inner()), Duration::from_secs_f64);
        if let Some(woken) = self.wake_after(warm_for) {
            log::info!(
                "whisper woken in {:.2}s after {:.0}s unused (whisper {:.2}s, detector {:.2}s)",
                woken.whisper + woken.detector,
                woken.unused,
                woken.whisper,
                woken.detector
            );
        }
    }

    /// The wake-up itself, for a model left alone for at least `unused`. `None`: no model, or nothing to do.
    pub fn wake_after(&self, unused: Duration) -> Option<Woken> {
        // The model is held in place for the time of the wake-up: `unload`, when the app quits, waits for its end
        // and frees the model itself (whisper.cpp must be freed before the process exits).
        let engine = self.engine.read().unwrap_or_else(|p| p.into_inner());
        engine.as_ref()?.wake(&speed_sample(), unused)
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
    fn transcribe(&self, samples: &[f32], language: &str, prompt: &str) -> Result<Transcript, EngineError> {
        let engine = self.current()?;
        // Several languages chosen ("fr+en"): the language of this chunk is decided among them only.
        let candidates = spoken_language::candidates(language);
        let mut choosing = Stages::default();
        let language = if candidates.len() > 1 {
            let (scores, cost) = engine.language_scores(samples, &candidates).unwrap_or_default();
            choosing = cost;
            let scores: HashMap<String, f32> = scores.into_iter().collect();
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
        let stages = Stages { language: choosing.language, queue: choosing.queue + timing.stages.queue, ..timing.stages };
        Ok(Transcript { text, language: used, stages })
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

/// Six seconds of real speech shipped inside the app (the opening of John F. Kennedy's inaugural address,
/// a public-domain recording that whisper.cpp uses as its sample). A synthetic signal does not do: on a
/// processor alone, Whisper can spend fifteen seconds decoding a tone it cannot make sense of, where the same
/// length of speech takes one.
const SPEED_SAMPLE: &[u8] = include_bytes!("../assets/speed-test.wav");

fn speed_sample() -> Vec<f32> {
    hound::WavReader::new(std::io::Cursor::new(SPEED_SAMPLE))
        .map(|mut reader| reader.samples::<i16>().filter_map(Result::ok).map(|s| s as f32 / 32768.0).collect())
        .unwrap_or_default()
}

/// Times one transcription of the sample. The model was just loaded: the first run pays for the warm-up of a
/// GPU, so on a GPU the second run is the one measured; on a processor the first is already representative.
fn speed_test(engine: &WhisperEngine) -> Result<SpeedTest, EngineError> {
    let audio = speed_sample();
    let (_, first) = engine.transcribe(&audio, "en", "")?;
    // A slow first run is not repeated: the wait at start-up would double for nothing.
    let timing = if first.seconds > 1.5 { first } else { engine.transcribe(&audio, "en", "")?.1 };
    Ok(SpeedTest { seconds: timing.seconds, fitted: false })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_model_a_transcription_fails_cleanly() {
        let t = Transcriber::new();
        assert!(!t.is_loaded());
        assert!(t.transcribe(&[0.0; 1600], "fr", "").is_err());
        // Waking a model that is not there does nothing, and does not fail.
        t.wake();
        assert_eq!(t.wake_after(Duration::ZERO), None);
        assert_eq!(t.speed(), None);
        assert_eq!(t.typical_wait(), None);
    }

    #[test]
    fn a_slow_machine_wakes_its_model_less_often() {
        assert_eq!(warm_for(0.49), Duration::from_secs(30)); // a graphics card: never under half a minute
        assert_eq!(warm_for(0.75), Duration::from_secs(45));
        assert_eq!(warm_for(2.5), Duration::from_secs(150)); // a processor alone
        assert_eq!(warm_for(9.0), Duration::from_secs(540));
    }

    #[test]
    fn speed_is_audio_over_time() {
        let t = Transcriber::new();
        {
            let mut timings = t.timings.lock().unwrap();
            timings.push_back(Timing { audio_seconds: 6.0, seconds: 0.5, ..Timing::default() });
            timings.push_back(Timing { audio_seconds: 12.0, seconds: 1.0, ..Timing::default() });
            timings.push_back(Timing { audio_seconds: 2.0, seconds: 0.5, ..Timing::default() });
        }
        assert_eq!(t.speed(), Some(10.0));
        assert_eq!(t.typical_wait(), Some(0.5));
    }

    #[test]
    fn the_speed_sample_is_six_seconds_of_audible_speech() {
        let s = speed_sample();
        assert_eq!(s.len(), 96_000);
        let peak = s.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(peak > 0.1 && peak <= 1.0, "{peak}");
    }
}
