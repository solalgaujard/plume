//! Plume: local voice dictation, everywhere you type. This is the app itself: the window, the pill, the menu
//! bar, and the wiring between the interface (`ui/`), the engine and the operating system.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod controller;
mod glass;
mod glyph;
mod learner;
mod paths;
mod pill;
mod reviewer;
mod setup;
mod state;
mod tray;

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU8};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use plume_core::history::HistoryStore;
use plume_core::hotkey::HotkeyMachine;
use plume_core::lang::Os;
use plume_core::log::{Cat, Log};
use plume_core::persistence::Persistence;
use plume_core::review;
use plume_core::settings::SettingsStore;
use plume_core::whisper_state::WhisperState;
use plume_engine::models::ModelStore;
use plume_engine::recordings::Recordings;
use plume_engine::transcriber::Transcriber;
use plume_platform::{InputListener, PlatformError};
use tauri::{AppHandle, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use state::{lock, Plume};

/// Bundle identifier of Plume 1, the Mac-only app Plume 2 replaces.
const PLUME_1: &str = "com.solalgaujard.dictee";

/// True from the second call on: the warning about Plume 1 is shown once.
fn warned_about_plume_1() -> bool {
    static WARNED: AtomicBool = AtomicBool::new(false);
    WARNED.swap(true, std::sync::atomic::Ordering::Relaxed)
}

/// True from the second call on: the Accessibility prompt is shown once per launch.
fn asked_for_accessibility() -> bool {
    static ASKED: AtomicBool = AtomicBool::new(false);
    ASKED.swap(true, std::sync::atomic::Ordering::Relaxed)
}

/// Started at login: the window stays closed, Plume waits in the menu bar.
const HIDDEN_FLAG: &str = "--hidden";

/// Sends what the engine and the platform layer log (`log` crate) to Plume's own log file.
struct LogBridge(Log);

impl log::Log for LogBridge {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.target().starts_with("plume") || metadata.target().starts_with("whisper_rs")
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let target = record.target();
        if target.starts_with("whisper_rs") {
            // whisper.cpp's own report is long. One thing in it is kept, because nothing else tells it: which
            // device computes (« using Metal backend », « using Vulkan0 backend », « no GPU found »).
            let message = record.args().to_string();
            if message.contains("whisper_backend_init_gpu") || message.contains("ggml_vulkan:") {
                self.0.info(Cat::Whisper, message.trim(), &[]);
            }
            return;
        }
        let cat = if target.contains("whisper") || target.contains("transcriber") || target.contains("models") {
            Cat::Whisper
        } else if target.contains("audio") || target.contains("recordings") || target.contains("sounds") {
            Cat::Audio
        } else if target.contains("llm") || target.contains("cleanup") {
            Cat::Ai
        } else if target.contains("learner") {
            Cat::Learn
        } else if target.contains("reviewer") {
            Cat::Review
        } else if target.contains("platform") {
            Cat::Hotkey
        } else {
            Cat::App
        };
        let message = record.args().to_string();
        match record.level() {
            log::Level::Error => self.0.error(cat, &message, &[]),
            log::Level::Warn => self.0.warning(cat, &message, &[]),
            log::Level::Info => self.0.info(cat, &message, &[]),
            _ => self.0.debug(cat, &message, &[]),
        }
    }

    fn flush(&self) {}
}

