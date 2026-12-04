//! Counters since the first day (`stats.json`, Swift `LifetimeStats`). The history keeps only the last dictations;
//! the figures are never erased.

use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::date::Timestamp;
use crate::history::HistoryEntry;
use crate::json::{self, JsonStyle};
use crate::log::Entry;
use crate::unicode as u;

/// Messages of the log that the first computation reads: the Swift app's (French), and the Rust engine's.
pub const MSG_TRANSCRIBED: &[&str] = &["Dictée transcrite", "Dictation transcribed"];
pub const MSG_INSERTED: &[&str] = &["Texte inséré", "Text inserted"];

#[derive(Debug, Clone, PartialEq, Default)]
pub struct LifetimeStats {
    pub words: i64,
    pub seconds: f64,
    pub dictations: i64,
    pub since: Option<Timestamp>,
}

impl LifetimeStats {
    pub fn add(&mut self, e: &HistoryEntry) {
        if !e.counts_in_stats() {
            return;
        }
        self.words += e.words() as i64;
        self.seconds += e.seconds;
        self.dictations += 1;
        if self.since.is_none_or(|s| e.date < s) {
            self.since = Some(e.date);
        }
    }

    /// Speaking rate, in words per minute.
    pub fn words_per_minute(&self) -> i64 {
        if self.seconds > 5.0 {
            (self.words as f64 / (self.seconds / 60.0)).round() as i64
        } else {
            0
        }
    }

    /// Time saved compared with typing at 40 words per minute.
    pub fn saved_minutes(&self) -> f64 {
        (self.words as f64 / 40.0 - self.seconds / 60.0).max(0.0)
    }

    /// First computation, for an installation without counters yet: the history gives the exact figures of its
    /// dictations; the log (which never holds the text, only lengths and durations) estimates those already gone.
    pub fn seed(history: &[HistoryEntry], log_lines: &[String]) -> LifetimeStats {
        let mut st = LifetimeStats::default();
        for e in history {
            st.add(e);
        }
        let chars: usize = history.iter().filter(|e| e.counts_in_stats()).map(|e| u::count(&e.text)).sum();
        let chars_per_word = if st.words > 200 { chars as f64 / st.words as f64 } else { 6.0 };
        let cutoff = history.iter().map(|e| e.date).fold(None, |m: Option<Timestamp>, d| Some(m.map_or(d, |m| if d < m { d } else { m })));
        let mut audio: HashMap<String, f64> = HashMap::new();
        for line in log_lines {
            if !MSG_TRANSCRIBED.iter().chain(MSG_INSERTED).any(|m| line.contains(m)) {
                continue;
            }
            let Some(e) = Entry::parse_line(line) else { continue };
            let Some(ctx) = &e.ctx else { continue };
            let Some(sid) = ctx.get("sid") else { continue };
            let Some(date) = Timestamp::parse_iso8601_millis(&e.ts) else { continue };
            if cutoff.is_some_and(|c| date >= c) {
                continue;
            }
            if MSG_TRANSCRIBED.contains(&e.msg.as_str()) {
                audio.insert(sid.clone(), ctx.get("audio_s").and_then(|s| swift_double_parse(s)).unwrap_or(0.0));
            } else if MSG_INSERTED.contains(&e.msg.as_str()) {
                if let Some(car) = ctx.get("car").and_then(|s| swift_double_parse(s)) {
                    st.words += (car / chars_per_word).round() as i64;
                    st.seconds += audio.get(sid).copied().unwrap_or(0.0);
                    st.dictations += 1;
                    if st.since.is_none_or(|s| date < s) {
                        st.since = Some(date);
                    }
                }
            }
        }
        st
    }

    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("words".into(), Value::from(self.words));
        m.insert("seconds".into(), json::f64_value(self.seconds));
        m.insert("dictations".into(), Value::from(self.dictations));
        if let Some(s) = self.since {
            m.insert("since".into(), json::date_value(s));
        }
        Value::Object(m)
    }

    /// `stats.json` as the Swift app writes it.
    pub fn to_json_string(&self) -> String {
        json::to_string(&self.to_json(), JsonStyle::PRETTY)
    }

    /// Strict, like Swift's synthesized decoding: `words`, `seconds`, `dictations` required.
    pub fn from_json(v: &Value) -> Option<LifetimeStats> {
        let m = v.as_object()?;
        Some(LifetimeStats {
            words: json::get_int(m, "words")?,
            seconds: json::get_f64(m, "seconds")?,
            dictations: json::get_int(m, "dictations")?,
            since: json::opt(m, "since", |v| v.as_str().and_then(Timestamp::parse_iso8601)).ok()?,
        })
    }

    pub fn decode(data: &[u8]) -> Option<LifetimeStats> {
        serde_json::from_slice::<Value>(data).ok().as_ref().and_then(LifetimeStats::from_json)
    }
}

/// `Double(String)`: decimal, hexadecimal (`0x10`), `inf`, `nan`; no surrounding spaces.
fn swift_double_parse(s: &str) -> Option<f64> {
    let (neg, body) = match s.strip_prefix('-') {
        Some(b) => (true, b),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    if let Some(hex) = body.strip_prefix("0x").or_else(|| body.strip_prefix("0X")) {
        let v = i64::from_str_radix(hex, 16).ok()? as f64;
        return Some(if neg { -v } else { v });
    }
    if s.trim() != s || s.contains('_') {
        return None;
    }
    s.parse::<f64>().ok()
}
