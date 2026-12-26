//! Guards: the AI's text must stay the same dictation. Otherwise the text without AI is kept (Swift `Guard`).

use std::collections::HashSet;

use crate::lang::Lang;
use crate::text_rules;
use crate::unicode as u;

const OPENERS: &[&str] = &[
    "voici", "bien sûr", "bien sur", "certainement", "absolument", "here is", "here's", "sure",
    "je suis désolé", "désolé", "en tant que", "d'accord, voici", "pour répondre",
    // English (Plume 2)
    "certainly", "of course", "i'm sorry", "as an ai",
];

/// Comments on the correction itself: the model talks instead of correcting.
const META: &[&str] = &[
    "version corrigée", "texte corrigé", "j'ai retiré", "j'ai corrigé", "j'ai supprimé", "j'ai reformulé",
    "je peux adapter", "n'hésite pas à me", "voici une version",
    // English (Plume 2)
    "corrected version", "corrected text", "i removed", "i corrected", "i've corrected", "i rephrased",
    "feel free to", "here is a version",
];

/// Why the AI's text was refused.
#[derive(Debug, Clone, PartialEq)]
pub enum Rejection {
    EmptyReply,
    CodeInsteadOfText,
    SnippetLost,
    /// The model answered the text (it starts with this opener).
    ModelReplied(String),
    /// The model commented on its correction.
    ModelComment(String),
    TooShort,
    /// Length ratio, in percent (truncated, as Swift's `Int(ratio * 100)`).
    TooLong(i64),
    /// Share of new words, in percent (truncated).
    TooManyNewWords(i64),
}

impl Rejection {
    /// The reason, as the history notes it (« écartée (raison) »).
    pub fn message(&self, lang: Lang) -> String {
        match (self, lang) {
            (Rejection::EmptyReply, Lang::Fr) => "réponse vide".into(),
            (Rejection::EmptyReply, Lang::En) => "empty reply".into(),
            (Rejection::CodeInsteadOfText, Lang::Fr) => "du code au lieu du texte".into(),
            (Rejection::CodeInsteadOfText, Lang::En) => "code instead of text".into(),
            (Rejection::SnippetLost, Lang::Fr) => "raccourci vocal perdu".into(),
            (Rejection::SnippetLost, Lang::En) => "voice shortcut lost".into(),
            (Rejection::ModelReplied(o), Lang::Fr) => format!("le modèle a répondu (« {o}… »)"),
            (Rejection::ModelReplied(o), Lang::En) => format!("the model replied (“{o}…”)"),
            (Rejection::ModelComment(m), Lang::Fr) => format!("commentaire du modèle (« {m} »)"),
            (Rejection::ModelComment(m), Lang::En) => format!("comment from the model (“{m}”)"),
            (Rejection::TooShort, Lang::Fr) => "texte raccourci de moitié".into(),
            (Rejection::TooShort, Lang::En) => "text cut by half".into(),
            (Rejection::TooLong(p), Lang::Fr) => format!("texte rallongé ({p} %)"),
            (Rejection::TooLong(p), Lang::En) => format!("text lengthened ({p}%)"),
            (Rejection::TooManyNewWords(p), Lang::Fr) => format!("trop de mots nouveaux ({p} %)"),
            (Rejection::TooManyNewWords(p), Lang::En) => format!("too many new words ({p}%)"),
        }
    }
}

/// `None` = accepted; otherwise why it is refused.
/// `loose`: the "more professional" tone, which rephrases; `strong`: a capable model (Claude), wider bounds still.
pub fn check(out: &str, original: &str, placeholders: &[String], loose: bool, strong: bool) -> Option<Rejection> {
    if out.is_empty() {
        return Some(Rejection::EmptyReply);
    }
    if out.contains("```") && !original.contains("```") {
        return Some(Rejection::CodeInsteadOfText);
    }
    for p in placeholders {
        if out.matches(p.as_str()).count() != 1 {
            return Some(Rejection::SnippetLost);
        }
    }
    let low = u::lowercased(out);
    let orig_low = u::lowercased(original);
    for o in OPENERS {
        if low.starts_with(o) && !orig_low.starts_with(o) {
            return Some(Rejection::ModelReplied((*o).to_string()));
        }
    }
    for m in META {
        if low.contains(m) && !orig_low.contains(m) {
            return Some(Rejection::ModelComment((*m).to_string()));
        }
    }
    let in_w = text_rules::words(original);
    let out_w = text_rules::words(out);
    if in_w.len() >= 6 {
        let ratio = out_w.len() as f64 / in_w.len() as f64;
        let (lo, hi) = if loose { (0.4, if strong { 2.2 } else { 1.6 }) } else { (0.5, 1.3) };
        if ratio < lo {
            return Some(Rejection::TooShort);
        }
        if ratio > hi {
            return Some(Rejection::TooLong((ratio * 100.0) as i64));
        }
    }
    // New words: a correction changes a few, a reply invents many.
    let in_set: HashSet<&String> = in_w.iter().collect();
    let long: Vec<&String> = out_w.iter().filter(|w| u::count(w) >= 4).collect();
    if long.len() >= 4 {
        let novel = long.iter().filter(|w| !in_set.contains(*w)).count() as f64 / long.len() as f64;
        let limit = if loose { if strong { 0.8 } else { 0.5 } } else { 0.25 };
        if novel > limit {
            return Some(Rejection::TooManyNewWords((novel * 100.0) as i64));
        }
    }
    None
}
