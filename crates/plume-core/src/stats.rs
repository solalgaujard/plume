//! The counters of the home page, which outlive the history.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::history::{HistoryEntry, Kind};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    pub words: usize,
    pub dictations: usize,
    /// Time spent speaking.
    pub seconds: f64,
    /// The first dictation counted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<DateTime<Utc>>,
}

impl Stats {
    /// Counts a dictation. Commands, cancelled dictations and recordings transcribed again do not count.
    pub fn add(&mut self, entry: &HistoryEntry) {
        if entry.kind() != Kind::Dictation {
            return;
        }
        self.words += entry.text.split_whitespace().count();
        self.dictations += 1;
        self.seconds += entry.seconds;
        self.since = Some(self.since.map_or(entry.date, |since| since.min(entry.date)));
    }

    pub fn of<'a>(entries: impl IntoIterator<Item = &'a HistoryEntry>) -> Stats {
        let mut stats = Stats::default();
        entries.into_iter().for_each(|entry| stats.add(entry));
        stats
    }
}
