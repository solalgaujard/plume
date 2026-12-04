//! The app's log: a JSONL file readable by a person or by Claude Code, rotated at 5 MB, three files kept
//! (Swift `Log`). Each line says when, what, where in the code and with what context; never the text of a dictation,
//! only lengths, durations and identifiers. The folder is chosen by the app.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value};

use crate::date::Timestamp;
use crate::json::{self, JsonStyle};
use crate::settings::string_enum;

string_enum! {
    Level { Debug = "debug", Info = "info", Warning = "warning", Error = "error", Fault = "fault" }
}

string_enum! {
    Cat { App = "app", Audio = "audio", Hotkey = "hotkey", Whisper = "whisper", Ai = "ai", Insert = "insert", Learn = "learn", Review = "review", Ui = "ui" }
}

/// One line of the log.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub ts: String,
    pub level: Level,
    pub cat: Cat,
    pub msg: String,
    pub at: String,
    pub ctx: Option<BTreeMap<String, String>>,
}

impl Entry {
    pub fn id(&self) -> String {
        format!("{}{}", self.ts, self.msg)
    }

    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("ts".into(), Value::String(self.ts.clone()));
        m.insert("level".into(), Value::String(self.level.raw().into()));
        m.insert("cat".into(), Value::String(self.cat.raw().into()));
        m.insert("msg".into(), Value::String(self.msg.clone()));
        m.insert("at".into(), Value::String(self.at.clone()));
        if let Some(ctx) = &self.ctx {
            m.insert("ctx".into(), Value::Object(ctx.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect()));
        }
        Value::Object(m)
    }

    /// Strict, like Swift's synthesized decoding.
    pub fn from_json(v: &Value) -> Option<Entry> {
        let m = v.as_object()?;
        let ctx = match m.get("ctx") {
            None | Some(Value::Null) => None,
            Some(Value::Object(o)) => Some(
                o.iter().map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string()))).collect::<Option<BTreeMap<_, _>>>()?,
            ),
            Some(_) => return None,
        };
        Some(Entry {
            ts: json::get_str(m, "ts")?,
            level: Level::from_raw(m.get("level")?.as_str()?)?,
            cat: Cat::from_raw(m.get("cat")?.as_str()?)?,
            msg: json::get_str(m, "msg")?,
            at: json::get_str(m, "at")?,
            ctx,
        })
    }

    pub fn parse_line(line: &str) -> Option<Entry> {
        let v: Value = serde_json::from_str(line).ok()?;
        Entry::from_json(&v)
    }
}

#[derive(Debug)]
struct Inner {
    dir: Option<PathBuf>,
    silenced: AtomicBool,
    lock: Mutex<()>,
}

/// The log. Cheap to clone (shared). `Log::disabled()` writes nothing.
#[derive(Debug, Clone)]
pub struct Log {
    inner: Arc<Inner>,
}

/// Name of the log file (the Swift app's).
pub const FILE_NAME: &str = "dictee.log";
const MAX_SIZE: u64 = 5_000_000;

impl Log {
    /// A log written in `dir` (created if needed).
    pub fn new(dir: impl Into<PathBuf>) -> Log {
        let dir = dir.into();
        let _ = fs::create_dir_all(&dir);
        Log { inner: Arc::new(Inner { dir: Some(dir), silenced: AtomicBool::new(false), lock: Mutex::new(()) }) }
    }

    /// A log that writes nothing (tests, previews).
    pub fn disabled() -> Log {
        Log { inner: Arc::new(Inner { dir: None, silenced: AtomicBool::new(true), lock: Mutex::new(()) }) }
    }

    /// Tests that cause an error on purpose must not leave it in the user's log.
    pub fn set_silenced(&self, silenced: bool) {
        self.inner.silenced.store(silenced, Ordering::SeqCst);
    }

    pub fn dir(&self) -> Option<&Path> {
        self.inner.dir.as_deref()
    }

    pub fn file_path(&self) -> Option<PathBuf> {
        self.dir().map(|d| d.join(FILE_NAME))
    }

    #[track_caller]
    pub fn debug(&self, cat: Cat, msg: &str, ctx: &[(&str, String)]) {
        self.write(Level::Debug, cat, msg, ctx, std::panic::Location::caller());
    }

