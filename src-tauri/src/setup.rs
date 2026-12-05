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
/// `auto` moves up to the large model when it is expected to answer within this.
const FAST_ENOUGH_SECONDS: f64 = 2.0;
const MACHINE_FILE: &str = "machine.json";

/// What `auto` does after the speed test of the model it just loaded.
#[derive(Debug, PartialEq)]
pub enum AutoMove {
    Keep,
    /// Too slow on this machine: use this lighter model, and never try the heavier one again by itself.
    Lighter(Model),
    /// This machine can afford the large model.
    Larger(Model),
}

/// Decides from the measured speed. `seconds`: time for a six-second dictation; `fitted`: measured with the
/// fitted window; `settled`: `auto` already stepped down on this machine.
///
/// The large model is twice as accurate as the medium one (4 % of word errors against 8 to 10 %), so a
/// machine that starts on the medium model (a PC without a GPU build) is moved up when its processor is
/// strong enough. Measured on four threads: the large model with the fitted window takes 3.4 times the medium
/// one with the fitted window, and 1.4 times the medium one with the full window.
pub fn auto_move(model: Model, seconds: f64, fitted: bool, settled: bool) -> AutoMove {
    if seconds > TOO_SLOW_SECONDS {
        return match model {
            Model::LargeTurbo => AutoMove::Lighter(Model::Small),
            Model::Small => AutoMove::Lighter(Model::Base),
            Model::Base => AutoMove::Keep,
        };
    }
    if model == Model::Small && !settled {
        let large_estimate = seconds * if fitted { 3.4 } else { 1.4 };
        if large_estimate <= FAST_ENOUGH_SECONDS {
            return AutoMove::Larger(Model::LargeTurbo);
        }
    }
    AutoMove::Keep
}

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
    plume.auto_settled.store(value["autoSettled"].as_bool().unwrap_or(false), std::sync::atomic::Ordering::Relaxed);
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
    let value = serde_json::json!({
        "autoModel": lock(&plume.auto_model).key(),
        "autoSettled": plume.auto_settled.load(std::sync::atomic::Ordering::Relaxed),
        "speeds": *lock(&plume.speeds),
    });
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

/// What to run while the wanted model is not on this machine: the most accurate one that is.
pub fn stand_in(wanted: Model, present: &[Model]) -> Option<Model> {
    present.iter().copied().find(|m| *m != wanted)
}

/// Seconds before trying again to fetch a model that could not be downloaded; the last one repeats.
/// With a model in memory dictation works meanwhile, so there is no hurry. With none, Plume is of no use until
/// the download goes through: it tries again soon.
const RETRY_WHILE_RUNNING: [u64; 4] = [120, 600, 1800, 3600];
const RETRY_WHILE_EMPTY: [u64; 4] = [20, 60, 120, 300];

/// Waits, a second at a time; false when a newer `prepare` took over meanwhile.
fn wait(seconds: u64, superseded: impl Fn() -> bool) -> bool {
    for _ in 0..seconds {
        std::thread::sleep(std::time::Duration::from_secs(1));
        if superseded() {
            return false;
        }
    }
    true
}

