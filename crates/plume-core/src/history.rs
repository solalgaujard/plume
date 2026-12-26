//! The history of dictations: a journal on disk (`history.jsonl`), one line per event, only ever added to.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Datelike, Local, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::files;
use crate::stats::Stats;

/// What an entry is, read from its `engine` and `command` fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Dictation,
    Command,
    Cancelled,
    /// A recording transcribed again.
    Retranscription,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: Uuid,
    pub date: DateTime<Utc>,
    /// The app it was dictated in.
    pub app: String,
    /// What was heard, and what was written.
    pub raw: String,
    pub text: String,
    /// Length of the audio, and wait between the end of speech and the text.
    pub seconds: f64,
    pub latency: f64,
    pub engine: String,
    #[serde(default)]
    pub command: bool,
    /// What the AI did: "appliquée", "écartée (…)", "en échec (…)". Nothing when it was not asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ia: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    /// Identifier of the dictation in the log.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sid: Option<String>,
}

impl HistoryEntry {
    /// Values of `engine` that say what the entry is.
    pub const CANCELLED: &'static str = "Annulée";
    pub const RETRANSCRIPTION: &'static str = "Retranscription";

    pub fn kind(&self) -> Kind {
        match self.engine.as_str() {
            _ if self.command => Kind::Command,
            Self::CANCELLED => Kind::Cancelled,
            Self::RETRANSCRIPTION => Kind::Retranscription,
            _ => Kind::Dictation,
        }
    }
}

/// A line of the journal. An entry written again further down replaces the first one, at its place.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
enum Line {
    Entry(HistoryEntry),
    Removed { id: Uuid, retiree: bool },
}

impl Line {
    fn bytes(&self) -> Vec<u8> {
        let mut line = serde_json::to_vec(self).unwrap_or_default();
        line.push(b'\n');
        line
    }
}

/// What a journal holds.
#[derive(Debug, Default)]
struct Replay {
    /// Oldest first.
    entries: Vec<HistoryEntry>,
    /// Lines that cannot be read: a crash cut the last one, or the file is damaged.
    damaged: usize,
    /// Lines that no longer serve.
    dead: usize,
}

fn replay(data: &[u8]) -> Replay {
    let mut entries: Vec<Option<HistoryEntry>> = Vec::new();
    let mut places: HashMap<Uuid, usize> = HashMap::new();
    let (mut lines, mut damaged) = (0, 0);
    for line in data.split(|b| *b == b'\n').filter(|line| !line.trim_ascii().is_empty()) {
        lines += 1;
        match serde_json::from_slice(line) {
            Ok(Line::Entry(entry)) => match places.get(&entry.id) {
                Some(&place) => entries[place] = Some(entry),
                None => {
                    places.insert(entry.id, entries.len());
                    entries.push(Some(entry));
                }
            },
            Ok(Line::Removed { id, .. }) => {
                if let Some(&place) = places.get(&id) {
                    entries[place] = None;
                }
            }
            Err(_) => damaged += 1,
        }
    }
    let entries: Vec<HistoryEntry> = entries.into_iter().flatten().collect();
    Replay { dead: lines - damaged - entries.len(), entries, damaged }
}

/// The history and its counters, in memory and on disk.
#[derive(Debug)]
pub struct History {
    folder: PathBuf,
    /// Most recent first.
    entries: Vec<HistoryEntry>,
    stats: Stats,
}

impl History {
    const JOURNAL: &'static str = "history.jsonl";
    const STATS: &'static str = "stats.json";
    const ARCHIVES: &'static str = "archives";
    /// Entries kept in memory. The older ones go to the archive of their month.
    const LIMIT: usize = 5000;