    #[track_caller]
    pub fn info(&self, cat: Cat, msg: &str, ctx: &[(&str, String)]) {
        self.write(Level::Info, cat, msg, ctx, std::panic::Location::caller());
    }

    #[track_caller]
    pub fn warning(&self, cat: Cat, msg: &str, ctx: &[(&str, String)]) {
        self.write(Level::Warning, cat, msg, ctx, std::panic::Location::caller());
    }

    #[track_caller]
    pub fn error(&self, cat: Cat, msg: &str, ctx: &[(&str, String)]) {
        self.write(Level::Error, cat, msg, ctx, std::panic::Location::caller());
    }

    /// An error with its cause: adds `error` (its message) and `type` to the context.
    #[track_caller]
    pub fn error_with(&self, cat: Cat, msg: &str, error: &(dyn std::error::Error + 'static), ctx: &[(&str, String)]) {
        let mut c: Vec<(&str, String)> = ctx.to_vec();
        c.push(("error", error.to_string()));
        c.push(("type", error_type(error)));
        self.write(Level::Error, cat, msg, &c, std::panic::Location::caller());
    }

    #[track_caller]
    pub fn fault(&self, cat: Cat, msg: &str, ctx: &[(&str, String)]) {
        self.write(Level::Fault, cat, msg, ctx, std::panic::Location::caller());
    }

    fn write(&self, level: Level, cat: Cat, msg: &str, ctx: &[(&str, String)], at: &std::panic::Location<'_>) {
        if self.inner.silenced.load(Ordering::SeqCst) {
            return;
        }
        let Some(path) = self.file_path() else { return };
        let file = Path::new(at.file()).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let entry = Entry {
            ts: Timestamp::now().to_iso8601_millis(),
            level,
            cat,
            msg: msg.to_string(),
            at: format!("{file}:{}", at.line()),
            ctx: if ctx.is_empty() { None } else { Some(ctx.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()) },
        };
        let mut line = json::to_string(&entry.to_json(), JsonStyle::JOURNAL);
        line.push('\n');
        let _guard = self.inner.lock.lock().unwrap_or_else(|e| e.into_inner());
        if fs::metadata(&path).map(|m| m.len() > MAX_SIZE).unwrap_or(false) {
            self.rotate();
        }
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
            let _ = f.write_all(line.as_bytes());
        }
    }

    fn rotate(&self) {
        let Some(dir) = self.dir() else { return };
        let f2 = dir.join("dictee.2.log");
        let f1 = dir.join("dictee.1.log");
        let _ = fs::remove_file(&f2);
        let _ = fs::rename(&f1, &f2);
        let _ = fs::rename(dir.join(FILE_NAME), &f1);
    }

    /// Writes are synchronous: nothing to wait for (kept for parity with Swift's `Log.flush`).
    pub fn flush(&self) {}

    /// Lines of the kept logs, oldest first (first computation of the counters).
    pub fn recent_lines(&self) -> Vec<String> {
        let Some(dir) = self.dir() else { return vec![] };
        let mut lines = vec![];
        for name in ["dictee.2.log", "dictee.1.log", FILE_NAME] {
            if let Ok(text) = fs::read_to_string(dir.join(name)) {
                lines.extend(text.split('\n').filter(|l| !l.is_empty()).map(str::to_string));
            }
        }
        lines
    }

    /// Last entries of the file, most recent first.
    pub fn recent(&self, levels: &[Level], since: Option<Timestamp>, limit: usize) -> Vec<Entry> {
        let Some(path) = self.file_path() else { return vec![] };
        let Ok(text) = fs::read_to_string(path) else { return vec![] };
        let mut out = vec![];
        for line in text.split('\n').filter(|l| !l.is_empty()).rev() {
            let Some(e) = Entry::parse_line(line) else { continue };
            if !levels.contains(&e.level) {
                continue;
            }
            if let (Some(since), Some(d)) = (since, Timestamp::parse_iso8601_millis(&e.ts)) {
                if d < since {
                    break;
                }
            }
            out.push(e);
            if out.len() >= limit {
                break;
            }
        }
        out
    }
}

fn error_type(error: &(dyn std::error::Error + 'static)) -> String {
    if let Some(io) = error.downcast_ref::<std::io::Error>() {
        return format!("io::{:?}", io.kind());
    }
    "error".into()
}