fn build_state(app: &AppHandle) -> Arc<Plume> {
    let paths = paths::resolve();
    let os = Os::current();
    let imported = setup::import_legacy(&paths.data, paths.legacy.as_deref());
    let _ = std::fs::create_dir_all(&paths.data);
    let log = Log::new(&paths.logs);
    let _ = log::set_boxed_logger(Box::new(LogBridge(log.clone())));
    log::set_max_level(log::LevelFilter::Debug);
    if imported {
        log.info(Cat::App, "Data of Plume 1 imported", &[]);
    }
    let calendar = state::local_calendar();
    let persistence = || Persistence::new(log.clone());
    let settings = SettingsStore::open(&paths.data, os, persistence());
    let log_for_history = log.clone();
    let history = HistoryStore::open(&paths.data, persistence(), calendar.clone(), move || log_for_history.recent_lines());
    let review = std::fs::read(paths.data.join("revue.json")).ok().and_then(|data| review::State::decode(&data)).unwrap_or_default();
    let recordings = Recordings::new(paths.data.join("enregistrements"), calendar.clone());
    if let Some(recovered) = recordings.recover_interrupted() {
        log.warning(Cat::Audio, "Interrupted dictation recovered", &[("file", recovered.display().to_string())]);
    }
    let plume = Arc::new(Plume {
        app: app.clone(),
        os,
        log,
        calendar,
        locale: plume_platform::system_locale(),
        settings: Mutex::new(settings),
        history: Mutex::new(history),
        review: Mutex::new(review),
        review_running: AtomicBool::new(false),
        transcriber: Arc::new(Transcriber::new()),
        transcription: Mutex::new(WhisperState::Loading),
        loaded_model: Mutex::new(None),
        auto_model: Mutex::new(setup::default_auto_model()),
        auto_settled: AtomicBool::new(false),
        prepare_run: std::sync::atomic::AtomicU64::new(0),
        speeds: Mutex::new(HashMap::new()),
        models: ModelStore::new(paths.data.join("models")),
        recordings,
        control: Mutex::new(None),
        activity: AtomicU8::new(0),
        listener: Mutex::new(None),
        timings: Mutex::new(VecDeque::new()),
        pill: pill::Pill::default(),
        prompt_vocabulary: Mutex::new((Vec::new(), Vec::new())),
        paths,
    });
    setup::read_machine(&plume);
    plume
}

fn create_main_window(app: &AppHandle, visible: bool) -> tauri::Result<()> {
    let plume = state::plume(app);
    // `PLUME_PAGE` opens the window on a given page (screenshots of the real app).
    let url = match std::env::var("PLUME_PAGE") {
        Ok(page) => format!("index.html?page={page}"),
        Err(_) => "index.html".to_string(),
    };
    let builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::App(url.into()))
        .title("Plume")
        .inner_size(940.0, 660.0)
        .min_inner_size(820.0, 560.0)
        // Started hidden (at login), the window must not take the keyboard from the app in front.
        .focused(visible)
        .visible(visible);
    // On macOS the title bar melts into the window; the page keeps the top 32 points for the window buttons.
    #[cfg(target_os = "macos")]
    let builder = builder
        .transparent(true)
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true)
        .traffic_light_position(tauri::LogicalPosition::new(18.0, 20.0));
    let window = builder.build()?;
    glass::prepare_main(&window);
    glass::apply_theme(&window, plume.settings().appearance.raw());
    Ok(())
}

/// Brings the window to the front, creating it again if it was closed.
pub fn show_main(app: &AppHandle) {
    match app.get_webview_window("main") {
        Some(window) => {
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
        }
        None => {
            let _ = create_main_window(app, true);
        }
    }
}

/// Starts listening to the dictation key. On macOS this needs the Accessibility permission: until it is
/// granted, the app keeps trying, so that dictation works the moment the user ticks the box.
fn start_listener(plume: Arc<Plume>, machine: Arc<Mutex<HotkeyMachine>>) {
    std::thread::spawn(move || loop {
        // Plume 1 (the Mac-only app) hears the same key: with both listening, every dictation would be written
        // twice. Plume 2 waits for it to quit, and says so.
        if cfg!(target_os = "macos") && std::env::var_os("PLUME_DATA_DIR").is_none() && plume_platform::is_app_running(PLUME_1) {
            if !warned_about_plume_1() {
                log::warn!("Plume 1 is running: not listening to the dictation key until it quits");
                let text = plume.lang().pick(
                    "Plume 1 tourne encore : quitte-la (menu de la plume > Quitter) pour dicter avec Plume 2",
                    "Plume 1 is still running: quit it (feather menu > Quit) to dictate with Plume 2",
                );
                plume.pill.flash(&plume, text, true, 8.0);
            }
            std::thread::sleep(Duration::from_secs(2));
            continue;
        }
        match InputListener::start(plume.hotkey(), controller::input_handler(plume.clone(), machine.clone())) {
            Ok(listener) => {
                *lock(&plume.listener) = Some(listener);
                log::info!("listening to the dictation key ({:?})", plume.hotkey());
                plume.emit_status();
                return;
            }
            Err(PlatformError::NotPermitted) => {
                // First refusal: show the system's own prompt, which leads to the right page of the settings,
                // and say on the pill what is missing. Then keep trying quietly.
                if !asked_for_accessibility() {
                    log::warn!("the system does not allow listening to the keyboard yet: asking");
                    plume_platform::request_permission(plume_platform::PermissionKind::Accessibility);
                    let text = plume.lang().pick(
                        "Autorise Plume dans Réglages Système > Confidentialité et sécurité > Accessibilité",
                        "Allow Plume in System Settings > Privacy & Security > Accessibility",
                    );
                    plume.pill.flash(&plume, text, true, 12.0);
                }
                std::thread::sleep(Duration::from_secs(2));
            }
            Err(error) => {
                log::error!("the dictation key cannot be listened to: {error}");
                return;
            }
        }
    });
}

