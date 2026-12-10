//! The commands the interface calls. Names, arguments and results are those of `ui/src/backend/contract.ts`.
//! A command that fails rejects with a sentence in the interface language.

use std::sync::Arc;
use std::time::{Duration, Instant};

use plume_core::date::Timestamp;
use plume_core::history::HistoryEntry;
use plume_core::learner;
use plume_core::log::Level;
use plume_core::settings::{Settings, Style};
use plume_engine::cleanup::CleanOutcome;
use plume_engine::models::Model;
use plume_engine::session::{self, DictationContext};
use plume_platform::{Hotkey, PermissionKind};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};
use tauri_plugin_autostart::ManagerExt;

use crate::controller::{self, tr, Msg};
use crate::state::{lock, plume, Llms, Plume};

type Reply<T = Value> = Result<T, String>;

pub fn launch_at_login(app: &AppHandle) -> bool {
    app.autolaunch().is_enabled().unwrap_or(false)
}

fn permission_kind(kind: &str) -> Reply<PermissionKind> {
    match kind {
        "microphone" => Ok(PermissionKind::Microphone),
        "accessibility" => Ok(PermissionKind::Accessibility),
        other => Err(format!("unknown permission {other}")),
    }
}

fn uuid(id: &str) -> Reply<uuid::Uuid> {
    plume_core::json::parse_uuid(id).ok_or_else(|| format!("unknown dictation {id}"))
}

#[tauri::command]
pub fn get_state(app: AppHandle) -> Value {
    plume(&app).state_json()
}

/// Applies what a change of settings implies outside the settings file.
fn settings_changed(plume: &Arc<Plume>, before: &Settings, after: &Settings) {
    if before.hotkey != after.hotkey {
        if let Some(listener) = lock(&plume.listener).as_ref() {
            listener.set_hotkey(Hotkey::for_this_system(after.hotkey.raw()));
        }
        plume.send(Msg::HotkeyChanged);
    }
    if before.appearance != after.appearance {
        if let Some(window) = plume.app.get_webview_window("main") {
            crate::glass::apply_theme(&window, after.appearance.raw());
        }
    }
    if before.idle_pill != after.idle_pill && !plume.pill.is_shown() {
        plume.pill.rest(plume);
    }
    if before.transcription_model != after.transcription_model {
        crate::setup::prepare(plume.clone());
    }
    if before.language != after.language || before.interface_language != after.interface_language {
        crate::tray::refresh(&plume.app);
    }
    plume.emit("settings_changed", after.to_json());
    let _ = tauri::Emitter::emit_to(&plume.app, crate::pill::LABEL, "pill_config", pill_config(plume));
}

#[tauri::command]
pub fn update_settings(app: AppHandle, patch: Value) -> Reply {
    let plume = plume(&app);
    let before = plume.settings();
    let mut merged = before.to_json();
    if let (Some(target), Some(changes)) = (merged.as_object_mut(), patch.as_object()) {
        for (key, value) in changes {
            target.insert(key.clone(), value.clone());
        }
    }
    let after = Settings::from_json(&merged, plume.os).ok_or_else(|| "these settings cannot be read".to_string())?;
    lock(&plume.settings).set(after.clone());
    settings_changed(&plume, &before, &after);
    Ok(after.to_json())
}

#[tauri::command]
pub fn request_permission(app: AppHandle, kind: String) -> Reply<()> {
    plume_platform::request_permission(permission_kind(&kind)?);
    // The answer to a system prompt comes later: tell the interface when it does.
    let plume = plume(&app);
    std::thread::spawn(move || {
        for _ in 0..30 {
            std::thread::sleep(Duration::from_secs(1));
            plume.emit_status();
        }
    });
    Ok(())
}

#[tauri::command]
pub fn open_system_settings(pane: String) -> Reply<()> {
    match pane.as_str() {
        "microphone" => plume_platform::open_permission_settings(PermissionKind::Microphone),
        "accessibility" => plume_platform::open_permission_settings(PermissionKind::Accessibility),
        "keyboard" => {
            if cfg!(target_os = "macos") {
                let _ = std::process::Command::new("/usr/bin/open").arg("x-apple.systempreferences:com.apple.Keyboard-Settings.extension").spawn();
            }
        }
        other => return Err(format!("unknown settings pane {other}")),
    }
    Ok(())
}

#[tauri::command]
pub fn copy_text(text: String) {
    plume_platform::copy_to_clipboard(&text);
}

/// Pastes a text into the app that was in front before Plume: Plume steps aside, the previous app takes the
/// keyboard back, then the text is inserted there.
#[tauri::command]
pub fn paste_text(app: AppHandle, text: String) {
    let settings = plume(&app).settings();
    #[cfg(target_os = "macos")]
    let _ = app.hide();
    #[cfg(not(target_os = "macos"))]
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.minimize();
    }
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(350));
        controller::insert(&text, &settings);
    });
}

