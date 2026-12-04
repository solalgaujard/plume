//! The history: its entries, the append-only journal (`history.jsonl`), search, days, and the store
//! (Swift `History.swift`, `HistoryStore.swift`, and the history parts of `Formats.swift`).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};
use uuid::Uuid;

use crate::date::{Calendar, Timestamp};
use crate::formats;
use crate::json::{self, JsonStyle};
use crate::lang::Lang;
use crate::log::Cat;
use crate::persistence::{file_name, DataFolder, Persistence};
use crate::stats::LifetimeStats;
use crate::unicode as u;

/// What an entry is. The file keeps its original format: a cancelled or re-transcribed dictation is known by its engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Dictation,
    Command,
    Cancelled,
    Retranscription,
}

/// One dictation of the history (a line of `history.jsonl`).
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryEntry {
    pub id: Uuid,
    pub date: Timestamp,
    pub app: String,
    pub raw: String,
    pub text: String,
    pub seconds: f64,
    pub latency: f64,
    pub engine: String,
    pub command: bool,
    /// What the AI did: "appliquée", "écartée (…)", "en échec (…)"; `None`: the AI was not asked.
    pub ia: Option<String>,
    pub style: Option<String>,
    /// Identifier of the dictation in the log.
    pub sid: Option<String>,
}

