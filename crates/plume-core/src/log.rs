//! Plume's log: one JSON object per line, for a person or an assistant to read. It says when, what, where in the code,
//! and never the text of a dictation.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::{DateTime, SecondsFormat, Utc};
use log::{Level, Log, Metadata, Record};
use serde::{Deserialize, Serialize};

const FILE: &str = "plume.log";
const OLDER: &str = "plume.1.log";
const MAX_SIZE: u64 = 5_000_000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub ts: DateTime<Utc>,
    /// "error", "warn", "info", "debug".
    pub level: String,
    /// The part of the code that speaks: "controller", "transcriber"…
    pub cat: String,
    pub msg: String,
    /// "controller.rs:120".
    pub at: String,
}

/// The logger of the app, once given to `log::set_boxed_logger`.
pub struct FileLog {
    dir: PathBuf,
    /// Held while a line is written.
    writing: Mutex<()>,
}

impl FileLog {
    pub fn new(dir: impl Into<PathBuf>) -> FileLog {
        let dir = dir.into();
        let _ = fs::create_dir_all(&dir);
        FileLog { dir, writing: Mutex::default() }
    }
}

impl Log for FileLog {
    /// What Plume says, not its libraries.
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.target().starts_with("plume")
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let file = record.file().and_then(|f| Path::new(f).file_name()).unwrap_or_default().to_string_lossy();
        let entry = Entry {
            ts: Utc::now(),
            level: record.level().as_str().to_lowercase(),
            cat: record.target().rsplit("::").next().unwrap_or_default().into(),
            msg: record.args().to_string(),
            at: format!("{file}:{}", record.line().unwrap_or_default()),
        };
        let line = serde_json::to_string(&entry).unwrap_or_default() + "\n";
        let _writing = self.writing.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let path = self.dir.join(FILE);
        if fs::metadata(&path).is_ok_and(|m| m.len() > MAX_SIZE) {
            let _ = fs::rename(&path, self.dir.join(OLDER));
        }
        let _ = OpenOptions::new().create(true).append(true).open(&path).and_then(|mut f| f.write_all(line.as_bytes()));
    }

    fn flush(&self) {}
}

/// The last entries of the log since a moment, most recent first, no more serious than `most` allows.
pub fn recent(dir: &Path, most: Level, since: DateTime<Utc>, limit: usize) -> Vec<Entry> {
    let read = |name| fs::read_to_string(dir.join(name)).unwrap_or_default();
    let text = read(OLDER) + &read(FILE);
    text.lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Entry>(line).ok())
        .take_while(|entry| entry.ts >= since)
        .filter(|entry| entry.level.parse::<Level>().is_ok_and(|level| level <= most))
        .take(limit)
        .collect()
}

/// "14:02:33.120", in the time of the user.
pub fn clock(ts: DateTime<Utc>) -> String {
    ts.with_timezone(&chrono::Local).to_rfc3339_opts(SecondsFormat::Millis, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read_back_most_recent_first() {
        let dir = std::env::temp_dir().join(format!("plume-log-{}", uuid::Uuid::new_v4()));
        let log = FileLog::new(&dir);
        let say = |target: &str, level: Level, message: &str| {
            log.log(&Record::builder().target(target).level(level).args(format_args!("{message}")).file(Some("src/a/history.rs")).line(Some(7)).build());
        };
        say("plume_core::history", Level::Warn, "damaged");
        say("plume::controller", Level::Info, "dictation started");
        say("some_library", Level::Error, "not ours");
        say("plume::controller", Level::Error, "lost");
        let since = Utc::now() - chrono::Duration::minutes(1);
        let read = |most, limit| recent(&dir, most, since, limit).into_iter().map(|e| e.msg).collect::<Vec<_>>();
        assert_eq!(read(Level::Debug, 9), ["lost", "dictation started", "damaged"]);
        assert_eq!(read(Level::Warn, 9), ["lost", "damaged"]);
        assert_eq!(read(Level::Debug, 1), ["lost"]);
        let first = recent(&dir, Level::Debug, since, 9).pop().unwrap();
        assert_eq!((first.level.as_str(), first.cat.as_str(), first.at.as_str()), ("warn", "history", "history.rs:7"));
        assert!(recent(&dir, Level::Debug, Utc::now(), 9).is_empty());
    }
}
