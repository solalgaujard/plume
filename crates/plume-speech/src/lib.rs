//! Speech recognition: a model file and 16 kHz audio in, words out.
//!
//! whisper.cpp does the work. It runs two families of models: Parakeet (25 European languages, found by itself) and
//! Whisper (the others, the language is given).

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::Path;
use std::ptr::NonNull;
use std::sync::Once;

/// Audio is mono, at this many samples per second.
pub const SAMPLE_RATE: usize = 16_000;

mod ffi {
    use super::*;

    #[repr(C)]
    pub struct Speech {
        _opaque: [u8; 0],
    }
    pub type Piece = extern "C" fn(*mut c_void, *const c_char, f32);
    pub type Sink = extern "C" fn(c_int, *const c_char, *mut c_void);

    extern "C" {
        pub fn plume_speech_load(model: *const c_char, detector: *const c_char, gpu: bool) -> *mut Speech;
        pub fn plume_speech_run(
            speech: *mut Speech,
            samples: *const f32,
            count: c_int,
            threads: c_int,
            language: *const c_char,
            prompt: *const c_char,
            piece: Piece,
            words: *mut c_void,
        ) -> c_int;
        pub fn plume_speech_free(speech: *mut Speech);
        pub fn plume_speech_log(sink: Sink);
    }
}

/// A word as it was heard, with its punctuation, and how sure the model is of it (0 to 1).
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub text: String,
    pub confidence: f32,
}

/// What Whisper needs to be told. Parakeet needs none of it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Hints<'a> {
    /// Code of the language spoken ("ja").
    pub language: &'a str,
    /// Words to spell this way, and the text that comes just before.
    pub prompt: &'a str,
}

/// A model in memory. Loading takes a fraction of a second, so it does not have to stay there.
pub struct Speech {
    model: NonNull<ffi::Speech>,
    threads: c_int,
}

// whisper.cpp ties nothing to a thread; `transcribe` takes `&mut self`, so there is one computation at a time.
unsafe impl Send for Speech {}

/// The model could not be loaded, or the computation failed: this instance is of no more use, load another one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure(pub String);

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Failure {}

/// Whether whisper.cpp, as `build.rs` builds it, runs on this processor. Otherwise the system would end the program.
pub fn is_supported() -> bool {
    #[cfg(target_arch = "x86_64")]
    return is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") && is_x86_feature_detected!("f16c") && is_x86_feature_detected!("bmi2");
    #[cfg(not(target_arch = "x86_64"))]
    true
}

impl Speech {
    /// `detector`: the voice detector that goes with a Whisper model; `None` for a Parakeet model.
    /// `gpu`: compute on the graphics card when there is one.
    pub fn load(model: &Path, detector: Option<&Path>, gpu: bool) -> Result<Speech, Failure> {
        if !is_supported() {
            return Err(Failure("this processor does not have the AVX2 instructions".into()));
        }
        route_logs();
        let path = |p: &Path| CString::new(p.to_string_lossy().as_bytes()).map_err(|e| Failure(e.to_string()));
        let (model_path, detector) = (path(model)?, detector.map(path).transpose()?);
        let detector = detector.as_ref().map_or(std::ptr::null(), |d| d.as_ptr());
        // SAFETY: both strings outlive the call, which copies them.
        let loaded = unsafe { ffi::plume_speech_load(model_path.as_ptr(), detector, gpu) };
        NonNull::new(loaded)
            .map(|loaded| Speech { model: loaded, threads: threads(gpu) as c_int })
            .ok_or_else(|| Failure(format!("{} could not be loaded", model.display())))
    }

    /// The words of `samples`, none when nobody speaks.
    pub fn transcribe(&mut self, samples: &[f32], hints: Hints) -> Result<Vec<Word>, Failure> {
        let text = |s: &str| CString::new(s.replace('\0', "")).unwrap_or_default();
        let (language, prompt) = (text(hints.language), text(hints.prompt));
        let mut pieces: Vec<(String, f32)> = Vec::new();
        // SAFETY: the model is alive, `samples` and the strings outlive the call, and `collect` is only called during
        // it, with the pointer to `pieces` given here.
        let code = unsafe {
            ffi::plume_speech_run(
                self.model.as_ptr(),
                samples.as_ptr(),
                samples.len() as c_int,
                self.threads,
                language.as_ptr(),
                prompt.as_ptr(),
                collect,
                (&mut pieces as *mut Vec<(String, f32)>).cast(),
            )
        };
        if code == 0 {
            Ok(words(&pieces))
        } else {
            Err(Failure(format!("the computation failed (code {code})")))
        }
    }
}