/// Downloads what is missing, loads the wanted model and measures it. Runs on its own thread; safe to call
/// again when the setting changes: the newer call takes over and the older one stops at its next step.
///
/// Dictation never waits for the network when it does not have to. If the wanted model is not on this machine
/// but another one is, that one is loaded first; and if the wanted one cannot be fetched (offline, download
/// cut), Plume keeps running on what it has and tries again later.
pub fn prepare(plume: Arc<Plume>) {
    use std::sync::atomic::Ordering;
    let run = plume.prepare_run.fetch_add(1, Ordering::SeqCst) + 1;
    let superseded = move |plume: &Plume| plume.prepare_run.load(Ordering::SeqCst) != run;
    std::thread::spawn(move || {
        let mut failures = 0;
        loop {
            if superseded(&plume) {
                return;
            }
            let model = plume.wanted_model();
            if !plume.models.missing(&[model.file(), VAD]).is_empty() {
                if let Some(present) = stand_in(model, &plume.models.present()) {
                    if *lock(&plume.loaded_model) != Some(present) || !plume.transcriber.is_loaded() {
                        log::info!("{} is not on this machine yet: starting on {}", model.key(), present.key());
                        if let Err(error) = load(&plume, present) {
                            log::warn!("{} could not be loaded: {error}", present.key());
                        }
                    }
                }
            }
            match load(&plume, model) {
                Ok(test) => {
                    failures = 0;
                    let auto = plume.settings().transcription_model == plume_core::settings::TranscriptionModel::Auto;
                    let settled = plume.auto_settled.load(Ordering::Relaxed);
                    let decision = if auto { auto_move(model, test.seconds, test.fitted, settled) } else { AutoMove::Keep };
                    match decision {
                        AutoMove::Lighter(lighter) => {
                            log::warn!("{} takes {:.1}s for a short dictation on this machine: moving to {}", model.key(), test.seconds, lighter.key());
                            plume.auto_settled.store(true, Ordering::Relaxed);
                            *lock(&plume.auto_model) = lighter;
                            write_machine(&plume);
                            continue;
                        }
                        AutoMove::Larger(larger) => {
                            log::info!("{} takes {:.2}s for a short dictation: this machine can run {}", model.key(), test.seconds, larger.key());
                            // Dictation already works with the model in memory while the larger one downloads.
                            set_state(&plume, WhisperState::Ready);
                            *lock(&plume.auto_model) = larger;
                            write_machine(&plume);
                            continue;
                        }
                        AutoMove::Keep => {}
                    }
                    set_state(&plume, WhisperState::Ready);
                    plume.emit_system();
                    return;
                }
                Err(message) => {
                    if superseded(&plume) {
                        return;
                    }
                    let running = if plume.transcriber.is_loaded() { *lock(&plume.loaded_model) } else { None };
                    let step = failures.min(RETRY_WHILE_RUNNING.len() - 1);
                    failures += 1;
                    let seconds = match running {
                        // A model is in memory and dictation works: stay on it and try again later.
                        Some(running) => {
                            let seconds = RETRY_WHILE_RUNNING[step];
                            log::warn!("{} is not available ({message}): running on {}, trying again in {} min", model.key(), running.key(), seconds / 60);
                            set_state(&plume, WhisperState::Ready);
                            plume.emit_system();
                            seconds
                        }
                        None => {
                            log::error!("transcription not ready: {message}");
                            if plume.models.missing(&[model.file(), VAD]).is_empty() {
                                // The files are here and the model does not load: trying again would not help.
                                set_state(&plume, WhisperState::Failed(message));
                                return;
                            }
                            let seconds = RETRY_WHILE_EMPTY[step];
                            log::info!("trying the download again in {seconds} s");
                            let text = crate::controller::tr(
                                plume.lang(),
                                "Le modèle de transcription n'a pas pu être téléchargé. Plume réessaie seule : vérifie la connexion internet.",
                                "The transcription model could not be downloaded. Plume keeps trying by itself: check the internet connection.",
                            );
                            set_state(&plume, WhisperState::Failed(text.to_string()));
                            seconds
                        }
                    };
                    if !wait(seconds, || superseded(&plume)) {
                        return;
                    }
                }
            }
        }
    });
}

/// Returns how long this machine takes for a short dictation with this model.
fn load(plume: &Arc<Plume>, model: Model) -> Result<plume_engine::transcriber::SpeedTest, String> {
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
    Ok(test)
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
    fn auto_steps_down_when_a_model_is_too_slow_and_stays_there() {
        assert_eq!(auto_move(Model::LargeTurbo, 3.1, true, false), AutoMove::Lighter(Model::Small));
        assert_eq!(auto_move(Model::Small, 2.6, true, true), AutoMove::Lighter(Model::Base));
        assert_eq!(auto_move(Model::Base, 9.0, true, true), AutoMove::Keep);
        // A machine that stepped down from the large model is not sent back up to it.
        assert_eq!(auto_move(Model::Small, 0.3, false, true), AutoMove::Keep);
    }

    #[test]
    fn auto_steps_up_on_a_strong_processor() {
        // Medium in 0.9 s with the full window: the large one is expected around 1.3 s.
        assert_eq!(auto_move(Model::Small, 0.9, false, false), AutoMove::Larger(Model::LargeTurbo));
        // Medium in 1.2 s with the fitted window: the large one would take about 4 s.
        assert_eq!(auto_move(Model::Small, 1.2, true, false), AutoMove::Keep);
        // A fast large model stays.
        assert_eq!(auto_move(Model::LargeTurbo, 0.5, false, false), AutoMove::Keep);
    }

    #[test]
    fn the_stand_in_is_the_most_accurate_model_on_the_machine_other_than_the_wanted_one() {
        assert_eq!(stand_in(Model::LargeTurbo, &[Model::Small, Model::Base]), Some(Model::Small));
        assert_eq!(stand_in(Model::Small, &[Model::LargeTurbo, Model::Small]), Some(Model::LargeTurbo));
        assert_eq!(stand_in(Model::Base, &[Model::Base]), None);
        assert_eq!(stand_in(Model::LargeTurbo, &[]), None);
    }

    #[test]
    fn nothing_to_import_without_a_previous_install() {
        assert!(!import_legacy(&folder("alone"), None));
    }
}