fn setup(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let plume = build_state(app);
    app.manage(plume.clone());

    let hidden = std::env::args().any(|a| a == HIDDEN_FLAG);
    create_main_window(app, !hidden)?;
    pill::create(app)?;
    tray::create(app)?;
    plume.pill.rest(&plume);

    let machine = Arc::new(Mutex::new(HotkeyMachine::new()));
    let (control, messages) = mpsc::channel();
    *lock(&plume.control) = Some(control);
    {
        let (plume, machine) = (plume.clone(), machine.clone());
        std::thread::Builder::new().name("plume-controller".into()).spawn(move || controller::run(plume, machine, messages))?;
    }
    // The microphone prompt comes now rather than in the middle of the first dictation.
    if plume_platform::permission(plume_platform::PermissionKind::Microphone) == plume_platform::Permission::Undetermined {
        plume_platform::request_permission(plume_platform::PermissionKind::Microphone);
    }
    start_listener(plume.clone(), machine);
    setup::prepare(plume.clone());
    reviewer::schedule(plume.clone());
    plume.refresh_vocabulary_rank();

    // The pill follows the mouse from one screen to another while nothing is being dictated.
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(2));
        if !plume.pill.is_shown() {
            pill::place(&plume.app);
        }
    });
    Ok(())
}

fn main() {
    let mut builder = tauri::Builder::default();
    // One Plume per session: a second launch shows the window of the first. A copy started on a data folder of
    // its own (`PLUME_DATA_DIR`: tests, a second copy) is another Plume and runs beside it.
    if std::env::var_os("PLUME_DATA_DIR").is_none() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)));
    }
    let app = builder
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, Some(vec![HIDDEN_FLAG])))
        .invoke_handler(tauri::generate_handler![
            commands::get_state,
            commands::update_settings,
            commands::request_permission,
            commands::open_system_settings,
            commands::copy_text,
            commands::paste_text,
            commands::correct_dictation,
            commands::remove_dictation,
            commands::restore_dictation,
            commands::clear_history,
            commands::run_review,
            commands::review_action,
            commands::unlearn,
            commands::try_cleanup,
            commands::set_api_key,
            commands::set_launch_at_login,
            commands::list_apps,
            commands::get_diagnostics,
            commands::copy_report,
            commands::open_folder,
            commands::download_model,
            commands::get_pill_state,
            commands::pill_set_zones,
            commands::pill_set_shape,
        ])
        .setup(|app| setup(app.handle()))
        .on_window_event(|window, event| {
            // Closing the window does not quit Plume: it keeps listening from the menu bar.
            match (event, window.label()) {
                (WindowEvent::CloseRequested { api, .. }, "main") => {
                    api.prevent_close();
                    let _ = window.hide();
                }
                // The system switched between light and dark while Plume follows it: the paper behind the glass too.
                (WindowEvent::ThemeChanged(theme), "main") => {
                    let plume = state::plume(window.app_handle());
                    if plume.settings().appearance.raw() == "system" {
                        if let Some(main) = window.app_handle().get_webview_window("main") {
                            glass::set_backdrop(&main, *theme == tauri::Theme::Dark);
                        }
                    }
                }
                _ => {}
            }
        })
        .build(tauri::generate_context!())
        .expect("Plume could not start");

    app.run(|app, event| match event {
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => show_main(app),
        RunEvent::Exit => {
            // whisper.cpp must free its model before the process exits.
            let plume = state::plume(app);
            lock(&plume.listener).take();
            plume_platform::restore_volume();
            plume.transcriber.unload();
        }
        _ => {}
    });
}
