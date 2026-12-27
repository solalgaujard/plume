//! Getting the speech model ready: the one the spoken language needs, downloaded the first time.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use plume_core::Lang;
use plume_engine::models::Model;
use serde::Serialize;

use crate::state::{lock, Plume};

/// Where the speech model stands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Readiness {
    Downloading { percent: u8 },
    Ready,
    Failed { message: String },
}

impl Readiness {
    pub fn text(&self, lang: Lang) -> String {
        match self {
            Readiness::Downloading { percent } => lang.pick(&format!("Téléchargement du modèle vocal : {percent} %"), &format!("Downloading the speech model: {percent}%")).into(),
            Readiness::Ready => lang.pick("Prêt", "Ready").into(),
            Readiness::Failed { message } => message.clone(),
        }
    }
}

/// Seconds before each new attempt at a download that failed; the last one repeats.
const RETRIES: [u64; 4] = [20, 60, 120, 300];

/// Makes the model of the spoken language the one in use, downloading it if needed. Runs on its own thread; called
/// again when the language changes, the newer call takes over.
pub fn prepare(plume: &Arc<Plume>) {
    if !plume_engine::is_supported() {
        let message = plume.lang().pick("Le processeur de cet ordinateur est trop ancien pour Plume (il lui faut AVX2).", "The processor of this computer is too old for Plume (it needs AVX2).");
        return set(plume, Readiness::Failed { message: message.into() });
    }
    let run = plume.preparations.fetch_add(1, Ordering::SeqCst) + 1;
    let plume = plume.clone();
    std::thread::spawn(move || {
        let superseded = || plume.preparations.load(Ordering::SeqCst) != run;
        let model = Model::for_language(&plume.settings().language);
        if plume.models.installed(model).is_none() {
            // Until the download ends, dictation goes on with the other model if it is here.
            if let Some(other) = Model::ALL.into_iter().find_map(|m| plume.models.installed(m)) {
                plume.transcriber.use_model(other);
            }
            set(&plume, Readiness::Downloading { percent: 0 });
        }
        for attempt in 0.. {
            let progress = |done: f64| set(&plume, Readiness::Downloading { percent: (done * 100.0) as u8 });
            match plume.models.ensure(model.files(), progress) {
                Ok(()) => break,
                Err(error) => log::warn!("{} not downloaded: {error}", model.name()),
            }
            let message = plume.lang().pick(
                "Le modèle vocal n'a pas pu être téléchargé. Plume réessaie seule : vérifie la connexion internet.",
                "The speech model could not be downloaded. Plume keeps trying by itself: check the internet connection.",
            );
            set(&plume, Readiness::Failed { message: message.into() });
            for _ in 0..RETRIES[RETRIES.len().min(attempt + 1) - 1] {
                std::thread::sleep(Duration::from_secs(1));
                if superseded() {
                    return;
                }
            }
        }
        if let (false, Some(files)) = (superseded(), plume.models.installed(model)) {
            plume.transcriber.use_model(files);
            plume.models.keep_only(model);
            set(&plume, Readiness::Ready);
            log::info!("speech model: {}", model.name());
            plume.emit_system();
            plume.transcriber.rehearse();
        }
    });
}

fn set(plume: &Plume, readiness: Readiness) {
    let mut current = lock(&plume.readiness);
    if *current != readiness {
        *current = readiness;
        drop(current);
        plume.emit_status();
    }
}
