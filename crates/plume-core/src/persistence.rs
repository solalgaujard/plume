//! Writing the user's files (Swift `Persistence` and `DataFolder`). No global state: the read-only guard is a
//! construction parameter, and the data folder is chosen by the app.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::log::{Cat, Log};

/// Where the user's data lives. The app chooses the folder; the file names are the Swift app's, so that a folder
/// copied from the Mac app is read as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataFolder {
    root: PathBuf,
}

impl DataFolder {
    pub const SETTINGS: &'static str = "settings.json";
    pub const STATS: &'static str = "stats.json";
    pub const REVIEW: &'static str = "revue.json";
    pub const RECORDINGS: &'static str = "enregistrements";
    pub const ARCHIVES: &'static str = "archives";

    pub fn new(root: impl Into<PathBuf>) -> DataFolder {
        DataFolder { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Creates the folder if needed.
    pub fn ensure(&self) -> std::io::Result<()> {
        fs::create_dir_all(&self.root)
    }

    pub fn settings(&self) -> PathBuf {
        self.root.join(Self::SETTINGS)
    }

    pub fn history(&self) -> PathBuf {
        self.root.join(crate::history::HistoryJournal::FILE_NAME)
    }

    pub fn stats(&self) -> PathBuf {
        self.root.join(Self::STATS)
    }

    pub fn review(&self) -> PathBuf {
        self.root.join(Self::REVIEW)
    }

    pub fn recordings(&self) -> PathBuf {
        self.root.join(Self::RECORDINGS)
    }

    pub fn archives(&self) -> PathBuf {
        self.root.join(Self::ARCHIVES)
    }
}

/// Every write of the user's data goes through here. Read-only (`Persistence::read_only()`): nothing is written,
/// for tests and previews. A failure is logged instead of being swallowed.
#[derive(Debug, Clone)]
pub struct Persistence {
    read_only: bool,
    log: Log,
}

impl Persistence {
    /// Writes, and logs failures in `log`.
    pub fn new(log: Log) -> Persistence {
        Persistence { read_only: false, log }
    }

    /// Writes nothing, logs nothing.
    pub fn read_only() -> Persistence {
        Persistence { read_only: true, log: Log::disabled() }
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    pub fn log(&self) -> &Log {
        &self.log
    }

    /// Writes a file in one go (never half written): a temporary file next to it, then a rename.
    pub fn write(&self, data: &[u8], path: &Path) -> bool {
        if self.read_only {
            return false;
        }
        match write_atomic(data, path) {
            Ok(()) => true,
            Err(e) => {
                self.log.error_with(Cat::App, "Write failed", &e, &[("file", file_name(path)), ("bytes", data.len().to_string())]);
                false
            }
        }
    }

    /// Appends to the end of a file (history journal, archives); creates it if it does not exist.
    pub fn append(&self, data: &[u8], path: &Path) -> bool {
        if self.read_only {
            return false;
        }
        let result = if path.exists() {
            OpenOptions::new().append(true).open(path).and_then(|mut f| f.write_all(data))
        } else {
            write_atomic(data, path)
        };
        match result {
            Ok(()) => true,
            Err(e) => {
                self.log.error_with(Cat::App, "Append failed", &e, &[("file", file_name(path)), ("bytes", data.len().to_string())]);
                false
            }
        }
    }
}

pub(crate) fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn write_atomic(data: &[u8], path: &Path) -> std::io::Result<()> {
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let tmp = dir.join(format!(".{}.{}.tmp", file_name(path), uuid::Uuid::new_v4().simple()));
    let result = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}