impl HistoryEntry {
    /// Engine value that marks a cancelled dictation (a value of the file, not a label).
    pub const CANCELLED_ENGINE: &'static str = "Annulée";
    /// Engine value that marks a re-transcribed recording.
    pub const RETRANSCRIPTION_ENGINE: &'static str = "Retranscription";
    /// Prefix of `ia` when the AI's text was kept.
    pub const AI_APPLIED: &'static str = "appliquée";

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        date: Timestamp,
        app: impl Into<String>,
        raw: impl Into<String>,
        text: impl Into<String>,
        seconds: f64,
        latency: f64,
        engine: impl Into<String>,
    ) -> HistoryEntry {
        HistoryEntry {
            id: Uuid::new_v4(),
            date,
            app: app.into(),
            raw: raw.into(),
            text: text.into(),
            seconds,
            latency,
            engine: engine.into(),
            command: false,
            ia: None,
            style: None,
            sid: None,
        }
    }

    /// Words of the text (separated by white space).
    pub fn words(&self) -> usize {
        let mut n = 0;
        let mut in_word = false;
        for g in u::graphemes(&self.text) {
            if u::is_whitespace(g) {
                in_word = false;
            } else if !in_word {
                in_word = true;
                n += 1;
            }
        }
        n
    }

    pub fn kind(&self) -> Kind {
        if self.command {
            Kind::Command
        } else if self.engine == Self::CANCELLED_ENGINE {
            Kind::Cancelled
        } else if self.engine == Self::RETRANSCRIPTION_ENGINE {
            Kind::Retranscription
        } else {
            Kind::Dictation
        }
    }

    /// Only inserted dictations count in the figures: not commands, cancelled ones or re-transcriptions.
    pub fn counts_in_stats(&self) -> bool {
        self.kind() == Kind::Dictation
    }

    /// The AI was asked but its output was not kept (refused by a guard, or failed).
    pub fn ai_discarded(&self) -> bool {
        self.ia.as_deref().is_some_and(|ia| !ia.starts_with(Self::AI_APPLIED))
    }

    /// Title of a dictation in the menu: the time, then the start of the text; a cancelled one says so.
    pub fn menu_title(&self, limit: usize, calendar: &Calendar, lang: Lang) -> String {
        let flat_owned = self.text.replace('\n', " ");
        let flat = u::trim_whitespaces(&flat_owned);
        let shown = if u::count(flat) > limit {
            format!("{}…", u::trim_whitespaces(u::prefix(flat, limit)))
        } else {
            flat.to_string()
        };
        let cancelled = if self.kind() == Kind::Cancelled { lang.pick("Annulée · ", "Cancelled · ") } else { "" };
        format!("{}  {cancelled}{shown}", formats::time(self.date, calendar))
    }

    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("id".into(), Value::String(json::uuid_string(&self.id)));
        m.insert("date".into(), json::date_value(self.date));
        m.insert("app".into(), Value::String(self.app.clone()));
        m.insert("raw".into(), Value::String(self.raw.clone()));
        m.insert("text".into(), Value::String(self.text.clone()));
        m.insert("seconds".into(), json::f64_value(self.seconds));
        m.insert("latency".into(), json::f64_value(self.latency));
        m.insert("engine".into(), Value::String(self.engine.clone()));
        m.insert("command".into(), Value::Bool(self.command));
        for (k, v) in [("ia", &self.ia), ("style", &self.style), ("sid", &self.sid)] {
            if let Some(v) = v {
                m.insert(k.into(), Value::String(v.clone()));
            }
        }
        Value::Object(m)
    }

    /// Tolerant reading: a missing key takes its default (a missing or invalid `id` gets a new one, as in Swift);
    /// only `date` is required.
    pub fn from_json(v: &Value) -> Option<HistoryEntry> {
        let m = v.as_object()?;
        let opt_str = |k: &str| m.get(k).and_then(Value::as_str).map(str::to_string);
        Some(HistoryEntry {
            id: json::get_uuid(m, "id").unwrap_or_else(Uuid::new_v4),
            date: json::get_date(m, "date")?,
            app: opt_str("app").unwrap_or_default(),
            raw: opt_str("raw").unwrap_or_default(),
            text: opt_str("text").unwrap_or_default(),
            seconds: json::get_f64(m, "seconds").unwrap_or(0.0),
            latency: json::get_f64(m, "latency").unwrap_or(0.0),
            engine: opt_str("engine").unwrap_or_default(),
            command: json::get_bool(m, "command").unwrap_or(false),
            ia: opt_str("ia"),
            style: opt_str("style"),
            sid: opt_str("sid"),
        })
    }

    /// Reads a history file (a JSON list) entry by entry: a damaged entry does not lose the others.
    /// `None` if the file is not a JSON list; otherwise the entries and the number left aside.
    pub fn decode_list(data: &[u8]) -> Option<(Vec<HistoryEntry>, usize)> {
        let v: Value = serde_json::from_slice(data).ok()?;
        let list = v.as_array()?;
        let entries: Vec<HistoryEntry> = list.iter().filter_map(HistoryEntry::from_json).collect();
        let skipped = list.len() - entries.len();
        Some((entries, skipped))
    }

    /// Encodes a list as the old `history.json` was (JSON list).
    pub fn encode_list(entries: &[HistoryEntry]) -> String {
        json::to_string(&Value::Array(entries.iter().map(HistoryEntry::to_json).collect()), JsonStyle::COMPACT)
    }
}

impl serde::Serialize for HistoryEntry {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.to_json().serialize(s)
    }
}

impl<'de> serde::Deserialize<'de> for HistoryEntry {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        HistoryEntry::from_json(&v).ok_or_else(|| serde::de::Error::custom("history entry: missing or invalid date"))
    }
}

// ── Journal ──────────────────────────────────────────────────────────────────────────────────────────────────

/// An event of the journal.
#[derive(Debug, Clone, PartialEq)]
pub enum Record {
    Entry(HistoryEntry),
    Removed(Uuid),
}

/// What reading a journal gives.
#[derive(Debug, Clone, PartialEq)]
pub struct Replay {
    /// The dictations kept, most recent first.
    pub entries: Vec<HistoryEntry>,
    /// Unreadable lines (end of file cut by a crash, damaged line): left aside, the others are kept.
    pub skipped: usize,
    /// Readable lines that no longer serve: removed dictations, replaced versions, removals.
    pub dead: usize,
    /// False if the file stops in the middle of a line: the next write must first start a new line.
    pub ends_with_newline: bool,
}