impl Drop for Speech {
    fn drop(&mut self) {
        // SAFETY: created by `plume_speech_load`, freed once.
        unsafe { ffi::plume_speech_free(self.model.as_ptr()) };
    }
}

extern "C" fn collect(pieces: *mut c_void, text: *const c_char, confidence: f32) {
    // SAFETY: called by `plume_speech_run` with the pointer `transcribe` gave it and a C string.
    let (pieces, text) = unsafe { (&mut *pieces.cast::<Vec<(String, f32)>>(), CStr::from_ptr(text)) };
    pieces.push((text.to_string_lossy().into_owned(), confidence));
}

/// Puts together the pieces a model writes: "▁Bon", "jour", "," make the word "Bonjour,". A word is as sure as its
/// least sure piece; punctuation, often a matter of taste, does not count.
fn words(pieces: &[(String, f32)]) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    let mut open = false;
    for (piece, confidence) in pieces {
        for (i, part) in piece.replace('▁', " ").split(' ').enumerate() {
            open &= i == 0;
            if part.is_empty() {
                continue;
            }
            if !open {
                words.push(Word { text: String::new(), confidence: 1.0 });
                open = true;
            }
            let word = words.last_mut().expect("a word was just opened");
            word.text.push_str(part);
            if part.chars().any(char::is_alphanumeric) {
                word.confidence = word.confidence.min(*confidence);
            }
        }
    }
    words
}

/// The graphics card of an Apple chip needs few threads beside it. The processor alone uses its fast cores, eight at most:
/// threads wait for one another, and one on a slow or busy core holds all the others.
fn threads(gpu: bool) -> usize {
    if gpu && cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        return 4;
    }
    let logical = std::thread::available_parallelism().map_or(4, usize::from);
    if logical > 4 { (logical / 2).min(8) } else { logical }
}

/// whisper.cpp writes on stderr by itself: its warnings and errors go to the log, the rest nowhere.
fn route_logs() {
    static ONCE: Once = Once::new();
    // SAFETY: the sink is a plain function that stays valid.
    ONCE.call_once(|| unsafe { ffi::plume_speech_log(sink) });
}

extern "C" fn sink(level: c_int, text: *const c_char, _: *mut c_void) {
    let severity = match level {
        3 => log::Level::Warn,
        4 => log::Level::Error,
        _ => return,
    };
    if !text.is_null() {
        // SAFETY: whisper.cpp gives a C string.
        log::log!(severity, "{}", unsafe { CStr::from_ptr(text) }.to_string_lossy().trim());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pieces(list: &[(&str, f32)]) -> Vec<(String, f32)> {
        list.iter().map(|(t, c)| (t.to_string(), *c)).collect()
    }

    fn word(text: &str, confidence: f32) -> Word {
        Word { text: text.into(), confidence }
    }

    #[test]
    fn pieces_make_words() {
        let heard = words(&pieces(&[("▁Bon", 0.9), ("jour", 0.8), (",", 0.2), ("▁", 1.0), ("Ca", 0.7), ("mille", 0.6), (".", 1.0)]));
        assert_eq!(heard, [word("Bonjour,", 0.8), word("Camille.", 0.6)]);
    }

    #[test]
    fn a_whisper_segment_is_cut_at_its_spaces() {
        assert_eq!(words(&pieces(&[(" ask not", 1.0), (" what", 1.0)])), [word("ask", 1.0), word("not", 1.0), word("what", 1.0)]);
        assert_eq!(words(&[]), []);
    }

    #[test]
    fn a_missing_model_is_refused() {
        assert!(Speech::load(Path::new("nowhere.bin"), None, false).is_err());
    }
}
