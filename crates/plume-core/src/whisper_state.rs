//! Where transcription stands (Swift `WhisperState`).

use crate::lang::Lang;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WhisperState {
    Loading,
    Downloading { percent: i64 },
    Ready,
    Failed(String),
}

impl WhisperState {
    pub fn is_ready(&self) -> bool {
        *self == WhisperState::Ready
    }

    /// Still preparing (the rest is ready or broken).
    pub fn is_preparing(&self) -> bool {
        matches!(self, WhisperState::Loading | WhisperState::Downloading { .. })
    }

    /// What the screen says (and `etat.json` in the Swift app).
    pub fn text(&self, lang: Lang) -> String {
        match (self, lang) {
            (WhisperState::Loading, Lang::Fr) => "Chargement du modèle…".into(),
            (WhisperState::Loading, Lang::En) => "Loading the model…".into(),
            (WhisperState::Downloading { percent }, Lang::Fr) => format!("Téléchargement du modèle de transcription : {percent} %"),
            (WhisperState::Downloading { percent }, Lang::En) => format!("Downloading the transcription model: {percent}%"),
            (WhisperState::Ready, Lang::Fr) => "Prêt".into(),
            (WhisperState::Ready, Lang::En) => "Ready".into(),
            (WhisperState::Failed(message), _) => message.clone(),
        }
    }
}
