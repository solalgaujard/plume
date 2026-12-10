//! Whisper inside the app: whisper.cpp linked as a library, the model loaded once and kept in memory.
//!
//! The decoding parameters are the ones Plume was tuned with (`whisper-server -t 8 -nt --suppress-nst --vad`
//! queried with `temperature=0`): greedy decoding, two candidates, every call independent. Continuity between
//! chunks goes through the prompt, never through the model state.
//!
//! The voice detector runs here, before Whisper: whisper.cpp only applies its `vad` parameters in `whisper_full`,
//! and whisper-rs calls `whisper_full_with_state`, where they are ignored.

use std::path::Path;
use std::sync::{Mutex, TryLockError};
use std::time::{Duration, Instant, SystemTime};

use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState, WhisperVadContext,
    WhisperVadContextParams, WhisperVadParams,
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
    pub stages: Stages,
}

/// Where the time of one transcription went, in seconds. Written in the log beside each chunk: on a machine where
/// Plume is slow, this line says which step to look at.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stages {
    /// Choosing among several spoken languages: one more pass of the encoder. Zero with a single language.
    pub language: f64,
    /// The voice detector.
    pub detector: f64,
    /// Waiting for the model while another chunk, or the wake-up, was using it.
    pub queue: f64,
    /// Whisper itself.
    pub whisper: f64,
}

impl std::fmt::Display for Stages {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.language > 0.0 {
            write!(f, "language {:.2}s, ", self.language)?;
        }
        write!(f, "detector {:.2}s, queue {:.2}s, whisper {:.2}s", self.detector, self.queue, self.whisper)
    }
}

/// A model that has not been used goes cold: the system compresses its memory or moves it to the disk, and the
/// next dictation waits while it comes back. Measured: 5 to 7.6 s for ten seconds of speech on a MacBook Air with
/// 8 GB and a full swap file, against 0.75 s at its start-up test; 2 to 5 s for the first dictation after a few
/// hours on a Mac with 24 GB, against 0.63 s when dictations follow one another (0.67 s after one to five
/// minutes). Under this delay since its last use, the model is always taken as warm and left alone.
pub const WARM_FOR: Duration = Duration::from_secs(30);

/// What a wake-up of the model cost, in seconds, and how long the model had been left alone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Woken {
    pub unused: f64,
    pub whisper: f64,
    pub detector: f64,
}

