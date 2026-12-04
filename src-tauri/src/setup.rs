//! Getting transcription ready: which model this machine runs, downloading it, loading it, measuring it.
//! Also the one-time import of the data of the Mac-only Plume 1.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use plume_core::whisper_state::WhisperState;
use plume_engine::models::{Model, VAD};

use crate::state::{lock, Plume};

/// Above this wait for a short dictation, even with the fitted window, `auto` moves to the next lighter model.
const TOO_SLOW_SECONDS: f64 = 2.5;
const MACHINE_FILE: &str = "machine.json";

/// The model `auto` starts from on this machine. With a GPU (Metal on Mac, Vulkan or CUDA builds on Windows)
/// the large model answers in well under a second. On a processor alone it takes two seconds on the fastest
/// laptops, so the medium one is the default there; the speed test confirms or corrects the choice.
pub fn default_auto_model() -> Model {
    if cfg!(target_os = "macos") || cfg!(feature = "vulkan") || cfg!(feature = "cuda") {
        Model::LargeTurbo
    } else {
        Model::Small
    }
}

/// What was learned about this machine on earlier runs: the model `auto` settled on, the measured speeds.
pub fn read_machine(plume: &Plume) {
    let Ok(text) = fs::read_to_string(plume.paths.data.join(MACHINE_FILE)) else { return };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else { return };
    if let Some(model) = value["autoModel"].as_str().and_then(Model::from_key) {
        *lock(&plume.auto_model) = model;
    }
    if let Some(speeds) = value["speeds"].as_object() {
        let mut known = lock(&plume.speeds);
        for model in Model::ALL {
            if let Some(speed) = speeds.get(model.key()).and_then(|v| v.as_f64()) {
                known.insert(model.key(), speed);
            }
        }
    }
}

fn write_machine(plume: &Plume) {
    let value = serde_json::json!({ "autoModel": lock(&plume.auto_model).key(), "speeds": *lock(&plume.speeds) });
    let _ = fs::write(plume.paths.data.join(MACHINE_FILE), serde_json::to_string_pretty(&value).unwrap_or_default());
}

fn set_state(plume: &Plume, state: WhisperState) {
    let mut current = lock(&plume.transcription);
    if *current != state {
        *current = state;
        drop(current);
        plume.emit_status();
    }
}

/// Downloads what is missing, loads the wanted model and measures it. Runs on its own thread; safe to call
/// again when the setting changes.
pub fn prepare(plume: Arc<Plume>) {
    std::thread::spawn(move || loop {
        let model = plume.wanted_model();
        match load(&plume, model) {
            Ok(seconds) => {
                let auto = plume.settings().transcription_model == plume_core::settings::TranscriptionModel::Auto;
                let lighter = match model {
                    Model::LargeTurbo => Some(Model::Small),
                    Model::Small => Some(Model::Base),
                    Model::Base => None,
                };
                if let (true, true, Some(lighter)) = (auto, seconds > TOO_SLOW_SECONDS, lighter) {
                    log::warn!("{} takes {seconds:.1}s for a short dictation on this machine: moving to {}", model.key(), lighter.key());
                    *lock(&plume.auto_model) = lighter;
                    write_machine(&plume);
                    continue;
                }
                set_state(&plume, WhisperState::Ready);
                plume.emit_system();
                return;
            }
            Err(message) => {
                log::error!("transcription not ready: {message}");
                set_state(&plume, WhisperState::Failed(message));
                return;
            }
        }
    });
}

/// Returns the seconds this machine takes for a short dictation with this model.
fn load(plume: &Arc<Plume>, model: Model) -> Result<f64, String> {
    set_state(plume, WhisperState::Loading);
    let files = [model.file(), VAD];
    // A model already on this machine (Plume 1) is taken instead of being downloaded again.
    if let Some(legacy) = &plume.paths.legacy {
        for file in &files {
            if let Err(error) = plume.models.adopt(file, &legacy.join("models")) {
                log::warn!("model of the previous install not taken: {error}");
            }
        }
    }
    if !plume.models.missing(&files).is_empty() {
        set_state(plume, WhisperState::Downloading { percent: 0 });
        let progress_plume = plume.clone();
        plume
            .models
            .ensure(&files, move |done| set_state(&progress_plume, WhisperState::Downloading { percent: (done * 100.0) as i64 }))
            .map_err(|e| e.to_string())?;
        set_state(plume, WhisperState::Loading);
    }
    let vad = plume.models.path(&VAD);
    let test = plume.transcriber.load(&plume.models.path(&model.file()), Some(&vad), true).map_err(|e| e.to_string())?;
    *lock(&plume.loaded_model) = Some(model);
    // Six seconds of audio were transcribed in `test.seconds`.
    lock(&plume.speeds).insert(model.key(), 6.0 / test.seconds.max(0.001));
    write_machine(plume);
    Ok(test.seconds)
}

/// Downloads a model without loading it (the Settings page offers each model).
pub fn download(plume: &Arc<Plume>, model: Model) -> Result<(), String> {
    let result = plume.models.ensure(&[model.file(), VAD], |_| {}).map_err(|e| e.to_string());
    plume.emit_system();
    result
}

/// First start on a Mac that had Plume 1: its settings, dictionary, history and counters are copied (never
/// moved or changed) so that nothing is lost. Returns true when something was imported.
pub fn import_legacy(data: &Path, legacy: Option<&Path>) -> bool {
    let Some(legacy) = legacy else { return false };
    if data.join("settings.json").exists() || data.join("history.jsonl").exists() {
        return false;
    }
    if fs::create_dir_all(data).is_err() {
        return false;
    }
    let mut imported = false;
    for name in ["settings.json", "history.jsonl", "stats.json", "revue.json"] {
        if fs::copy(legacy.join(name), data.join(name)).is_ok() {
            imported = true;
        }
    }
    if let Ok(entries) = fs::read_dir(legacy.join("archives")) {
        let _ = fs::create_dir_all(data.join("archives"));
        for entry in entries.flatten() {
            let _ = fs::copy(entry.path(), data.join("archives").join(entry.file_name()));
        }
    }
    imported
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("plume-setup-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_previous_install_is_copied_once_and_left_untouched() {
        let legacy = folder("legacy");
        let data = folder("data").join("Plume");
        fs::write(legacy.join("settings.json"), b"{\"hotkey\":\"fn\"}").unwrap();
        fs::write(legacy.join("history.jsonl"), b"{}\n").unwrap();
        fs::create_dir_all(legacy.join("archives")).unwrap();
        fs::write(legacy.join("archives").join("historique-2026-10.jsonl"), b"x").unwrap();
        assert!(import_legacy(&data, Some(&legacy)));
        assert_eq!(fs::read(data.join("settings.json")).unwrap(), b"{\"hotkey\":\"fn\"}");
        assert!(data.join("archives").join("historique-2026-10.jsonl").exists());
        assert!(legacy.join("settings.json").exists(), "the previous install keeps its files");
        // A second start imports nothing: the new data would be overwritten.
        fs::write(data.join("settings.json"), b"{\"hotkey\":\"rightOption\"}").unwrap();
        assert!(!import_legacy(&data, Some(&legacy)));
        assert_eq!(fs::read(data.join("settings.json")).unwrap(), b"{\"hotkey\":\"rightOption\"}");
    }

    #[test]
    fn nothing_to_import_without_a_previous_install() {
        assert!(!import_legacy(&folder("alone"), None));
    }
}
