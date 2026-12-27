//! Plume's engine: everything between the microphone and the text, without any window.

pub mod audio;
pub mod cleanup;
pub mod llm;
pub mod models;
pub mod recordings;
pub mod resample;
pub mod session;
pub mod sounds;
pub mod transcriber;

pub use plume_speech::is_supported;

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("no microphone available")]
    NoInput,
    #[error("microphone: {0}")]
    Audio(String),
    #[error("transcription: {0}")]
    Transcription(String),
    #[error("download: {0}")]
    Download(String),
    #[error("{0}")]
    Io(#[from] std::io::Error),
}