    pub fn open(folder: &Path) -> History {
        let journal = folder.join(Self::JOURNAL);
        let Replay { mut entries, damaged, dead } = replay(&fs::read(&journal).unwrap_or_default());
        if damaged > 0 {
            files::set_aside(&journal);
        }
        if damaged > 0 || dead > 500 {
            files::write(&journal, &entries.iter().flat_map(|e| Line::Entry(e.clone()).bytes()).collect::<Vec<_>>());
        }
        entries.reverse();
        let stats = fs::read(folder.join(Self::STATS)).ok().and_then(|data| serde_json::from_slice(&data).ok());
        History { folder: folder.into(), stats: stats.unwrap_or_else(|| Stats::of(&entries)), entries }
    }

    /// Most recent first.
    pub fn entries(&self) -> &[HistoryEntry] {
        &self.entries
    }

    pub fn stats(&self) -> &Stats {
        &self.stats
    }

    pub fn today(&self) -> Stats {
        let day = |date: DateTime<Utc>| date.with_timezone(&Local).date_naive();
        let today = day(Utc::now());
        Stats::of(self.entries.iter().take_while(|entry| day(entry.date) == today))
    }

    pub fn find(&self, id: Uuid) -> Option<&HistoryEntry> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    /// The last dictation, to paste it again; a cancelled one too.
    pub fn last_dictation(&self) -> Option<&HistoryEntry> {
        self.entries.iter().find(|entry| !entry.command)
    }

    pub fn add(&mut self, entry: HistoryEntry) {
        self.stats.add(&entry);
        files::write(&self.folder.join(Self::STATS), &serde_json::to_vec_pretty(&self.stats).unwrap_or_default());
        self.append(&Line::Entry(entry.clone()));
        self.entries.insert(0, entry);
        for old in self.entries.split_off(self.entries.len().min(Self::LIMIT)) {
            if self.archive(&old) {
                self.append(&Line::Removed { id: old.id, retiree: true });
            }
        }
    }

    /// Corrects the text of an entry. Returns the entry as it was.
    pub fn correct(&mut self, id: Uuid, text: &str) -> Option<HistoryEntry> {
        let entry = self.entries.iter_mut().find(|entry| entry.id == id)?;
        let before = entry.clone();
        entry.text = text.into();
        let line = Line::Entry(entry.clone());
        self.append(&line);
        Some(before)
    }

    /// Returns the entry and its place, to put it back.
    pub fn remove(&mut self, id: Uuid) -> Option<(HistoryEntry, usize)> {
        let place = self.entries.iter().position(|entry| entry.id == id)?;
        self.append(&Line::Removed { id, retiree: true });
        Some((self.entries.remove(place), place))
    }

    pub fn put_back(&mut self, entry: HistoryEntry, place: usize) {
        if self.find(entry.id).is_none() {
            self.append(&Line::Entry(entry.clone()));
            self.entries.insert(place.min(self.entries.len()), entry);
        }
    }

    /// Erases every text, archives included. The counters stay: they are figures.
    pub fn clear(&mut self) {
        self.entries.clear();
        files::write(&self.folder.join(Self::JOURNAL), b"");
        let _ = fs::remove_dir_all(self.folder.join(Self::ARCHIVES));
    }

    fn append(&self, line: &Line) {
        files::append(&self.folder.join(Self::JOURNAL), &line.bytes());
    }

