//! Plume engine: everything between the microphone and the text, without any window.
//!
//! - `audio`: microphone capture, converted on the fly to 16 kHz mono
//! - `whisper`: whisper.cpp, model loaded once
//! - `models`: the model catalogue, downloads and checksums
//! - `session`: one dictation, cut into chunks and transcribed while the person speaks
//! - `cleanup`, `llm`: the optional AI clean-up and the models behind it
//! - `recordings`: the audio of each dictation, saved while speaking

pub mod audio;
pub mod cleanup;
pub mod llm;
pub mod models;
pub mod recordings;
pub mod resample;
pub mod session;
pub mod sounds;
pub mod transcriber;
pub mod whisper;

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("no microphone available")]
    NoInput,
    #[error("microphone: {0}")]
    Audio(String),
    #[error("transcription model missing: {0}")]
    ModelMissing(String),
    #[error("whisper: {0}")]
    Whisper(String),
    #[error("download: {0}")]
    Download(String),
    #[error("{0}")]
    Io(#[from] std::io::Error),
}
