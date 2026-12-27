//! Plume: local voice dictation, everywhere you type. This is the app: the window, the pill, the menu bar, and what
//! connects the interface (`ui/`), the engine and the system.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod controller;
mod glass;
mod learner;
mod paths;
mod pill;
mod reviewer;
mod setup;
mod state;
mod tray;
mod updater;

use std::sync::{mpsc, Arc};
use std::time::Duration;

use chrono::{DateTime, Utc};
use plume_core::log::{recent, FileLog};
use plume_core::settings::Appearance;
use plume_core::lock;
use plume_platform::{InputListener, Permission, PermissionKind, PlatformError};
use tauri::{AppHandle, DragDropEvent, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use controller::{Msg, Source};
use paths::Paths;
use state::{plume, Plume};

/// Plume starts with the session: the window stays closed.
const HIDDEN_FLAG: &str = "--hidden";
/// Written in the log when Plume starts and when it quits; and at the next start, when it did not quit.
const STARTED: &str = "Plume started";
const CLOSED: &str = "Plume closed";
pub const CRASHED: &str = "Plume had stopped without closing";

fn is_hidden() -> bool {
    std::env::args().any(|arg| arg == HIDDEN_FLAG)
}

/// Opens the log, and notes there what no other part of Plume can say: the crash of the last run, a thread that panics.
fn open_log(paths: &Paths) {
    let last = recent(&paths.logs, log::Level::Trace, DateTime::<Utc>::MIN_UTC, 50);
    let mut last_run = last.iter().take_while(|entry| !entry.msg.starts_with(STARTED));
    let crashed = !last.is_empty() && !last_run.any(|entry| entry.msg == CLOSED);
    let _ = log::set_boxed_logger(Box::new(FileLog::new(&paths.logs)));
    log::set_max_level(log::LevelFilter::Debug);
    if crashed {
        log::error!("{CRASHED}");
    }
    log::info!("{STARTED}: {} on {}", env!("CARGO_PKG_VERSION"), plume_platform::os_version());
    std::panic::set_hook(Box::new(|panic| log::error!("{panic}")));
}

fn create_main_window(app: &AppHandle, visible: bool) -> tauri::Result<()> {
    // `PLUME_PAGE`: opens on this page, for screenshots of the real app.
    let page = std::env::var("PLUME_PAGE").map(|page| format!("?page={page}")).unwrap_or_default();
    let builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::App(format!("index.html{page}").into()))
        .title("Plume")
        .inner_size(940.0, 660.0)
        .min_inner_size(820.0, 560.0)
        // Created hidden, a window must not take the keyboard from the app in front.
        .focused(visible)
        .visible(visible);
    // The title bar melts into the page, which leaves its first 32 points to the window buttons.
    #[cfg(target_os = "macos")]
    let builder = builder
        .transparent(true)
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true)
        .traffic_light_position(tauri::LogicalPosition::new(18.0, 20.0));
    let window = builder.build()?;
    glass::prepare_main(&window);
    glass::apply_theme(&window, plume(app).settings().appearance);
    Ok(())
}

/// Brings the window to the front.
pub fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// Listens to the dictation key, as soon as the system allows it: a Mac asks the person for the Accessibility
/// permission, and dictation works the moment they give it.
fn listen(plume: Arc<Plume>) {
    std::thread::spawn(move || {
        let mut asked = false;
        loop {
            match InputListener::start(plume.hotkey(), controller::input_handler(plume.clone())) {
                Ok(listener) => {
                    *lock(&plume.listener) = Some(listener);
                    log::info!("listening to the dictation key ({:?})", plume.hotkey());
                    return plume.emit_status();
                }
                Err(PlatformError::NotPermitted) => {
                    if !std::mem::replace(&mut asked, true) {
                        log::warn!("the system does not allow listening to the keyboard yet");
                        plume_platform::request_permission(PermissionKind::Accessibility);
                        plume.alert(
                            "Autorise Plume dans Réglages Système > Confidentialité et sécurité > Accessibilité",
                            "Allow Plume in System Settings > Privacy & Security > Accessibility",
                        );
                    }
                    std::thread::sleep(Duration::from_secs(2));
                }
                Err(error) => return log::error!("the dictation key cannot be listened to: {error}"),
            }
        }
    });
}

