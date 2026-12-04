//! The daily review, as logic: what it keeps, how it reads Claude's reply and what it decides (Swift `Review`).
//! The model proposes; the code decides. The call to Claude and the published state belong to the engine.

use std::collections::HashSet;

use serde_json::{Map, Value};
use uuid::Uuid;

use crate::date::Timestamp;
use crate::history::HistoryEntry;
use crate::json::{self, JsonStyle};
use crate::learner;
use crate::re;
use crate::settings::Settings;
use crate::unicode as u;

/// One suggestion of the review (`revue.json` → `items[]`). Values of `kind`, `confidence` and `status` are the
/// French strings of the file: "mot" or "correction"; "haute", "moyenne"; "appliquée", "proposée", "refusée",
/// "annulée".
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub id: Uuid,
    pub kind: String,
    pub from: Option<String>,
    pub to: String,
    pub reason: String,
    pub example: Option<String>,
    pub confidence: String,
    pub status: String,
    pub date: Timestamp,
}

impl Suggestion {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("id".into(), Value::String(json::uuid_string(&self.id)));
        m.insert("kind".into(), Value::String(self.kind.clone()));
        if let Some(f) = &self.from {
            m.insert("from".into(), Value::String(f.clone()));
        }
        m.insert("to".into(), Value::String(self.to.clone()));
        m.insert("reason".into(), Value::String(self.reason.clone()));
        if let Some(e) = &self.example {
            m.insert("example".into(), Value::String(e.clone()));
        }
        m.insert("confidence".into(), Value::String(self.confidence.clone()));
        m.insert("status".into(), Value::String(self.status.clone()));
        m.insert("date".into(), json::date_value(self.date));
        Value::Object(m)
    }

    /// Strict, like Swift's synthesized decoding.
    pub fn from_json(v: &Value) -> Option<Suggestion> {
        let m = v.as_object()?;
        let s = |v: &Value| v.as_str().map(str::to_string);
        Some(Suggestion {
            id: json::get_uuid(m, "id")?,
            kind: json::get_str(m, "kind")?,
            from: json::opt(m, "from", s).ok()?,
            to: json::get_str(m, "to")?,
            reason: json::get_str(m, "reason")?,
            example: json::opt(m, "example", s).ok()?,
            confidence: json::get_str(m, "confidence")?,
            status: json::get_str(m, "status")?,
            date: json::get_date(m, "date")?,
        })
    }
}

/// `revue.json`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct State {
    pub last_run: Option<Timestamp>,
    pub last_summary: Option<String>,
    pub items: Vec<Suggestion>,
}

impl State {
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        if let Some(t) = self.last_run {
            m.insert("lastRun".into(), json::date_value(t));
        }
        if let Some(s) = &self.last_summary {
            m.insert("lastSummary".into(), Value::String(s.clone()));
        }
        m.insert("items".into(), Value::Array(self.items.iter().map(Suggestion::to_json).collect()));
        Value::Object(m)
    }

    /// `revue.json` (pretty; the Swift app did not sort its keys, this writes them sorted).
    pub fn to_json_string(&self) -> String {
        json::to_string(&self.to_json(), JsonStyle::PRETTY)
    }

    /// Strict, like Swift's synthesized decoding: `items` is required, every item must be readable.
    pub fn from_json(v: &Value) -> Option<State> {
        let m = v.as_object()?;
        Some(State {
            last_run: json::opt(m, "lastRun", |v| v.as_str().and_then(Timestamp::parse_iso8601)).ok()?,
            last_summary: json::opt(m, "lastSummary", |v| v.as_str().map(str::to_string)).ok()?,
            items: m.get("items")?.as_array()?.iter().map(Suggestion::from_json).collect::<Option<Vec<_>>>()?,
        })
    }

    pub fn decode(data: &[u8]) -> Option<State> {
        serde_json::from_slice::<Value>(data).ok().as_ref().and_then(State::from_json)
    }
}

/// A word proposed by the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedWord {
    pub word: String,
    pub reason: String,
    pub example: String,
    pub confidence: String,
}

/// A correction proposed by the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedFix {
    pub from: String,
    pub to: String,
    pub reason: String,
    pub example: String,
    pub confidence: String,
}

/// What the model's reply proposes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Parsed {
    pub words: Vec<ParsedWord>,
    pub fixes: Vec<ParsedFix>,
}

/// The most the review applies by itself at once.
const MAX_AUTO: usize = 8;

