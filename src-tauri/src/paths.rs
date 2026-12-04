//! Where Plume keeps its files on each system.

use std::path::PathBuf;

pub struct Paths {
    /// Settings, history, models, recordings.
    pub data: PathBuf,
    pub logs: PathBuf,
    /// Data folder of the Mac-only Plume 1 (the Swift app), when there is one to import from.
    pub legacy: Option<PathBuf>,
}

fn home() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default()
}

/// `PLUME_DATA_DIR` moves everything into one folder: for tests and for running a second copy.
pub fn resolve() -> Paths {
    if let Some(dir) = std::env::var_os("PLUME_DATA_DIR").map(PathBuf::from) {
        return Paths { logs: dir.join("logs"), data: dir, legacy: None };
    }
    if cfg!(target_os = "macos") {
        let library = home().join("Library");
        let legacy = library.join("Application Support").join("Dictee");
        Paths {
            data: library.join("Application Support").join("Plume"),
            logs: library.join("Logs").join("Plume"),
            legacy: legacy.is_dir().then_some(legacy),
        }
    } else if cfg!(windows) {
        let roaming = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| home().join("AppData").join("Roaming"));
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| home().join("AppData").join("Local"));
        Paths { data: roaming.join("Plume"), logs: local.join("Plume").join("logs"), legacy: None }
    } else {
        let base = home().join(".local").join("share").join("plume");
        Paths { logs: base.join("logs"), data: base, legacy: None }
    }
}