#[tauri::command]
pub fn correct_dictation(app: AppHandle, id: String, text: String) -> Reply {
    let plume = plume(&app);
    let id = uuid(&id)?;
    let old = lock(&plume.history).items().iter().find(|e| e.id == id).cloned().ok_or_else(|| "this dictation is no longer in the history".to_string())?;
    lock(&plume.history).update(id, &text);
    let known = |word: &str| plume_platform::spelling_known(word, &["fr", "en"]).unwrap_or(true);
    let fixes = learner::corrections(&old.text, &text, &known);
    let learned = if fixes.is_empty() { Vec::new() } else { lock(&plume.settings).learn(&fixes, "historique") };
    if !learned.is_empty() {
        plume.emit("settings_changed", plume.settings().to_json());
    }
    let entry = HistoryEntry { text, ..old }.to_json();
    plume.emit("history_updated", entry.clone());
    crate::tray::refresh(&app);
    Ok(json!({ "entry": entry, "learned": learned, "corrections": fixes.len() }))
}

#[tauri::command]
pub fn remove_dictation(app: AppHandle, id: String) -> Reply {
    let plume = plume(&app);
    let (_, index) = lock(&plume.history).remove(uuid(&id)?).ok_or_else(|| "this dictation is no longer in the history".to_string())?;
    plume.emit("history_removed", json!({ "id": id }));
    crate::tray::refresh(&app);
    Ok(json!({ "index": index }))
}

#[tauri::command]
pub fn restore_dictation(app: AppHandle, entry: Value, index: usize) -> Reply<()> {
    let plume = plume(&app);
    let entry = HistoryEntry::from_json(&entry).ok_or_else(|| "this dictation cannot be read".to_string())?;
    lock(&plume.history).restore(entry, index);
    let all: Vec<Value> = lock(&plume.history).items().iter().map(|e| e.to_json()).collect();
    plume.emit("history_reset", Value::Array(all));
    crate::tray::refresh(&app);
    Ok(())
}

#[tauri::command]
pub fn clear_history(app: AppHandle) {
    let plume = plume(&app);
    lock(&plume.history).clear();
    plume.emit("history_reset", json!([]));
    plume.emit("stats_changed", plume.stats_json());
    crate::tray::refresh(&app);
}

#[tauri::command(async)]
pub fn run_review(app: AppHandle) -> String {
    crate::reviewer::run(&plume(&app))
}

#[tauri::command]
pub fn review_action(app: AppHandle, id: String, action: String) -> Reply<()> {
    crate::reviewer::act(&plume(&app), &id, &action)
}

#[tauri::command]
pub fn unlearn(app: AppHandle, from: Option<String>, to: String) {
    let plume = plume(&app);
    lock(&plume.settings).unlearn(from.as_deref(), &to);
    plume.emit("settings_changed", plume.settings().to_json());
}

/// Runs the clean-up on a typed sentence with the current settings, as if it had been dictated in an app of
/// this style.
#[tauri::command(async)]
pub fn try_cleanup(app: AppHandle, text: String, style: String) -> Reply {
    let plume = plume(&app);
    let style = Style::from_raw(&style).ok_or_else(|| format!("unknown style {style}"))?;
    let settings = plume.settings();
    let engine = settings.engine_for(style);
    let ctx = DictationContext {
        settings: settings.clone(),
        style,
        app_name: "Plume".into(),
        app_id: String::new(),
        command: false,
        window_title: String::new(),
        sid: "essai".into(),
        interface: plume.lang(),
    };
    let spoken = plume_core::spoken_language::single(&settings.language);
    let started = Instant::now();
    let (text, outcome) = session::process(&text, &ctx, "", &spoken, &Llms { plume: Arc::downgrade(&plume) });
    let (kind, detail) = match outcome {
        None => ("unused", None),
        Some(CleanOutcome::Applied(_)) => ("applied", None),
        Some(CleanOutcome::Rejected(why)) => ("discarded", Some(why)),
        Some(CleanOutcome::Failed(why)) => ("failed", Some(why)),
    };
    Ok(json!({ "text": text, "seconds": started.elapsed().as_secs_f64(), "engine": engine.raw(), "outcome": kind, "detail": detail }))
}

#[tauri::command]
pub fn set_api_key(app: AppHandle, key: String) -> Reply<()> {
    let plume = plume(&app);
    plume.set_api_key(key.trim())?;
    plume.emit_system();
    Ok(())
}