    fn archive(&self, entry: &HistoryEntry) -> bool {
        let archives = self.folder.join(Self::ARCHIVES);
        let _ = fs::create_dir_all(&archives);
        let date = entry.date.with_timezone(&Local);
        files::append(&archives.join(format!("historique-{}-{:02}.jsonl", date.year(), date.month())), &Line::Entry(entry.clone()).bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> PathBuf {
        let folder = std::env::temp_dir().join(format!("plume-history-{}", Uuid::new_v4()));
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn entry(text: &str) -> HistoryEntry {
        HistoryEntry {
            id: Uuid::new_v4(),
            date: Utc::now(),
            app: "Notes".into(),
            raw: text.into(),
            text: text.into(),
            seconds: 2.0,
            latency: 0.1,
            engine: "Règles".into(),
            command: false,
            ia: None,
            style: None,
            sid: None,
        }
    }

    fn texts(history: &History) -> Vec<&str> {
        history.entries().iter().map(|e| e.text.as_str()).collect()
    }

    #[test]
    fn what_is_done_is_found_again_at_the_next_start() {
        let folder = folder();
        let mut history = History::open(&folder);
        for text in ["un", "deux mots", "trois"] {
            history.add(entry(text));
        }
        let id = history.entries()[1].id;
        assert_eq!(history.correct(id, "deux mots corrigés").unwrap().text, "deux mots");
        let (removed, place) = history.remove(history.entries()[0].id).unwrap();
        assert_eq!((removed.text.as_str(), place), ("trois", 0));
        assert_eq!(texts(&History::open(&folder)), ["deux mots corrigés", "un"]);
        history.put_back(removed.clone(), place);
        history.put_back(removed, place);
        let again = History::open(&folder);
        assert_eq!(texts(&again), ["trois", "deux mots corrigés", "un"]);
        assert_eq!((again.stats().dictations, again.stats().words), (3, 4));
        assert_eq!(again.today().dictations, 3);
    }

    #[test]
    fn only_dictations_count() {
        let cancelled = HistoryEntry { engine: HistoryEntry::CANCELLED.into(), ..entry("annulée") };
        let command = HistoryEntry { command: true, ..entry("traduis") };
        assert_eq!((cancelled.kind(), command.kind()), (Kind::Cancelled, Kind::Command));
        let mut history = History::open(&folder());
        for e in [entry("un deux"), cancelled, command] {
            history.add(e);
        }
        assert_eq!((history.stats().dictations, history.stats().words), (1, 2));
        assert_eq!(history.last_dictation().unwrap().text, "annulée");
    }

    #[test]
    fn a_journal_cut_by_a_crash_keeps_its_other_lines() {
        let folder = folder();
        let mut history = History::open(&folder);
        history.add(entry("gardée"));
        files::append(&folder.join(History::JOURNAL), b"{\"id\":\"6F2A7C1E-0B1D-4C55");
        assert_eq!(texts(&History::open(&folder)), ["gardée"]);
        assert!(fs::read_dir(&folder).unwrap().flatten().any(|f| f.file_name().to_string_lossy().contains("unreadable")));
        history.add(entry("suivante"));
        assert_eq!(texts(&History::open(&folder)), ["suivante", "gardée"]);
    }

    #[test]
    fn a_line_of_an_earlier_version_is_read() {
        let line = r#"{"app":"Code","command":false,"date":"2026-12-03T01:29:43Z","engine":"Claude (abonnement)","ia":"appliquée","id":"6F2A7C1E-0B1D-4C55-9C0A-1B2C3D4E5F60","latency":0.6621450185775757,"raw":"voir https://a.b/c","seconds":1,"sid":"a1b2c3","style":"code","text":"Voir https://a.b/c.\n\"ok\""}"#;
        let removed = r#"{"id":"6F2A7C1E-0B1D-4C55-9C0A-1B2C3D4E5F60","retiree":true}"#;
        let read = replay(format!("{line}\r\n").as_bytes());
        assert_eq!((read.entries[0].text.as_str(), read.damaged), ("Voir https://a.b/c.\n\"ok\"", 0));
        assert!(replay(format!("{line}\n{removed}\n").as_bytes()).entries.is_empty());
    }

    #[test]
    fn the_oldest_entries_go_to_the_archive_of_their_month() {
        let folder = folder();
        let mut history = History::open(&folder);
        history.entries = (0..History::LIMIT).map(|_| entry("ancienne")).collect();
        history.add(entry("nouvelle"));
        assert_eq!(history.entries().len(), History::LIMIT);
        let archive = fs::read_dir(folder.join(History::ARCHIVES)).unwrap().next().unwrap().unwrap().path();
        assert_eq!(fs::read_to_string(archive).unwrap().lines().count(), 1);
        history.clear();
        assert!(History::open(&folder).entries().is_empty() && !folder.join(History::ARCHIVES).exists());
        assert_eq!(history.stats().dictations, 1);
    }
}