/// The history file: one line per event, appended at the end. Two kinds of lines: a dictation (the same object as in
/// the archives) or a removal (`{"id": …, "retiree": true}`). A dictation written again further down (corrected
/// text, removal undone) replaces the previous one and keeps its place. Pure logic: bytes in, dictations out.
pub struct HistoryJournal;

impl HistoryJournal {
    pub const FILE_NAME: &'static str = "history.jsonl";
    /// The file before the journal: every dictation in one JSON list, most recent first.
    pub const LEGACY_NAME: &'static str = "history.json";
    /// Name under which the old file is kept once taken into the journal.
    pub const LEGACY_KEPT_NAME: &'static str = "history.avant-journal.json";

    /// The line of an event, newline included. JSON escapes the text's line breaks: one dictation, one line.
    pub fn line(record: &Record) -> Vec<u8> {
        let v = match record {
            Record::Entry(e) => e.to_json(),
            Record::Removed(id) => {
                let mut m = Map::new();
                m.insert("id".into(), Value::String(json::uuid_string(id)));
                m.insert("retiree".into(), Value::Bool(true));
                Value::Object(m)
            }
        };
        let mut s = json::to_string(&v, JsonStyle::JOURNAL);
        s.push('\n');
        s.into_bytes()
    }

    /// Reads a journal from start to end.
    pub fn replay(data: &[u8]) -> Replay {
        let mut slots: Vec<Option<HistoryEntry>> = vec![];
        let mut index: HashMap<Uuid, usize> = HashMap::new();
        let mut skipped = 0;
        let mut valid = 0;
        for raw in data.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
            if raw.iter().all(|&b| b == b' ' || b == b'\r' || b == b'\t') {
                continue;
            }
            let value: Option<Value> = serde_json::from_slice(raw).ok();
            if let Some(id) = value.as_ref().and_then(tombstone) {
                valid += 1;
                if let Some(&i) = index.get(&id) {
                    slots[i] = None;
                }
            } else if let Some(e) = value.as_ref().and_then(HistoryEntry::from_json) {
                valid += 1;
                if let Some(&i) = index.get(&e.id) {
                    slots[i] = Some(e);
                } else {
                    index.insert(e.id, slots.len());
                    slots.push(Some(e));
                }
            } else {
                skipped += 1;
            }
        }
        let entries: Vec<HistoryEntry> = slots.into_iter().rev().flatten().collect();
        Replay {
            dead: valid - entries.len(),
            entries,
            skipped,
            ends_with_newline: data.last().is_none_or(|&b| b == b'\n'),
        }
    }

    /// The shortest journal that says the same: one line per kept dictation, oldest first.
    pub fn compacted(entries: &[HistoryEntry]) -> Vec<u8> {
        entries.iter().rev().flat_map(|e| Self::line(&Record::Entry(e.clone()))).collect()
    }

    /// The journal is rewritten (at launch only) when dead lines weigh: more than 500, or more than the live ones.
    pub fn needs_compaction(dead: usize, live: usize) -> bool {
        dead > 500 || (dead > 50 && dead > live)
    }

    /// Taking the old file over: its dictations, then those of a journal already started. A dictation present on both
    /// sides is kept once. `None` if the old file is not a JSON list.
    pub fn merged(legacy: &[u8], journal: Option<&[u8]>) -> Option<(Vec<HistoryEntry>, usize)> {
        let (old, old_skipped) = HistoryEntry::decode_list(legacy)?;
        let Some(journal) = journal.filter(|j| !j.is_empty()) else { return Some((old, old_skipped)) };
        let mut data = Self::compacted(&old);
        data.extend_from_slice(journal);
        let both = Self::replay(&data);
        // Two files written at different times: only the date tells the order.
        let mut indexed: Vec<(usize, HistoryEntry)> = both.entries.into_iter().enumerate().collect();
        indexed.sort_by(|(ia, a), (ib, b)| {
            b.date.0.partial_cmp(&a.date.0).unwrap_or(std::cmp::Ordering::Equal).then(ia.cmp(ib))
        });
        Some((indexed.into_iter().map(|(_, e)| e).collect(), old_skipped + both.skipped))
    }
}

