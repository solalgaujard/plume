//! Whisper inside the app: whisper.cpp linked as a library, the model loaded once and kept in memory.
//!
//! The decoding parameters are the ones Plume was tuned with (`whisper-server -t 8 -nt --suppress-nst --vad`
//! queried with `temperature=0`): greedy decoding, two candidates, every call independent. Continuity between
//! chunks goes through the prompt, never through the model state.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState, WhisperVadParams,
};

use crate::EngineError;

/// Whisper encodes a fixed 30 s window: 1500 frames of 20 ms.
const FULL_AUDIO_CTX: i32 = 1500;
const SAMPLE_RATE: usize = 16_000;
/// Fitted windows come in steps of 5 s.
const FITTED_STEP: i32 = 250;
/// Measured on French dictations with large-v3-turbo: a 15 s window keeps the accuracy of the full one
/// (11 word errors in 268 against 9) and cuts the time by 40 % on a GPU, 64 % on a CPU; at 10 s the errors
/// more than double. Never go below.
pub const SAFE_FITTED_FRAMES: i32 = 750;

/// How the encoder window is sized.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioContext {
    /// The full 30 s window, whatever the length of the audio. Reference quality.
    Full,
    /// A window fitted to the audio, never below `min_frames` (one frame is 20 ms). The encoder cost of a
    /// short dictation drops with its length.
    Fitted { min_frames: i32 },
}

#[derive(Clone, Debug)]
pub struct WhisperOptions {
    pub use_gpu: bool,
    /// Decoder threads. `None`: the number of fast cores of the machine.
    pub threads: Option<usize>,
    pub audio_context: AudioContext,
}

impl Default for WhisperOptions {
    fn default() -> Self {
        Self { use_gpu: true, threads: None, audio_context: AudioContext::Full }
    }
}

/// What one transcription cost, for the diagnostics page and the speed benchmark.
#[derive(Clone, Copy, Debug, Default)]
pub struct Timing {
    pub audio_seconds: f64,
    pub seconds: f64,
}

pub struct WhisperEngine {
    // Declared before `context`: the state must be freed first.
    state: Mutex<WhisperState>,
    context: WhisperContext,
    vad_model: Option<PathBuf>,
    threads: usize,
    audio_context: AudioContext,
}

impl WhisperEngine {
    /// Loads the model (one to two seconds on a GPU). `vad_model` is used when the file exists.
    pub fn load(model: &Path, vad_model: Option<&Path>, options: &WhisperOptions) -> Result<Self, EngineError> {
        if !model.exists() {
            return Err(EngineError::ModelMissing(model.display().to_string()));
        }
        quiet_logs();
        let mut params = WhisperContextParameters::default();
        params.use_gpu(options.use_gpu);
        params.flash_attn(true);
        let path = model.to_str().ok_or_else(|| EngineError::Whisper("model path is not valid UTF-8".into()))?;
        let started = Instant::now();
        let context = WhisperContext::new_with_params(path, params)
            .map_err(|e| EngineError::Whisper(format!("the model could not be loaded: {e}")))?;
        let state = context
            .create_state()
            .map_err(|e| EngineError::Whisper(format!("the model state could not be created: {e}")))?;
        let threads = options.threads.unwrap_or_else(fast_cores);
        log::info!(
            "whisper loaded in {:.1}s (whisper.cpp {}, {} threads, gpu {}); {}",
            started.elapsed().as_secs_f64(),
            whisper_rs::get_whisper_version(),
            threads,
            options.use_gpu,
            system_info()
        );
        Ok(Self {
            state: Mutex::new(state),
            context,
            vad_model: vad_model.filter(|p| p.exists()).map(Path::to_path_buf),
            threads,
            audio_context: options.audio_context,
        })
    }

    pub fn threads(&self) -> usize {
        self.threads
    }

    /// Makes whisper.cpp print where it spent its time since the model was loaded (mel, encoder, decoder).
    /// Only visible with `PLUME_WHISPER_LOG` set, which leaves whisper.cpp's own output on the terminal.
    pub fn print_timings(&self) {
        self.context.print_timings();
    }

    /// Transcribes 16 kHz mono samples. `language` is a Whisper code ("fr", "en"…) or "auto".
    pub fn transcribe(&self, samples: &[f32], language: &str, prompt: &str) -> Result<(String, Timing), EngineError> {
        self.transcribe_detecting(samples, language, prompt).map(|(text, timing, _)| (text, timing))
    }