#[tauri::command]
pub fn set_launch_at_login(app: AppHandle, on: bool) -> Reply<()> {
    let manager = app.autolaunch();
    if on { manager.enable() } else { manager.disable() }.map_err(|e| e.to_string())?;
    plume(&app).emit_system();
    Ok(())
}

#[tauri::command(async)]
pub fn list_apps(app: AppHandle) -> Value {
    let plume = plume(&app);
    let settings = plume.settings();
    let mut rules = serde_json::Map::new();
    for rule in &settings.app_rules {
        let info = plume_platform::app_info(&rule.bundle_id);
        rules.insert(rule.bundle_id.clone(), json!({ "installed": info.is_some(), "icon": info.and_then(|i| i.icon) }));
    }
    let mut running: Vec<Value> = plume_platform::running_apps()
        .into_iter()
        .filter(|a| !settings.app_rules.iter().any(|r| r.bundle_id.eq_ignore_ascii_case(&a.id)))
        .map(|a| json!({ "bundleID": a.id, "name": a.name, "icon": a.icon }))
        .collect();
    running.sort_by_key(|a| a["name"].as_str().unwrap_or_default().to_lowercase());
    json!({ "rules": rules, "running": running })
}

#[tauri::command]
pub fn get_diagnostics(app: AppHandle) -> Value {
    let plume = plume(&app);
    let since = Timestamp::now().adding(-7.0 * 86_400.0);
    let errors: Vec<Value> =
        plume.log.recent(&[Level::Warning, Level::Error, Level::Fault], Some(since), 200).iter().map(|e| e.to_json()).collect();
    let crashes = errors.iter().filter(|e| e["level"] == "fault").count();
    json!({ "errors": errors, "crashes": crashes, "timings": lock(&plume.timings).iter().cloned().collect::<Vec<_>>() })
}

/// The diagnostic report, to paste to whoever helps: versions, state, speed, recent errors. Never the text of
/// a dictation.
pub fn report(plume: &Plume) -> String {
    let lang = plume.lang();
    let status = plume.status_json();
    let system = plume.system_json();
    let settings = plume.settings();
    let mut lines = vec![
        format!("Plume {} · {}", env!("CARGO_PKG_VERSION"), system["osVersion"].as_str().unwrap_or_default()),
        format!("{}: {}", tr(lang, "Transcription", "Transcription"), lock(&plume.transcription).text(lang)),
        format!(
            "{}: {} ({}: {})",
            tr(lang, "Modèle", "Model"),
            lock(&plume.loaded_model).map(|m| m.key()).unwrap_or("—"),
            tr(lang, "réglage", "setting"),
            settings.transcription_model.raw()
        ),
    ];
    for (model, speed) in lock(&plume.speeds).iter() {
        lines.push(format!("  {model}: {:.1}× {}", speed, tr(lang, "le temps réel (test de 6 s)", "real time (6 s test)")));
    }
    if let Some(wait) = plume.transcriber.typical_wait() {
        lines.push(format!("{}: {wait:.2} s", tr(lang, "Transcription d'une tranche, médiane", "Transcription of a chunk, median")));
    }
    lines.push(format!("{}: {}", tr(lang, "Autorisations", "Permissions"), status["permissions"]));
    lines.push(format!("{}: {}", tr(lang, "Écoute de la touche", "Key listener"), status["hotkeyActive"]));
    lines.push(format!(
        "{}: {} · {}: {} / {} · Claude Code: {}",
        tr(lang, "Touche", "Key"),
        settings.hotkey.raw(),
        tr(lang, "IA", "AI"),
        settings.engine.raw(),
        settings.polish_engine.raw(),
        system["claudeCode"]
    ));
    lines.push(format!("{}: {}", tr(lang, "Langue dictée", "Spoken language"), settings.language));
    let history = lock(&plume.history);
    lines.push(format!(
        "{}: {} · {}: {:.2} s",
        tr(lang, "Dictées gardées", "Dictations kept"),
        history.items().len(),
        tr(lang, "attente moyenne récente", "recent average wait"),
        history.recent_latency()
    ));
    drop(history);
    lines.push(String::new());
    lines.push(tr(lang, "Temps par étape des dernières dictées (audio, transcription, IA, total) :", "Stage timings of the last dictations (audio, transcription, AI, total):").to_string());
    for t in lock(&plume.timings).iter().take(10) {
        let f = |key: &str| t[key].as_f64().unwrap_or(0.0);
        lines.push(format!("  {:.0} s · {:.2} s · {:.2} s · {:.2} s", f("audio"), f("transcription"), f("ai"), f("total")));
    }
    lines.push(String::new());
    lines.push(tr(lang, "Dernières transcriptions, étape par étape (journal) :", "Last transcriptions, step by step (log):").to_string());
    let since = Timestamp::now().adding(-7.0 * 86_400.0);
    for (ts, message) in transcription_steps(&plume.log.recent(&[Level::Debug, Level::Info], Some(since), 2_000), 14) {
        lines.push(format!("  {ts} {message}"));
    }
    lines.push(String::new());
    lines.push(tr(lang, "Dernières erreurs :", "Last errors:").to_string());
    for entry in plume.log.recent(&[Level::Warning, Level::Error, Level::Fault], Some(since), 20) {
        let entry = entry.to_json();
        lines.push(format!("  {} [{}] {} {}", entry["ts"].as_str().unwrap_or_default(), entry["cat"].as_str().unwrap_or_default(), entry["msg"].as_str().unwrap_or_default(), entry["ctx"]));
    }
    lines.join("\n")
}