/// Reads the model's reply: the JSON between `<json>` and `</json>` (or the whole reply).
pub fn parse(reply: &str) -> Option<Parsed> {
    let mut body = reply;
    if let Some(a) = reply.find("<json>") {
        let after = a + "<json>".len();
        if let Some(b) = reply[after..].find("</json>") {
            body = &reply[after..after + b];
        }
    }
    let v: Value = serde_json::from_str(u::trim_whitespaces_and_newlines(body)).ok()?;
    let obj = v.as_object()?;
    // `as? [[String: Any]]`: the list is read only if every element is an object.
    let objects = |key: &str| -> Vec<&Map<String, Value>> {
        obj.get(key)
            .and_then(Value::as_array)
            .and_then(|a| a.iter().map(Value::as_object).collect::<Option<Vec<_>>>())
            .unwrap_or_default()
    };
    let s = |m: &Map<String, Value>, k: &str| m.get(k).and_then(Value::as_str).map(str::to_string);
    let mut p = Parsed::default();
    for w in objects("mots") {
        let Some(word) = s(w, "mot") else { continue };
        p.words.push(ParsedWord {
            word,
            reason: s(w, "raison").unwrap_or_default(),
            example: s(w, "exemple").unwrap_or_default(),
            confidence: s(w, "confiance").unwrap_or_else(|| "moyenne".into()),
        });
    }
    for f in objects("corrections") {
        let (Some(from), Some(to)) = (s(f, "entendu"), s(f, "ecrit")) else { continue };
        p.fixes.push(ParsedFix {
            from,
            to,
            reason: s(f, "raison").unwrap_or_default(),
            example: s(f, "exemple").unwrap_or_default(),
            confidence: s(f, "confiance").unwrap_or_else(|| "moyenne".into()),
        });
    }
    Some(p)
}

fn occurrences(term: &str, corpus: &[&str]) -> usize {
    let pattern = format!(r"(?<![\p{{L}}\p{{N}}]){}(?![\p{{L}}\p{{N}}])", re::escape(term));
    let Some(r) = re::cached(&pattern, true) else { return 0 };
    corpus.iter().map(|t| re::find_all(&r, t).len()).sum()
}

fn looks_proper(s: &str) -> bool {
    u::graphemes(s).any(|g| u::is_uppercase(g) || u::is_number(g))
}

/// Guards of the review: what applies by itself, what waits for a click, what is thrown away.
/// `rejected` holds "from→to" (lower case) of refused corrections and "→word" of refused words.
pub fn decide(p: &Parsed, history: &[HistoryEntry], settings: &Settings, rejected: &HashSet<String>) -> Vec<Suggestion> {
    let raws: Vec<&str> = history.iter().map(|e| e.raw.as_str()).collect();
    let texts: Vec<&str> = history.iter().flat_map(|e| [e.raw.as_str(), e.text.as_str()]).collect();
    let vocab: HashSet<String> = settings.vocabulary.iter().map(|w| u::lowercased(w)).collect();
    let known: HashSet<String> = settings.fixes.iter().map(|f| u::lowercased(&f.from)).collect();
    let mut out: Vec<Suggestion> = vec![];
    let mut auto = 0;
    let now = Timestamp::now();

    for f in &p.fixes {
        let from = u::trim_whitespaces(&f.from);
        let to = u::trim_whitespaces(&f.to);
        if u::count(from) < 2
            || u::count(to) < 2
            || u::lowercased(from) == u::lowercased(to)
            || known.contains(&u::lowercased(from))
            || rejected.contains(&u::lowercased(&format!("{from}→{to}")))
        {
            continue;
        }
        let seen = occurrences(from, &raws);
        if seen < 1 {
            continue; // the model must rely on a real dictation
        }
        let sure = f.confidence == "haute"
            && looks_proper(to)
            && (learner::similarity(from, to) >= 0.3 || seen >= 2)
            && auto < MAX_AUTO;
        if sure {
            auto += 1;
        }
        out.push(Suggestion {
            id: Uuid::new_v4(),
            kind: "correction".into(),
            from: Some(from.to_string()),
            to: to.to_string(),
            reason: f.reason.clone(),
            example: Some(f.example.clone()),
            confidence: f.confidence.clone(),
            status: if sure { "appliquée" } else { "proposée" }.into(),
            date: now,
        });
    }
    for w in &p.words {
        let word = u::trim_whitespaces(&w.word);
        if u::count(word) < 3
            || vocab.contains(&u::lowercased(word))
            || rejected.contains(&u::lowercased(&format!("→{word}")))
            || out.iter().any(|s| s.to == word)
        {
            continue;
        }
        if occurrences(word, &texts) < 1 {
            continue;
        }
        // A vocabulary word only steers Whisper: low risk, it applies by itself if it looks like a name.
        let sure = w.confidence == "haute" && looks_proper(word) && auto < MAX_AUTO;
        if sure {
            auto += 1;
        }
        out.push(Suggestion {
            id: Uuid::new_v4(),
            kind: "mot".into(),
            from: None,
            to: word.to_string(),
            reason: w.reason.clone(),
            example: Some(w.example.clone()),
            confidence: w.confidence.clone(),
            status: if sure { "appliquée" } else { "proposée" }.into(),
            date: now,
        });
    }
    out
}