    /// Same, and also says which language Whisper used (the detected one when `language` is "auto").
    pub fn transcribe_detecting(&self, samples: &[f32], language: &str, prompt: &str) -> Result<(String, Timing, String), EngineError> {
        let started = Instant::now();
        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 2 });
        params.set_n_threads(self.threads as i32);
        params.set_print_realtime(false);
        params.set_print_progress(false);
        params.set_print_timestamps(false);
        params.set_print_special(false);
        params.set_translate(false);
        params.set_detect_language(false);
        params.set_no_timestamps(true);
        params.set_token_timestamps(false);
        params.set_no_context(true);
        params.set_single_segment(false);
        params.set_max_len(60);
        params.set_split_on_word(false);
        params.set_thold_pt(0.01);
        params.set_suppress_nst(true);
        params.set_temperature(0.0);
        params.set_temperature_inc(0.2);
        params.set_entropy_thold(2.4);
        params.set_logprob_thold(-1.0);
        params.set_no_speech_thold(0.6);
        params.set_audio_ctx(self.audio_ctx_for(samples.len()));
        params.set_language(Some(language));
        if !prompt.is_empty() {
            params.set_initial_prompt(prompt);
        }
        if let Some(vad) = self.vad_model.as_deref().and_then(Path::to_str) {
            let mut vad_params = WhisperVadParams::new();
            vad_params.set_threshold(0.5);
            vad_params.set_min_speech_duration(250);
            vad_params.set_min_silence_duration(100);
            vad_params.set_max_speech_duration(f32::MAX);
            vad_params.set_speech_pad(30);
            vad_params.set_samples_overlap(0.1);
            params.set_vad_model_path(Some(vad));
            params.set_vad_params(vad_params);
            params.enable_vad(true);
        }

        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.full(params, samples).map_err(|e| EngineError::Whisper(format!("transcription failed: {e}")))?;
        let mut text = String::new();
        for segment in state.as_iter() {
            if let Ok(part) = segment.to_str_lossy() {
                text.push_str(&part);
            }
        }
        let timing = Timing {
            audio_seconds: samples.len() as f64 / SAMPLE_RATE as f64,
            seconds: started.elapsed().as_secs_f64(),
        };
        let used = whisper_rs::get_lang_str(state.full_lang_id_from_state()).unwrap_or(language).to_string();
        Ok((text.trim().to_string(), timing, used))
    }

    /// Probability of each candidate language for this audio. Free detection sometimes picks the wrong language on
    /// a short dictation (Dutch for French); restricted to the user's two or three languages, it cannot.
    pub fn language_scores(&self, samples: &[f32], candidates: &[String]) -> Option<Vec<(String, f32)>> {
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.pcm_to_mel(samples, self.threads).ok()?;
        let (_, probabilities) = state.lang_detect(0, self.threads).ok()?;
        Some(
            candidates
                .iter()
                .filter_map(|code| {
                    let id = whisper_rs::get_lang_id(code)? as usize;
                    probabilities.get(id).map(|p| (code.clone(), *p))
                })
                .collect(),
        )
    }

    fn audio_ctx_for(&self, samples: usize) -> i32 {
        match self.audio_context {
            // 0 tells whisper.cpp to use the full window.
            AudioContext::Full => 0,
            AudioContext::Fitted { min_frames } => {
                // One frame per 20 ms, plus a second of margin so the end of the audio is never cut. Rounded up
                // to a few fixed sizes: on a GPU every new size costs a reallocation of the compute graph.
                let needed = (samples as f64 / SAMPLE_RATE as f64 * 50.0).ceil() as i32 + 50;
                let frames = (needed.max(min_frames) + FITTED_STEP - 1) / FITTED_STEP * FITTED_STEP;
                if frames >= FULL_AUDIO_CTX {
                    0
                } else {
                    frames
                }
            }
        }
    }
}

/// What whisper.cpp was built with and found on this processor ("AVX2 = 1 | NEON = 0 …"). Without AVX2 on a
/// PC, transcription is tens of times slower: this line is the first thing to read when Plume is slow.
pub fn system_info() -> String {
    whisper_rs::print_system_info().trim().to_string()
}

/// whisper.cpp prints its loading report on stderr: route it to the `log` crate instead, once.
fn quiet_logs() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // `PLUME_WHISPER_LOG`: keep whisper.cpp's own output (model, back end, timings), to diagnose a slow machine.
        if std::env::var_os("PLUME_WHISPER_LOG").is_none() {
            whisper_rs::install_logging_hooks();
        }
    });
}

/// Number of fast cores. Whisper slows down when its threads land on efficiency cores, so a MacBook Air
/// (4 fast, 4 slow) gets 4 threads where a 10-core machine gets 8.
pub fn fast_cores() -> usize {
    let logical = std::thread::available_parallelism().map(usize::from).unwrap_or(4);
    // Without the detail: half of the logical cores (hyper-threading, or a mix of fast and slow cores).
    let guess = if logical > 4 { logical / 2 } else { logical };
    let fast = performance_cores().unwrap_or(guess);
    fast.clamp(2, 8)
}

#[cfg(target_os = "macos")]
fn performance_cores() -> Option<usize> {
    let output = std::process::Command::new("/usr/sbin/sysctl").args(["-n", "hw.perflevel0.physicalcpu"]).output().ok()?;
    String::from_utf8_lossy(&output.stdout).trim().parse().ok()
}

#[cfg(not(target_os = "macos"))]
fn performance_cores() -> Option<usize> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fitted_window_sizes() {
        let fitted = |seconds: f64| {
            let needed = (seconds * 50.0).ceil() as i32 + 50;
            let frames = (needed.max(SAFE_FITTED_FRAMES) + FITTED_STEP - 1) / FITTED_STEP * FITTED_STEP;
            if frames >= FULL_AUDIO_CTX { 0 } else { frames }
        };
        assert_eq!(fitted(2.0), 750); // a short dictation: 15 s window
        assert_eq!(fitted(14.0), 750);
        assert_eq!(fitted(14.5), 1000);
        assert_eq!(fitted(19.5), 1250);
        assert_eq!(fitted(24.5), 0); // close to 30 s: the full window
        assert_eq!(fitted(29.0), 0);
    }

    #[test]
    fn fast_cores_stays_in_range() {
        let n = fast_cores();
        assert!((2..=8).contains(&n));
    }
}