/// The log lines that say where the time of a transcription went: each chunk with its steps, each wake-up of the
/// model. Durations only, never a text. `entries` and the result are most recent first.
fn transcription_steps(entries: &[plume_core::log::Entry], limit: usize) -> Vec<(String, String)> {
    entries
        .iter()
        .filter(|e| e.msg.contains(" transcribed in ") || e.msg.starts_with("whisper woken"))
        .take(limit)
        .map(|e| (e.ts.clone(), e.msg.clone()))
        .collect()
}

#[tauri::command]
pub fn copy_report(app: AppHandle) {
    plume_platform::copy_to_clipboard(&report(&plume(&app)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use plume_core::log::{Cat, Entry};

    #[test]
    fn the_report_keeps_the_lines_that_say_where_the_time_went() {
        let entry = |ts: &str, msg: &str| Entry { ts: ts.into(), level: Level::Debug, cat: Cat::App, msg: msg.into(), at: String::new(), ctx: None };
        let log = [
            entry("5", "dictation ab12cd: text inserted in com.apple.Notes (42 chars, waited 0.71s)"),
            entry("4", "dictation ab12cd transcribed: 10s of audio, 1 chunks, failed false, ai unused, 42 chars"),
            entry("3", "dictation ab12cd: chunk of 10s transcribed in 0.66s (detector 0.04s, queue 0.00s, whisper 0.61s)"),
            entry("2", "whisper woken in 5.20s after 1296s unused (whisper 5.10s, detector 0.10s)"),
            entry("1", "dictation 99aa00: chunk of 4s transcribed in 0.58s (detector 0.02s, queue 0.00s, whisper 0.55s)"),
        ];
        let steps = transcription_steps(&log, 14);
        assert_eq!(steps.iter().map(|(ts, _)| ts.as_str()).collect::<Vec<_>>(), ["3", "2", "1"]);
        assert!(steps[1].1.starts_with("whisper woken"));
        assert_eq!(transcription_steps(&log, 2).len(), 2);
    }
}

#[tauri::command]
pub fn open_folder(app: AppHandle, kind: String) -> Reply<()> {
    let plume = plume(&app);
    let folder = match kind.as_str() {
        "logs" => plume.paths.logs.clone(),
        "recordings" => plume.recordings.dir().to_path_buf(),
        other => return Err(format!("unknown folder {other}")),
    };
    let _ = std::fs::create_dir_all(&folder);
    let program = if cfg!(target_os = "macos") { "/usr/bin/open" } else { "explorer" };
    std::process::Command::new(program).arg(&folder).spawn().map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn download_model(app: AppHandle, id: String) -> Reply<()> {
    let model = Model::from_key(&id).ok_or_else(|| format!("unknown model {id}"))?;
    crate::setup::download(&plume(&app), model)
}

// -------------------------------------------------------------------------------------------------------------
// Pill
// -------------------------------------------------------------------------------------------------------------

fn pill_config(plume: &Plume) -> Value {
    let settings = plume.settings();
    let (keys, _) = Plume::hotkey_tokens(plume.hotkey());
    json!({
        "glass": plume.glass(),
        "hotkey": keys,
        "platform": if cfg!(target_os = "macos") { "macos" } else { "windows" },
        "locale": plume.locale,
        "interfaceLanguage": settings.interface_language.raw(),
    })
}

#[tauri::command]
pub fn get_pill_state(app: AppHandle) -> Value {
    let plume = plume(&app);
    let mut state = pill_config(&plume);
    state["phase"] = plume.pill.phase();
    state
}

#[tauri::command]
pub fn pill_set_zones(app: AppHandle, zones: Value) {
    plume(&app).pill.set_zones(&zones);
}

#[tauri::command]
pub fn pill_set_shape(app: AppHandle, shape: Value) {
    crate::glass::set_pill_shape(&app, &shape);
}