pub struct WhisperEngine {
    // Declared before `context`: the state must be freed first.
    // Whoever computes holds this lock, the voice detector included: one computation at a time. Two at once, on
    // more threads than the machine has cores, wait for one another and collapse (a dictation started during a
    // wake-up spent 27 s in Whisper instead of 2 on a machine with four threads, while the detector of the
    // wake-up was running beside it).
    state: Mutex<WhisperState>,
    context: WhisperContext,
    /// The voice detector (Silero). Whisper only ever hears what it keeps.
    vad: Option<Mutex<WhisperVadContext>>,
    threads: usize,
    audio_context: AudioContext,
    /// When Whisper last ran, whatever for. By the clock of the wall: the hours a computer sleeps count, and the
    /// clock that measures durations stops during them.
    last_used: Mutex<SystemTime>,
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
        let vad = vad_model.filter(|p| p.exists()).and_then(load_vad);
        log::info!(
            "whisper loaded in {:.1}s (whisper.cpp {}, {} threads, gpu {}, voice detector {}); {}",
            started.elapsed().as_secs_f64(),
            whisper_rs::get_whisper_version(),
            threads,
            options.use_gpu,
            if vad.is_some() { "on" } else { "off" },
            system_info()
        );
        Ok(Self {
            state: Mutex::new(state),
            context,
            vad,
            threads,
            audio_context: options.audio_context,
            last_used: Mutex::new(SystemTime::now()),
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
        let audio_seconds = samples.len() as f64 / SAMPLE_RATE as f64;
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut stages = Stages { queue: started.elapsed().as_secs_f64(), ..Stages::default() };
        // Pauses and noise are taken out before Whisper: it writes a pause as "...", and a chunk that starts with
        // one, after a context that ends with dots, comes back as dots only.
        let detecting = Instant::now();
        let speech = self.speech_only(samples);
        let samples = speech.as_deref().unwrap_or(samples);
        stages.detector = detecting.elapsed().as_secs_f64();
        if samples.is_empty() {
            let timing = Timing { audio_seconds, seconds: started.elapsed().as_secs_f64(), stages };
            return Ok((String::new(), timing, language.to_string()));
        }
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
        let running = Instant::now();
        let outcome = state.full(params, samples);
        self.used_now();
        outcome.map_err(|e| EngineError::Whisper(format!("transcription failed: {e}")))?;
        let mut text = String::new();
        for segment in state.as_iter() {
            if let Ok(part) = segment.to_str_lossy() {
                text.push_str(&part);
            }
        }
        stages.whisper = running.elapsed().as_secs_f64();
        let timing = Timing { audio_seconds, seconds: started.elapsed().as_secs_f64(), stages };
        let used = whisper_rs::get_lang_str(state.full_lang_id_from_state()).unwrap_or(language).to_string();
        Ok((text.trim().to_string(), timing, used))
    }

    /// Probability of each candidate language for this audio, and what finding them cost. Free detection sometimes
    /// picks the wrong language on a short dictation (Dutch for French); restricted to the user's two or three
    /// languages, it cannot.
    pub fn language_scores(&self, samples: &[f32], candidates: &[String]) -> Option<(Vec<(String, f32)>, Stages)> {
        let asked = Instant::now();
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let queue = asked.elapsed().as_secs_f64();
        let running = Instant::now();
        state.pcm_to_mel(samples, self.threads).ok()?;
        let (_, probabilities) = state.lang_detect(0, self.threads).ok()?;
        self.used_now();
        let scores = candidates
            .iter()
            .filter_map(|code| {
                let id = whisper_rs::get_lang_id(code)? as usize;
                probabilities.get(id).map(|p| (code.clone(), *p))
            })
            .collect();
        Some((scores, Stages { language: running.elapsed().as_secs_f64(), queue, ..Stages::default() }))
    }

    /// Brings the model back before it is needed: called when a dictation starts, so that the wait falls while the
    /// person speaks and not after. `speech` is a few seconds of real voice. One pass of the encoder and one step
    /// of the decoder (what choosing a language does): every weight is read, on the processor or the graphics card
    /// the dictation will use, and no text is decoded, so the cost is bounded. Then the voice detector.
    ///
    /// Nothing is done, and `None` is returned, when the model was used less than `warm_for` ago, or is in use
    /// right now. A chunk that arrives during the wake-up waits for its end (whisper.cpp cannot be stopped inside
    /// the encoder), then runs on a warm model. On a cold model that wait is work the chunk would have done itself.
    /// On a warm one it is lost, when the dictation is shorter than the wake-up: 0.46 s on an M4 Pro, but as long
    /// as a short dictation on a processor alone. That is why `warm_for` grows with the cost of the wake-up on
    /// this machine (`Transcriber::wake`).
    pub fn wake(&self, speech: &[f32], warm_for: Duration) -> Option<Woken> {
        let mut state = match self.state.try_lock() {
            Ok(state) => state,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return None,
        };
        // A clock set back gives no duration: the model is then left alone, as it was before wake-ups existed.
        let unused = self.last_used.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).elapsed().unwrap_or_default();
        if unused < warm_for {
            return None;
        }
        let started = Instant::now();
        let woken = state.pcm_to_mel(speech, self.threads).and_then(|()| state.lang_detect(0, self.threads).map(|_| ()));
        self.used_now();
        if let Err(error) = woken {
            log::warn!("the model could not be woken ({error}): the dictation will wake it");
            return None;
        }
        let whisper = started.elapsed().as_secs_f64();
        // The detector too, before the model is given back: a chunk that is waiting must not compute beside it.
        let started = Instant::now();
        if let Some(vad) = &self.vad {
            let _ = vad.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).detect_speech(speech);
        }
        Some(Woken { unused: unused.as_secs_f64(), whisper, detector: started.elapsed().as_secs_f64() })
    }

    fn used_now(&self) {
        *self.last_used.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = SystemTime::now();
    }

    /// The speech of this audio, as whisper.cpp's `whisper_full` prepares it with `--vad`: that step is skipped by
    /// `whisper_full_with_state`, the call whisper-rs makes, so it is done here. Empty when nobody speaks; `None`
    /// without a detector, or when it fails (the whole audio is then transcribed).
    fn speech_only(&self, samples: &[f32]) -> Option<Vec<f32>> {
        self.speech_segments(samples).map(|segments| keep_speech(samples, &segments))
    }

    /// Where the voice detector hears speech, in hundredths of a second. `None` without a detector or if it fails.
    /// Does not wait for the model: for the command line, never beside a transcription.
    pub fn speech_segments(&self, samples: &[f32]) -> Option<Vec<(f32, f32)>> {
        let mut vad = self.vad.as_ref()?.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match vad.segments_from_samples(vad_params(), samples) {
            Ok(segments) => Some(segments.map(|s| (s.start, s.end)).collect()),
            Err(error) => {
                log::warn!("voice detector failed ({error}): the whole audio is transcribed");
                None
            }
        }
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

/// Pauses of half a second or more are taken out, with a fifth of a second kept on each side of the voice.
/// Measured on 60 French dictations, some of them dictated with a series playing in the room:
/// - whisper.cpp's own defaults (100 ms, 30 ms: what `whisper-server --vad` and Plume 1 ran with) also cut words
///   said softly between two breaths ("je sais pas si" came out as "pas si");
/// - at one second, a voice in the room during a pause stayed glued to the dictation and Whisper wrote it in
///   French it made up;
/// - at half a second, that voice is left out, and so are most stutters and written hesitations; the words
///   dictated are kept. A threshold above 0.5 was not steady from one run to the next.
fn vad_params() -> WhisperVadParams {
    let mut params = WhisperVadParams::new();
    params.set_threshold(0.5);
    params.set_min_speech_duration(250);
    params.set_min_silence_duration(500);
    params.set_max_speech_duration(f32::MAX);
    params.set_speech_pad(200);
    params.set_samples_overlap(VAD_OVERLAP_SECONDS);
    params
}

/// Each stretch of speech is kept a tenth of a second past its end, and followed by a tenth of a second of silence.
const VAD_OVERLAP_SECONDS: f32 = 0.1;
const VAD_GAP: usize = SAMPLE_RATE / 10;

fn load_vad(model: &Path) -> Option<Mutex<WhisperVadContext>> {
    // One thread on the processor. The model is under a megabyte and runs once per 32 ms of audio, each run ending
    // with the threads waiting for one another: with more threads than cores (whisper.cpp's default is four, a
    // small PC or a test machine has two) those waits collapse, and 11 s of speech took 668 s on Windows.
    let mut params = WhisperVadContextParams::default();
    params.set_n_threads(1);
    match WhisperVadContext::new(model.to_str()?, params) {
        Ok(vad) => Some(Mutex::new(vad)),
        Err(error) => {
            log::warn!("the voice detector could not be loaded ({error}): pauses are sent to Whisper");
            None
        }
    }
}

/// The stretches of speech put end to end, as `whisper_vad` of whisper.cpp does: every stretch but the last runs
/// a little past its end and is followed by a short silence. `segments` are in hundredths of a second.
fn keep_speech(samples: &[f32], segments: &[(f32, f32)]) -> Vec<f32> {
    let Some(last_sample) = samples.len().checked_sub(1) else { return Vec::new() };
    let at = |hundredths: f32| ((f64::from(hundredths) / 100.0 * SAMPLE_RATE as f64 + 0.5) as usize).min(last_sample);
    let overlap = (VAD_OVERLAP_SECONDS * SAMPLE_RATE as f32) as usize;
    let mut speech = Vec::new();
    for (i, &(start, end)) in segments.iter().enumerate() {
        let followed = i + 1 < segments.len();
        let start = at(start);
        let end = if followed { (at(end) + overlap).min(last_sample) } else { at(end) };
        if end > start {
            speech.extend_from_slice(&samples[start..end]);
            if followed {
                speech.resize(speech.len() + VAD_GAP, 0.0);
            }
        }
    }
    speech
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
    fn only_the_speech_is_kept() {
        // Ten seconds numbered by their sample, so that what is kept can be told apart.
        let audio: Vec<f32> = (0..10 * SAMPLE_RATE).map(|i| i as f32).collect();
        // Nobody speaks: nothing goes to Whisper.
        assert!(keep_speech(&audio, &[]).is_empty());
        // One stretch, from 1 s to 2.5 s: kept as it is.
        let one = keep_speech(&audio, &[(100.0, 250.0)]);
        assert_eq!(one.len(), 24_000);
        assert_eq!((one[0], one[23_999]), (16_000.0, 39_999.0));
        // Two stretches: the first runs a tenth of a second longer and is followed by a tenth of a second of silence.
        let two = keep_speech(&audio, &[(100.0, 200.0), (700.0, 800.0)]);
        assert_eq!(two.len(), 16_000 + 1_600 + 1_600 + 16_000);
        assert_eq!(two[17_599], 33_599.0);
        assert!(two[17_600..19_200].iter().all(|v| *v == 0.0));
        assert_eq!((two[19_200], *two.last().unwrap()), (112_000.0, 127_999.0));
        // A stretch that ends with the audio stays inside it.
        let end = keep_speech(&audio, &[(900.0, 1000.0)]);
        assert_eq!(end.len(), 15_999);
        assert!(keep_speech(&[], &[(0.0, 100.0)]).is_empty());
    }

    #[test]
    fn the_stages_are_written_for_the_log() {
        let one_language = Stages { detector: 0.04, queue: 0.0, whisper: 0.584, ..Stages::default() };
        assert_eq!(one_language.to_string(), "detector 0.04s, queue 0.00s, whisper 0.58s");
        let several = Stages { language: 0.31, queue: 4.9, ..one_language };
        assert_eq!(several.to_string(), "language 0.31s, detector 0.04s, queue 4.90s, whisper 0.58s");
    }

    #[test]
    fn fast_cores_stays_in_range() {
        let n = fast_cores();
        assert!((2..=8).contains(&n));
    }
}