/// `{"id": …, "retiree": true}` (both keys required; `retiree` must be true).
fn tombstone(v: &Value) -> Option<Uuid> {
    let m = v.as_object()?;
    let id = json::get_uuid(m, "id")?;
    json::get_bool(m, "retiree")?.then_some(id)
}

// ── Search, days, layout ─────────────────────────────────────────────────────────────────────────────────────

/// A day of the history, with its dictations (most recent first).
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryDay {
    pub day: Timestamp,
    pub entries: Vec<HistoryEntry>,
}

impl HistoryDay {
    /// Dictations inserted that day (not cancelled ones, commands or re-transcriptions), like the home figures.
    pub fn counted(&self) -> usize {
        self.entries.iter().filter(|e| e.counts_in_stats()).count()
    }

    pub fn words(&self) -> usize {
        self.entries.iter().filter(|e| e.counts_in_stats()).map(HistoryEntry::words).sum()
    }
}

pub struct HistoryQuery;

/// `split(whereSeparator: { $0.isWhitespace })` on `Character`s.
fn split_whitespace_graphemes(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    for g in u::graphemes(s) {
        if u::is_whitespace(g) {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push_str(g);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

impl HistoryQuery {
    /// Dictations that contain every searched word (in the text, the raw text or the app name), without case or accents.
    pub fn filter(items: &[HistoryEntry], search: &str, cancelled_only: bool) -> Vec<HistoryEntry> {
        let folded_search = formats::folded(search);
        let terms = split_whitespace_graphemes(&folded_search);
        if terms.is_empty() && !cancelled_only {
            return items.to_vec();
        }
        items
            .iter()
            .filter(|e| {
                if cancelled_only && e.kind() != Kind::Cancelled {
                    return false;
                }
                if terms.is_empty() {
                    return true;
                }
                let hay = formats::folded(&format!("{}\n{}\n{}", e.text, e.raw, e.app));
                terms.iter().all(|t| hay.contains(t.as_str()))
            })
            .cloned()
            .collect()
    }

    /// Groups by day, in the order received (most recent first).
    pub fn days(items: &[HistoryEntry], calendar: &Calendar) -> Vec<HistoryDay> {
        let mut out: Vec<HistoryDay> = vec![];
        for e in items {
            let day = calendar.start_of_day(e.date);
            match out.last_mut() {
                Some(last) if last.day == day => last.entries.push(e.clone()),
                _ => out.push(HistoryDay { day, entries: vec![e.clone()] }),
            }
        }
        out
    }
}

/// Measures of the History page that can be computed without an interface.
pub struct HistoryLayout;

impl HistoryLayout {
    /// Height of the correction box: enough to read the text without scrolling, up to 320 points.
    pub fn editor_height(text: &str) -> f64 {
        let lines: i64 = text.split('\n').map(|l| ((u::count(l) as f64 / 72.0).ceil() as i64).max(1)).sum();
        (lines as f64 * 20.0 + 20.0).clamp(84.0, 320.0)
    }

    /// The margin of a list of dictations names the app only at the top of the list, then when it changes.
    pub fn names_app(index: usize, entries: &[HistoryEntry]) -> bool {
        let Some(e) = entries.get(index) else { return false };
        if e.app.is_empty() {
            return false;
        }
        index == 0 || entries[index - 1].app != e.app
    }
}

// ── Store ────────────────────────────────────────────────────────────────────────────────────────────────────

/// The history and the counters, in memory and on disk (Swift `HistoryStore`, without Combine nor a queue: writes
/// happen when the method is called).
#[derive(Debug)]
pub struct HistoryStore {
    items: Vec<HistoryEntry>,
    stats: LifetimeStats,
    /// Folder of the files; `None`: everything stays in memory (tests, previews).
    folder: Option<PathBuf>,
    persistence: Persistence,
    /// Local calendar: names the monthly archives.
    calendar: Calendar,
}

impl HistoryStore {
    /// Dictations kept in the window. What leaves it goes to the month's archive: nothing is thrown away.
    pub const LIMIT: usize = 5000;

    /// In memory, with these dictations (counters computed from them unless given).
    pub fn in_memory(items: Vec<HistoryEntry>, stats: Option<LifetimeStats>) -> HistoryStore {
        let stats = stats.unwrap_or_else(|| {
            let mut st = LifetimeStats::default();
            for e in &items {
                st.add(e);
            }
            st
        });
        HistoryStore { items, stats, folder: None, persistence: Persistence::read_only(), calendar: Calendar::utc() }
    }

    /// On disk. `calendar`: local time (names the monthly archives); `log_lines` gives the app log's lines, for the
    /// first computation of the counters.
    pub fn open(
        folder: &Path,
        persistence: Persistence,
        calendar: Calendar,
        log_lines: impl FnOnce() -> Vec<String>,
    ) -> HistoryStore {
        let mut store = HistoryStore {
            items: vec![],
            stats: LifetimeStats::default(),
            folder: Some(folder.to_path_buf()),
            persistence,
            calendar,
        };
        store.load(folder);
        let stats_file = folder.join(DataFolder::STATS);
        match fs::read(&stats_file).ok().and_then(|d| LifetimeStats::decode(&d)) {
            Some(st) => store.stats = st,
            None => {
                store.stats = LifetimeStats::seed(&store.items, &log_lines());
                store.persistence.log().info(
                    Cat::App,
                    "Counters computed for the first time",
                    &[("words", store.stats.words.to_string()), ("dictations", store.stats.dictations.to_string())],
                );
                store.save_stats();
            }
        }
        store
    }

    pub fn items(&self) -> &[HistoryEntry] {
        &self.items
    }

    pub fn stats(&self) -> &LifetimeStats {
        &self.stats
    }

    fn journal_path(&self) -> Option<PathBuf> {
        self.folder.as_ref().map(|f| f.join(HistoryJournal::FILE_NAME))
    }

    fn stats_path(&self) -> Option<PathBuf> {
        self.folder.as_ref().map(|f| f.join(DataFolder::STATS))
    }

    pub fn archive_dir(&self) -> Option<PathBuf> {
        self.folder.as_ref().map(|f| f.join(DataFolder::ARCHIVES))
    }

    fn load(&mut self, folder: &Path) {
        let journal = folder.join(HistoryJournal::FILE_NAME);
        let legacy = folder.join(HistoryJournal::LEGACY_NAME);
        let journal_data = fs::read(&journal).ok();
        if let Ok(legacy_data) = fs::read(&legacy) {
            self.migrate(&legacy_data, journal_data.as_deref(), folder);
            return;
        }
        let Some(journal_data) = journal_data else { return };
        let read = HistoryJournal::replay(&journal_data);
        self.items = read.entries.clone();
        if self.persistence.is_read_only() {
            return;
        }
        if read.skipped > 0 {
            // Damaged lines: a copy of the file is kept before any rewrite.
            let backup = folder.join(format!("history.illisible-{}.jsonl", Timestamp::now().0 as i64));
            let _ = fs::copy(&journal, &backup);
            self.persistence.log().error(
                Cat::App,
                "History partly unreadable: copy kept",
                &[("copy", file_name(&backup)), ("read", self.items.len().to_string()), ("skipped", read.skipped.to_string())],
            );
        }
        if read.skipped > 0 || HistoryJournal::needs_compaction(read.dead, read.entries.len()) {
            if self.persistence.write(&HistoryJournal::compacted(&self.items), &journal) {
                self.persistence.log().info(
                    Cat::App,
                    "History compacted",
                    &[("dictations", self.items.len().to_string()), ("lines_removed", (read.dead + read.skipped).to_string())],
                );
            }
        } else if !read.ends_with_newline {
            self.persistence.append(b"\n", &journal);
        }
    }

    /// Takes the old `history.json` into the journal. The old file is renamed only once the journal is written and
    /// read back identical; at the slightest doubt it stays in place and the takeover starts again next launch.
    fn migrate(&mut self, legacy_data: &[u8], journal_data: Option<&[u8]>, folder: &Path) {
        let journal = folder.join(HistoryJournal::FILE_NAME);
        let legacy = folder.join(HistoryJournal::LEGACY_NAME);
        let Some((entries, skipped)) = HistoryJournal::merged(legacy_data, journal_data) else {
            // Old file unreadable: put it aside as it is and go on with the journal if there is one.
            self.items = journal_data.map(|d| HistoryJournal::replay(d).entries).unwrap_or_default();
            if self.persistence.is_read_only() {
                return;
            }
            let backup = folder.join(format!("history.illisible-{}.json", Timestamp::now().0 as i64));
            let _ = fs::rename(&legacy, &backup);
            self.persistence.log().error(Cat::App, "Old history unreadable: put aside", &[("copy", file_name(&backup))]);
            return;
        };
        self.items = entries;
        if self.persistence.is_read_only() {
            return;
        }
        let data = HistoryJournal::compacted(&self.items);
        let verified = self.persistence.write(&data, &journal)
            && fs::read(&journal).map(|back| HistoryJournal::replay(&back).entries == self.items).unwrap_or(false);
        if !verified {
            self.persistence.log().error(
                Cat::App,
                "History takeover not verified: the old file stays in place",
                &[("dictations", self.items.len().to_string())],
            );
            return;
        }
        let mut kept = folder.join(HistoryJournal::LEGACY_KEPT_NAME);
        if kept.exists() {
            kept = folder.join(format!("history.avant-journal-{}.json", Timestamp::now().0 as i64));
        }
        match fs::rename(&legacy, &kept) {
            Ok(()) => self.persistence.log().info(
                Cat::App,
                "History taken into the journal",
                &[
                    ("dictations", self.items.len().to_string()),
                    ("skipped", skipped.to_string()),
                    ("old_file", file_name(&kept)),
                ],
            ),
            Err(e) => self.persistence.log().error_with(Cat::App, "Old history not renamed", &e, &[]),
        }
    }

    pub fn add(&mut self, e: HistoryEntry) {
        self.items.insert(0, e.clone());
        let mut lines = HistoryJournal::line(&Record::Entry(e.clone()));
        if self.items.len() > Self::LIMIT {
            let overflow: Vec<HistoryEntry> = self.items.split_off(Self::LIMIT);
            self.archive(&overflow);
            for old in &overflow {
                lines.extend(HistoryJournal::line(&Record::Removed(old.id)));
            }
        }
        self.stats.add(&e);
        self.append(&lines);
        self.save_stats();
    }

    /// Text corrected by hand in the history.
    pub fn update(&mut self, id: Uuid, text: &str) {
        let Some(i) = self.items.iter().position(|e| e.id == id) else { return };
        self.items[i].text = text.to_string();
        let line = HistoryJournal::line(&Record::Entry(self.items[i].clone()));
        self.append(&line);
    }

    /// Removes a dictation from the history (its figures stay counted). Returns it and its place, to put it back.
    pub fn remove(&mut self, id: Uuid) -> Option<(HistoryEntry, usize)> {
        let i = self.items.iter().position(|e| e.id == id)?;
        let e = self.items.remove(i);
        self.append(&HistoryJournal::line(&Record::Removed(id)));
        Some((e, i))
    }

    /// Puts a removed dictation back at its place (in the journal, its first line keeps it).
    pub fn restore(&mut self, e: HistoryEntry, index: usize) {
        if self.items.iter().any(|x| x.id == e.id) {
            return;
        }
        let line = HistoryJournal::line(&Record::Entry(e.clone()));
        self.items.insert(index.min(self.items.len()), e);
        self.append(&line);
    }

    /// Erases the kept dictations, archives included. The counters stay: they are figures, not texts.
    pub fn clear(&mut self) {
        self.items.clear();
        if self.persistence.is_read_only() {
            return;
        }
        let (Some(journal), Some(archives)) = (self.journal_path(), self.archive_dir()) else { return };
        self.persistence.write(b"", &journal);
        let _ = fs::remove_dir_all(archives);
    }

    /// Writes are synchronous: nothing to wait for (kept for parity with Swift's `flush`).
    pub fn flush(&self) {}

    fn append(&self, lines: &[u8]) {
        if self.persistence.is_read_only() || lines.is_empty() {
            return;
        }
        if let Some(journal) = self.journal_path() {
            self.persistence.append(lines, &journal);
        }
    }

    fn save_stats(&self) {
        if self.persistence.is_read_only() {
            return;
        }
        if let Some(path) = self.stats_path() {
            self.persistence.write(self.stats.to_json_string().as_bytes(), &path);
        }
    }

    /// Dictations leaving the history are appended to their month's file, one per line.
    fn archive(&self, entries: &[HistoryEntry]) {
        if self.persistence.is_read_only() || entries.is_empty() {
            return;
        }
        let Some(dir) = self.archive_dir() else { return };
        let _ = fs::create_dir_all(&dir);
        for e in entries {
            let name = Self::archive_name(e.date, &self.calendar);
            self.persistence.append(&HistoryJournal::line(&Record::Entry(e.clone())), &dir.join(name));
        }
    }

    /// Name of the archive file of a date: "historique-2026-12.jsonl".
    pub fn archive_name(date: Timestamp, calendar: &Calendar) -> String {
        let c = calendar.components(date);
        format!("historique-{:04}-{:02}.jsonl", c.year, c.month)
    }

    /// Today's figures, counted like the lifetime ones.
    pub fn today(&self, now: Timestamp, calendar: &Calendar) -> LifetimeStats {
        Self::stats_of(&self.items, now, calendar)
    }

    /// The figures of a day (the list goes from the most recent to the oldest).
    pub fn stats_of(items: &[HistoryEntry], day: Timestamp, calendar: &Calendar) -> LifetimeStats {
        let start = calendar.start_of_day(day);
        let mut st = LifetimeStats::default();
        for e in items {
            if e.date < start {
                break;
            }
            st.add(e);
        }
        st
    }

    /// Last dictation to paste again: the last dictation, cancelled included, commands excluded.
    pub fn last_pasteable(&self) -> Option<&HistoryEntry> {
        self.items.iter().find(|e| !e.command)
    }

    /// Average wait of the last inserted dictations.
    pub fn recent_latency(&self) -> f64 {
        let recent: Vec<f64> =
            self.items.iter().filter(|e| e.kind() == Kind::Dictation && e.latency > 0.0).take(20).map(|e| e.latency).collect();
        if recent.is_empty() {
            0.0
        } else {
            recent.iter().sum::<f64>() / recent.len() as f64
        }
    }

    pub fn stats_line(&self, lang: Lang) -> String {
        match lang {
            Lang::Fr => format!(
                "{} mots dictés · {} gagnées",
                formats::compact(self.stats.words, lang),
                formats::saved(self.stats.saved_minutes())
            ),
            Lang::En => format!(
                "{} words dictated · {} saved",
                formats::compact(self.stats.words, lang),
                formats::saved(self.stats.saved_minutes())
            ),
        }
    }
}
