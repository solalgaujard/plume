//! Writing the user's files. A failure is logged and said, never swallowed.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;

/// Replaces a file in one go: a reader sees the old content or the new one, never half of it.
pub fn write(path: &Path, data: &[u8]) -> bool {
    said(path, write_atomic(path, data))
}

/// Adds to the end of a file, created if it does not exist.
pub fn append(path: &Path, data: &[u8]) -> bool {
    said(path, OpenOptions::new().create(true).append(true).open(path).and_then(|mut file| file.write_all(data)))
}

/// Keeps a copy of a file that cannot be read, before something else is written in its place.
pub fn set_aside(path: &Path) {
    let copy = path.with_extension(format!("unreadable-{}", chrono::Utc::now().timestamp()));
    log::error!("{} is damaged: a copy is kept as {}", path.display(), copy.display());
    said(&copy, fs::copy(path, &copy).map(|_| ()));
}

fn said(path: &Path, result: std::io::Result<()>) -> bool {
    if let Err(error) = &result {
        log::error!("{} could not be written: {error}", path.display());
    }
    result.is_ok()
}

fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let draft = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4().simple()));
    let result = File::create(&draft).and_then(|mut file| {
        file.write_all(data)?;
        file.sync_all()?;
        fs::rename(&draft, path)
    });
    if result.is_err() {
        let _ = fs::remove_file(&draft);
    }
    result
}
