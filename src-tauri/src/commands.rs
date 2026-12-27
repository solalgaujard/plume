//! What the interface can ask. Names, arguments and results are those of `ui/src/backend/contract.ts`; an error is a
//! sentence shown as it is.

use std::process::Command;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use plume_core::history::HistoryEntry;
use plume_core::log::{clock, recent, Entry};
use plume_core::settings::{Settings, Style};
use plume_core::learner;
use plume_core::lock;
use plume_engine::cleanup::CleanOutcome;
use plume_engine::models::Model;
use plume_engine::session::{self, DictationContext};
use plume_platform::PermissionKind;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_dialog::DialogExt;
use uuid::Uuid;

use crate::controller::{self, Msg, Source};
use crate::glass::{self, PillShape};
use crate::pill::Zone;
use crate::state::{keycaps, plume, Plume};

type Reply<T = ()> = Result<T, String>;

const GONE: &str = "this dictation is no longer in the history";

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Pane {
    Microphone,
    Accessibility,
    Keyboard,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Folder {
    Logs,
    Recordings,
}

#[tauri::command]
pub fn get_state(app: AppHandle) -> Value {
    let plume = plume(&app);
    json!({
        "system": plume.system(),
        "status": plume.status(),
        "settings": *plume.settings(),
        "history": lock(&plume.history).entries(),
        "stats": plume.stats(),
        "review": plume.review(),
    })
}

#[tauri::command]
pub fn update_settings(app: AppHandle, patch: Map<String, Value>) -> Reply<Settings> {
    let plume = plume(&app);
    let before = plume.settings();
    plume.change_settings(|settings| settings.patched(patch).map(|patched| *settings = patched)).map_err(|error| error.to_string())?;
    let after = plume.settings();
    if before.hotkey != after.hotkey {
        if let Some(listener) = lock(&plume.listener).as_ref() {
            listener.set_hotkey(plume.hotkey());
        }
        lock(&plume.keys).reset();
    }
    if before.appearance != after.appearance {
        if let Some(window) = app.get_webview_window("main") {
            glass::apply_theme(&window, after.appearance);
        }
    }
    if before.language != after.language {
        crate::setup::prepare(&plume);
    }
    if before.interface_language != after.interface_language {
        crate::tray::refresh(&app);
    }
    if before.idle_pill != after.idle_pill {
        plume.send(Msg::Refresh);
    }
    let _ = app.emit_to(crate::pill::LABEL, "pill_config", pill_config(&plume));
    Ok((*after).clone())
}

fn permission_of(pane: Pane) -> Option<PermissionKind> {
    match pane {
        Pane::Microphone => Some(PermissionKind::Microphone),
        Pane::Accessibility => Some(PermissionKind::Accessibility),
        Pane::Keyboard => None,
    }
}

#[tauri::command]
pub fn request_permission(app: AppHandle, kind: Pane) {
    if let Some(kind) = permission_of(kind) {
        plume_platform::request_permission(kind);
    }
    // The person answers the system in their own time.
    let plume = plume(&app);
    std::thread::spawn(move || {
        for _ in 0..30 {
            std::thread::sleep(Duration::from_secs(1));
            plume.emit_status();
        }
    });
}

#[tauri::command]
pub fn open_system_settings(pane: Pane) {
    match permission_of(pane) {
        Some(kind) => plume_platform::open_permission_settings(kind),
        None => drop(Command::new("/usr/bin/open").arg("x-apple.systempreferences:com.apple.Keyboard-Settings.extension").spawn()),
    }
}

#[tauri::command]
pub fn copy_text(text: String) {
    plume_platform::copy_to_clipboard(&text);
}

/// Plume steps aside, the app that was in front takes the keyboard back, and the text goes there.
#[tauri::command]
pub fn paste_text(app: AppHandle, text: String) {
    #[cfg(target_os = "macos")]
    let _ = app.hide();
    #[cfg(not(target_os = "macos"))]
    let _ = app.get_webview_window("main").map(|window| window.minimize());
    controller::insert_after(&plume(&app), text, Duration::from_millis(350));
}

/// Asks for an audio or video file, and writes what is said in it.
#[tauri::command]
pub fn transcribe_file(app: AppHandle) {
    let handle = app.clone();
    app.dialog().file().pick_file(move |file| {
        if let Some(path) = file.and_then(|file| file.into_path().ok()) {
            plume(&handle).send(Msg::Transcribe(path, Source::File));
        }
    });
}

#[tauri::command]
pub fn correct_dictation(app: AppHandle, id: Uuid, text: String) -> Reply<Value> {
    let plume = plume(&app);
    let before = lock(&plume.history).correct(id, &text).ok_or(GONE)?;
    let corrections = learner::corrections(&before.text, &text, &plume_platform::is_ordinary_word);
    let learned = plume.change_settings(|settings| settings.learn(&corrections, "historique", &plume_platform::is_ordinary_word));
    let entry = HistoryEntry { text, ..before };
    plume.emit("history_updated", &entry);
    crate::tray::refresh(&app);
    Ok(json!({ "entry": entry, "learned": learned, "corrections": corrections.len() }))
}

#[tauri::command]
pub fn remove_dictation(app: AppHandle, id: Uuid) -> Reply<Value> {
    let plume = plume(&app);
    let (_, index) = lock(&plume.history).remove(id).ok_or(GONE)?;
    plume.emit("history_removed", json!({ "id": id }));
    crate::tray::refresh(&app);
    Ok(json!({ "index": index }))
}

#[tauri::command]
pub fn restore_dictation(app: AppHandle, entry: HistoryEntry, index: usize) {
    let plume = plume(&app);
    let mut history = lock(&plume.history);
    history.put_back(entry, index);
    plume.emit("history_reset", history.entries());
    drop(history);
    crate::tray::refresh(&app);
}

#[tauri::command]
pub fn clear_history(app: AppHandle) {
    let plume = plume(&app);
    lock(&plume.history).clear();
    plume.emit("history_reset", json!([]));
    plume.emit("stats_changed", plume.stats());
    crate::tray::refresh(&app);
}

#[tauri::command(async)]
pub fn run_review(app: AppHandle) -> String {
    crate::reviewer::run(&plume(&app))
}

#[tauri::command]
pub fn review_action(app: AppHandle, id: Uuid, action: crate::reviewer::Answer) -> Reply {
    crate::reviewer::answer(&plume(&app), id, action)
}

#[tauri::command]
pub fn unlearn(app: AppHandle, from: Option<String>, to: String) {
    plume(&app).change_settings(|settings| settings.unlearn(from.as_deref(), &to));
}

/// Cleans up a typed sentence as if it had been dictated in an app of this style.
#[tauri::command(async)]
pub fn try_cleanup(app: AppHandle, text: String, style: Style) -> Value {
    let plume = plume(&app);
    let settings = plume.settings();
    let engine = settings.engine_for(style);
    let interface = plume.lang();
    let (app_name, sid) = ("Plume".into(), "essai".into());
    let ctx = DictationContext { settings, style, app_name, app_id: String::new(), window_title: String::new(), sid, interface, is_talk: false };
    let started = Instant::now();
    let (text, outcome) = session::process(&text, &ctx, "", Some(&*plume));
    let (outcome, detail) = match outcome {
        None => ("unused", None),
        Some(CleanOutcome::Applied(_)) => ("applied", None),
        Some(CleanOutcome::Rejected(why)) => ("discarded", Some(why)),
        Some(CleanOutcome::Failed(why)) => ("failed", Some(why)),
    };
    json!({ "text": text, "seconds": started.elapsed().as_secs_f64(), "engine": engine, "outcome": outcome, "detail": detail })
}

#[tauri::command]
pub fn set_api_key(app: AppHandle, key: String) -> Reply {
    let plume = plume(&app);
    plume.set_api_key(key.trim()).map_err(|error| error.to_string())?;
    plume.emit_system();
    Ok(())
}

pub fn launch_at_login(app: &AppHandle) -> bool {
    app.autolaunch().is_enabled().unwrap_or(false)
}

#[tauri::command]
pub fn set_launch_at_login(app: AppHandle, on: bool) -> Reply {
    let login = app.autolaunch();
    if on { login.enable() } else { login.disable() }.map_err(|error| error.to_string())?;
    plume(&app).emit_system();
    Ok(())
}

/// Plume starts again by itself.
#[tauri::command(async)]
pub fn install_update(app: AppHandle) {
    crate::updater::install(&plume(&app));
}

#[tauri::command(async)]
pub fn list_apps(app: AppHandle) -> Value {
    let settings = plume(&app).settings();
    let rules: Map<String, Value> = settings
        .app_rules
        .iter()
        .map(|rule| {
            let info = plume_platform::app_info(&rule.bundle_id);
            (rule.bundle_id.clone(), json!({ "installed": info.is_some(), "icon": info.and_then(|info| info.icon) }))
        })
        .collect();
    let mut running = plume_platform::running_apps();
    running.retain(|app| !settings.app_rules.iter().any(|rule| rule.bundle_id.eq_ignore_ascii_case(&app.id)));
    running.sort_by_key(|app| app.name.to_lowercase());
    let running: Vec<Value> = running.into_iter().map(|app| json!({ "bundleID": app.id, "name": app.name, "icon": app.icon })).collect();
    json!({ "rules": rules, "running": running })
}

fn a_week_ago() -> DateTime<Utc> {
    Utc::now() - chrono::Duration::days(7)
}

#[tauri::command]
pub fn get_diagnostics(app: AppHandle) -> Value {
    let plume = plume(&app);
    let problems = recent(&plume.paths.logs, log::Level::Warn, a_week_ago(), 200);
    json!({
        "problems": problems,
        "crashes": problems.iter().filter(|entry| entry.msg == crate::CRASHED).count(),
        "timings": *lock(&plume.timings),
    })
}

/// Everything that helps to find a problem, and never the text of a dictation.
fn report(plume: &Plume) -> String {
    let (lang, settings, status, system) = (plume.lang(), plume.settings(), plume.status(), plume.system());
    let logs = &plume.paths.logs;
    let model = Model::for_language(&settings.language).name();
    let mut lines = vec![
        format!("Plume {} · {}", env!("CARGO_PKG_VERSION"), plume_platform::os_version()),
        format!("{}: {model} · {}", lang.pick("Transcription", "Transcription"), lock(&plume.readiness).text(lang)),
        format!("{}: {} · {}: {}", lang.pick("Autorisations", "Permissions"), status["permissions"], lang.pick("écoute de la touche", "key listener"), status["hotkeyActive"]),
        format!(
            "{}: {:?} · {}: {} · {}: {:?} / {:?} · Claude Code: {}",
            lang.pick("Touche", "Key"),
            settings.hotkey,
            lang.pick("langue", "language"),
            settings.language,
            lang.pick("IA", "AI"),
            settings.engine,
            settings.polish_engine,
            system["claudeCode"]
        ),
        String::new(),
        lang.pick("Dernières dictées (audio, transcription, IA, attente) :", "Last dictations (audio, transcription, AI, wait):").into(),
    ];
    lines.extend(lock(&plume.timings).iter().take(10).map(|t| format!("  {:.0} s · {:.2} s · {:.2} s · {:.2} s", t.audio, t.transcription, t.ai, t.total)));
    let written = |entry: &Entry| format!("  {} [{}] {}", clock(entry.ts), entry.cat, entry.msg);
    lines.extend([String::new(), lang.pick("Vitesse :", "Speed:").into()]);
    let speed = recent(logs, log::Level::Debug, a_week_ago(), 2_000);
    let about_speed = |entry: &&Entry| [" transcribed in ", " microphone open ", "speech model"].iter().any(|words| entry.msg.contains(words));
    lines.extend(speed.iter().filter(about_speed).take(14).map(written));
    lines.extend([String::new(), lang.pick("Derniers problèmes :", "Last problems:").into()]);
    lines.extend(recent(logs, log::Level::Warn, a_week_ago(), 20).iter().map(written));
    lines.join("\n")
}

#[tauri::command]
pub fn copy_report(app: AppHandle) {
    plume_platform::copy_to_clipboard(&report(&plume(&app)));
}

#[tauri::command]
pub fn open_folder(app: AppHandle, kind: Folder) -> Reply {
    let plume = plume(&app);
    let folder = match kind {
        Folder::Logs => plume.paths.logs.as_path(),
        Folder::Recordings => plume.recordings.dir(),
    };
    let _ = std::fs::create_dir_all(folder);
    let program = if cfg!(target_os = "macos") { "/usr/bin/open" } else { "explorer" };
    Command::new(program).arg(folder).spawn().map(drop).map_err(|error| error.to_string())
}

// The pill

fn pill_config(plume: &Plume) -> Value {
    json!({
        "glass": cfg!(target_os = "macos"),
        "hotkey": keycaps(plume.hotkey()).0,
        "platform": if cfg!(target_os = "macos") { "macos" } else { "windows" },
        "locale": plume.locale,
        "interfaceLanguage": plume.settings().interface_language,
    })
}

#[tauri::command]
pub fn get_pill_state(app: AppHandle) -> Value {
    let plume = plume(&app);
    let mut state = pill_config(&plume);
    state["phase"] = json!(plume.pill.phase());
    state
}

#[tauri::command]
pub fn pill_set_zones(app: AppHandle, zones: Vec<Zone>) {
    plume(&app).pill.set_zones(zones);
}

#[tauri::command]
pub fn pill_set_shape(app: AppHandle, shape: PillShape) {
    glass::set_pill_shape(&app, shape);
}
