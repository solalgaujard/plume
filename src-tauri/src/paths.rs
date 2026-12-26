//! Where Plume keeps its files.

use std::path::PathBuf;

pub struct Paths {
    /// Settings, history, models, recordings.
    pub data: PathBuf,
    pub logs: PathBuf,
}

impl Paths {
    /// The folder of the system for each. `PLUME_DATA_DIR` puts everything in one folder: tests, a second Plume.
    pub fn of_this_system() -> Paths {
        let var = |name| std::env::var_os(name).map(PathBuf::from).unwrap_or_default();
        if let Some(dir) = std::env::var_os("PLUME_DATA_DIR").map(PathBuf::from) {
            Paths { logs: dir.join("logs"), data: dir }
        } else if cfg!(windows) {
            Paths { data: var("APPDATA").join("Plume"), logs: var("LOCALAPPDATA").join("Plume").join("logs") }
        } else {
            let library = var("HOME").join("Library");
            Paths { data: library.join("Application Support/Plume"), logs: library.join("Logs/Plume") }
        }
    }

    /// An empty folder to run Claude Code from, so that it loads no project.
    pub fn neutral(&self) -> PathBuf {
        self.data.join("claude-neutre")
    }
}
