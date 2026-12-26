//! The daily review of the dictionary, as logic. The model proposes, this code decides: what is certain and seen in a
//! real dictation applies by itself, the rest waits for a click.

use std::collections::HashSet;

use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::history::HistoryEntry;
use crate::learner::{is_name_like, similarity};
use crate::re;
use crate::settings::Settings;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Status {
    #[serde(rename = "appliquée")]
    Applied,
    #[serde(rename = "proposée")]
    Proposed,
    #[serde(rename = "refusée")]
    Refused,
    #[serde(rename = "annulée")]
    Undone,
}

/// A word to know (`from` is empty) or a correction.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Suggestion {
    pub id: Uuid,
    /// "mot" or "correction".
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    pub to: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub example: Option<String>,
    /// "haute" or "moyenne".
    pub confidence: String,
    pub status: Status,
    pub date: DateTime<Utc>,
}

impl Suggestion {
    /// What tells it from another, to remember a refusal.
    fn key(from: &str, to: &str) -> String {
        format!("{from}→{to}").to_lowercase()
    }
}

/// `revue.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_summary: Option<String>,
    /// Most recent first.
    pub items: Vec<Suggestion>,
}

/// What the model answers. The keys are those the prompt asks for.
#[derive(Debug, Default, PartialEq)]
pub struct Proposals {
    words: Vec<Word>,
    fixes: Vec<Fix>,
}

#[derive(Debug, PartialEq, Deserialize)]
struct Word {
    mot: String,
    #[serde(default)]
    raison: String,
    #[serde(default)]
    exemple: String,
    #[serde(default)]
    confiance: String,
}

#[derive(Debug, PartialEq, Deserialize)]
struct Fix {
    entendu: String,
    ecrit: String,
    #[serde(default)]
    raison: String,
    #[serde(default)]
    exemple: String,
    #[serde(default)]
    confiance: String,
}

/// Reads the JSON between `<json>` and `</json>`, or the whole reply. An item that cannot be read is left out.
pub fn parse(reply: &str) -> Option<Proposals> {
    let body = reply.split_once("<json>").map_or(reply, |(_, rest)| rest.split_once("</json>").map_or(rest, |(body, _)| body));
    let reply: Value = serde_json::from_str(body.trim()).ok()?;
    fn list<T: DeserializeOwned>(items: &Value) -> Vec<T> {
        items.as_array().into_iter().flatten().filter_map(|item| serde_json::from_value(item.clone()).ok()).collect()
    }
    reply.is_object().then(|| Proposals { words: list(&reply["mots"]), fixes: list(&reply["corrections"]) })
}

/// The most the review applies by itself at once.
const MAX_APPLIED: usize = 8;

/// `past`: the suggestions of earlier reviews; one that was refused or undone does not come back.
pub fn decide(proposals: &Proposals, history: &[HistoryEntry], settings: &Settings, past: &[Suggestion]) -> Vec<Suggestion> {
    let refused: HashSet<String> = past
        .iter()
        .filter(|s| matches!(s.status, Status::Refused | Status::Undone))
        .map(|s| Suggestion::key(s.from.as_deref().unwrap_or_default(), &s.to))
        .collect();
    let mut applied = 0;
    let mut decided: Vec<Suggestion> = Vec::new();
    let mut keep = |kind: &str, from: Option<&str>, to: &str, reason: &str, example: &str, confidence: &str, certain: bool| {
        let certain = certain && confidence == "haute" && is_name_like(to) && applied < MAX_APPLIED;
        applied += usize::from(certain);
        decided.push(Suggestion {
            id: Uuid::new_v4(),
            kind: kind.into(),
            from: from.map(str::to_string),
            to: to.into(),
            reason: reason.into(),
            example: Some(example.into()),
            confidence: if confidence == "haute" { "haute" } else { "moyenne" }.into(),
            status: if certain { Status::Applied } else { Status::Proposed },
            date: Utc::now(),
        });
    };
    for fix in &proposals.fixes {
        let (from, to) = (fix.entendu.trim(), fix.ecrit.trim());
        let known = settings.fixes.iter().any(|f| f.from.to_lowercase() == from.to_lowercase());
        let seen: usize = history.iter().map(|entry| re::count_word(from, &entry.raw)).sum();
        let same = from.to_lowercase() == to.to_lowercase();
        if from.chars().count() < 2 || to.chars().count() < 2 || same || known || seen == 0 || refused.contains(&Suggestion::key(from, to)) {
            continue;
        }
        keep("correction", Some(from), to, &fix.raison, &fix.exemple, &fix.confiance, similarity(from, to) >= 0.3 || seen >= 2);
    }
    let corrected: Vec<&str> = proposals.fixes.iter().map(|fix| fix.ecrit.trim()).collect();
    for word in &proposals.words {
        let name = word.mot.trim();
        let known = settings.vocabulary.iter().any(|w| w.to_lowercase() == name.to_lowercase()) || corrected.contains(&name);
        let seen = history.iter().any(|entry| re::count_word(name, &entry.raw) + re::count_word(name, &entry.text) > 0);
        if name.chars().count() >= 3 && !known && seen && !refused.contains(&Suggestion::key("", name)) {
            keep("mot", None, name, &word.raison, &word.exemple, &word.confiance, true);
        }
    }
    decided
}
