//! New versions of Plume, looked for every day where they are published. They install themselves when nobody dictates,
//! unless the person prefers to say when. Each is signed: Plume refuses one that does not come from its authors.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::async_runtime::block_on;
use tauri::Manager;
use tauri_plugin_updater::{Result, Update, UpdaterExt};

use crate::state::{lock, Plume};

/// Looks for a new version when a day has passed, and installs it when the moment is right.
pub fn tick(plume: &Arc<Plume>) {
    static LOOKED: Mutex<Option<Instant>> = Mutex::new(None);
    let mut looked = lock(&LOOKED);
    if looked.is_none_or(|looked| looked.elapsed() > Duration::from_secs(24 * 3600)) {
        match look(plume) {
            Ok(()) => *looked = Some(Instant::now()),
            Err(error) => log::debug!("no news of the versions of Plume: {error}"),
        }
    }
    if lock(&plume.update).is_some() && plume.settings().auto_update && plume.is_quiet(10) && !window_is_open(plume) {
        install(plume);
    }
}

fn look(plume: &Arc<Plume>) -> Result<()> {
    // On Windows, the installer ends Plume itself.
    let closing = plume.clone();
    let builder = plume.app.updater_builder().on_before_exit(move || crate::close(&closing));
    // They go to Plume, which it starts again: its window must not take the keyboard.
    let updater = builder.installer_args([crate::HIDDEN_FLAG]).build()?;
    let found = block_on(updater.check())?;
    let version = |update: &Option<Update>| update.as_ref().map(|update| update.version.clone());
    let mut update = lock(&plume.update);
    let is_new = version(&found) != version(&update);
    *update = found;
    drop(update);
    if is_new {
        log::info!("a new version of Plume is available");
        plume.emit_system();
        crate::tray::refresh(&plume.app);
    }
    Ok(())
}

fn window_is_open(plume: &Plume) -> bool {
    plume.app.get_webview_window("main").is_some_and(|window| window.is_visible().unwrap_or(false))
}

/// Installs the new version and starts it, or says that it could not.
pub fn install(plume: &Arc<Plume>) {
    let Some(update) = lock(&plume.update).clone() else { return };
    log::info!("installing Plume {}", update.version);
    let window_is_open = window_is_open(plume);
    let installed = block_on(update.download(|_, _| {}, || {})).and_then(|package| {
        // A dictation may have started during the download.
        while !plume.is_quiet(0) {
            std::thread::sleep(Duration::from_secs(5));
        }
        update.install(package)
    });
    if let Err(error) = installed {
        *lock(&plume.update) = None; // tried again tomorrow
        plume.emit_system();
        crate::tray::refresh(&plume.app);
        log::error!("the new version was not installed: {error}");
        let text = plume.lang().pick("La nouvelle version n'a pas pu s'installer", "The new version could not be installed");
        return plume.pill.flash(plume, text, true, 4.0);
    }
    crate::close(plume);
    let mut env = plume.app.env();
    env.args_os.retain(|arg| arg != crate::HIDDEN_FLAG);
    if !window_is_open {
        env.args_os.push(crate::HIDDEN_FLAG.into());
    }
    tauri::process::restart(&env)
}