fn start(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let paths = Paths::of_this_system();
    std::fs::create_dir_all(&paths.data)?;
    open_log(&paths);
    let (control, messages) = mpsc::channel();
    let plume = Arc::new(Plume::new(app, paths, control));
    app.manage(plume.clone());

    #[cfg(unix)]
    close_when_asked(app)?;
    create_main_window(app, !is_hidden())?;
    pill::create(app)?;
    tray::create(app)?;
    {
        let plume = plume.clone();
        std::thread::spawn(move || controller::run(plume, messages));
    }
    // The question of the system comes now rather than in the middle of the first dictation.
    if plume_platform::permission(PermissionKind::Microphone) == Permission::Undetermined {
        plume_platform::request_permission(PermissionKind::Microphone);
    }
    listen(plume.clone());
    setup::prepare(&plume);
    for path in plume.recordings.recover_interrupted() {
        log::warn!("a dictation was interrupted: its audio is transcribed now");
        plume.send(Msg::Transcribe(path, Source::Interrupted));
    }
    std::thread::spawn(move || loop {
        updater::tick(&plume);
        reviewer::tick(&plume);
        std::thread::sleep(Duration::from_secs(10 * 60));
    });
    Ok(())
}

/// Asked to end from outside (`pkill`, in the install line), Plume closes as from its menu.
#[cfg(unix)]
fn close_when_asked(app: &AppHandle) -> std::io::Result<()> {
    let app = app.clone();
    let mut signals = signal_hook::iterator::Signals::new([signal_hook::consts::SIGTERM])?;
    std::thread::spawn(move || signals.forever().for_each(|_| app.exit(0)));
    Ok(())
}

/// Leaves the machine as it was.
fn close(plume: &Plume) {
    lock(&plume.listener).take();
    plume_platform::restore_volume();
    plume.transcriber.close();
    log::info!("{CLOSED}");
}

fn main() {
    let mut builder = tauri::Builder::default();
    // Started in the background, Plume leaves the keyboard to the app in front.
    #[cfg(target_os = "macos")]
    if is_hidden() {
        builder = builder.activate_ignoring_other_apps(false);
    }
    // A second launch shows the window of the first. One with a data folder of its own is another Plume.
    if std::env::var_os("PLUME_DATA_DIR").is_none() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| show_main(app)));
    }
    builder
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, Some(vec![HIDDEN_FLAG])))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            commands::get_state,
            commands::update_settings,
            commands::request_permission,
            commands::open_system_settings,
            commands::copy_text,
            commands::transcribe_file,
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
            commands::install_update,
            commands::list_apps,
            commands::get_diagnostics,
            commands::copy_report,
            commands::open_folder,
            commands::get_pill_state,
            commands::pill_set_zones,
            commands::pill_set_shape,
        ])
        .setup(|app| start(app.handle()))
        .on_window_event(|window, event| match (event, window.label()) {
            // Plume goes on in the menu bar.
            (WindowEvent::CloseRequested { api, .. }, "main") => {
                api.prevent_close();
                let _ = window.hide();
            }
            (WindowEvent::DragDrop(drag), "main") => {
                let plume = plume(window.app_handle());
                plume.emit("file_over", matches!(drag, DragDropEvent::Enter { .. } | DragDropEvent::Over { .. }));
                if let DragDropEvent::Drop { paths, .. } = drag {
                    paths.iter().for_each(|path| plume.send(Msg::Transcribe(path.clone(), Source::File)));
                }
            }
            // The system went from light to dark: the paper behind the glass follows.
            (WindowEvent::ThemeChanged(theme), "main") => {
                let app = window.app_handle();
                if let (Appearance::System, Some(main)) = (plume(app).settings().appearance, app.get_webview_window("main")) {
                    glass::set_backdrop(&main, *theme == tauri::Theme::Dark);
                }
            }
            _ => {}
        })
        .build(tauri::generate_context!())
        .expect("Plume could not start")
        .run(|app, event| match event {
            #[cfg(target_os = "macos")]
            RunEvent::Reopen { .. } => show_main(app),
            RunEvent::Exit => close(&plume(app)),
            _ => {}
        });
}
