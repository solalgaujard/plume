//! The spoken language as the settings note it: "fr", "en", "de", "auto", or several joined by "+" ("fr+en")
//! between which Plume chooses for each chunk (Swift `SpokenLanguage`).

use crate::lang::Lang;

/// The choices offered: code, French label, English label.
pub const CHOICES: &[(&str, &str, &str)] = &[
    ("fr", "Français", "French"),
    ("en", "English", "English"),
    ("de", "Deutsch", "German"),
    ("fr+en", "Français et anglais", "French and English"),
    ("fr+en+de", "Français, anglais et allemand", "French, English and German"),
    ("auto", "Détection automatique", "Automatic detection"),
];

/// Label of a setting; an unknown setting is shown as it is.
pub fn label(code: &str, lang: Lang) -> String {
    CHOICES.iter().find(|c| c.0 == code).map(|c| lang.pick(c.1, c.2).to_string()).unwrap_or_else(|| code.to_string())
}

/// The candidate languages of a setting.
pub fn candidates(setting: &str) -> Vec<String> {
    setting
        .split('+')
        .map(|s| crate::unicode::lowercased(crate::unicode::trim_whitespaces(s)))
        .filter(|s| !s.is_empty())
        .collect()
}

/// The most likely language among the candidates; the first one on a tie or if nothing was measured.
pub fn pick(candidates: &[String], scores: &std::collections::HashMap<String, f32>) -> Option<String> {
    let mut best = candidates.first()?;
    for code in &candidates[1..] {
        if scores.get(code).copied().unwrap_or(0.0) > scores.get(best).copied().unwrap_or(0.0) {
            best = code;
        }
    }
    Some(best.clone())
}

/// For an engine that cannot choose between several languages (fallback server): the first one.
pub fn single(setting: &str) -> String {
    candidates(setting).into_iter().next().unwrap_or_else(|| "auto".into())
}

/// A text written in another alphabet than the languages of the setting, all of them written in Latin letters:
/// Japanese in a French dictation. It is a voice in the room (a video, a game), or an invention of Whisper on
/// noise, never what was dictated. With automatic detection any language can be spoken: nothing is foreign.
pub fn foreign_script(text: &str, setting: &str) -> bool {
    if candidates(setting).iter().any(|code| code == "auto") {
        return false;
    }
    let (mut letters, mut foreign) = (0usize, 0usize);
    for c in text.chars().filter(|c| c.is_alphabetic()) {
        letters += 1;
        // Latin letters end with Latin Extended-B, plus the Latin Extended Additional block.
        if !(c <= '\u{024F}' || ('\u{1E00}'..='\u{1EFF}').contains(&c)) {
            foreign += 1;
        }
    }
    foreign * 2 > letters
}
