//! Local, instant rules applied to every dictation, with or without AI (Swift `TextRules`).

use std::collections::BTreeMap;
use std::sync::LazyLock;

use fancy_regex::Regex;

use crate::re::{self, S};
use crate::settings::{Snippet, WordFix};
use crate::unicode as u;

/// Sentences Whisper invents on silence or noise (video subtitles).
static HALLUCINATIONS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"sous-titr(?:es|age|é)[^\n]{0,80}(?:amara|radio-canada|st' ?501|soci[ée]t[ée]|communaut[ée])[^\n]*",
        r"merci d'avoir regard[ée] (?:cette|la) vid[ée]o[ .!]*",
        r"thanks? (?:you )?for watching[ .!]*",
        r"abonnez-vous[^.\n]{0,40}cha[iî]ne[ .!]*",
        // English (Plume 2): "Subtitles by the Amara.org community".
        r"subtitles by[^\n]{0,40}amara\.org[^\n]*",
    ]
    .iter()
    .map(|p| re::build(p, true).expect("valid pattern"))
    .collect()
});

static FILLER: LazyLock<Regex> = LazyLock::new(|| {
    // `uhm` is new in Plume 2 (English); `ehm`: how Whisper writes a hesitation in the middle of a pause.
    re::build(
        &format!(r"(?<![\p{{L}}\p{{N}}])(?:euh+m?|heu+|euhm|ehm+|hum+|hmm+|uh+m?|um+|erm)(?![\p{{L}}\p{{N}}])[,.…]*[{S}]*"),
        true,
    )
    .expect("valid pattern")
});

static SPOKEN: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    [
        (r"[ \t]*\bnouveau paragraphe\b[.,:]?[ \t]*", "\n\n"),
        (r"[ \t]*\bnew paragraph\b[.,:]?[ \t]*", "\n\n"),
        (r"[ \t]*\b(?:à|a) la ligne\b(?![ \t]*\d)[.,:]?[ \t]*", "\n"),
        (r"[ \t]*\bnouvelle ligne\b(?![ \t]*\d)[.,:]?[ \t]*", "\n"),
        (r"[ \t]*\bnew line\b(?![ \t]*\d)[.,:]?[ \t]*", "\n"),
    ]
    .iter()
    .map(|(p, r)| (re::build(p, true).expect("valid pattern"), *r))
    .collect()
});

/// `removeHallucinations`.
pub fn remove_hallucinations(text: &str) -> String {
    let mut t = text.to_string();
    for re in HALLUCINATIONS.iter() {
        t = re::replace_literal(re, &t, "");
    }
    t
}

/// Hesitations: Whisper removes most of them, this finishes the job.
pub fn remove_fillers(text: &str) -> String {
    let matches = re::find_all(&FILLER, text);
    if matches.is_empty() {
        return text.to_string();
    }
    capitalize_sentences(&tidy(&re::replace_literal(&FILLER, text, "")))
}

/// Applies the dictionary's corrections: whole words, any case, spaces or hyphens between words.
pub fn apply_fixes(text: &str, fixes: &[WordFix]) -> String {
    let mut t = text.to_string();
    for f in fixes {
        let from = u::trim_whitespaces(&f.from);
        if from.is_empty() {
            continue;
        }
        let words: Vec<String> = from.split([' ', '-']).filter(|w| !w.is_empty()).map(re::escape).collect();
        let pattern = format!(r"(?<![\p{{L}}\p{{N}}]){}(?![\p{{L}}\p{{N}}])", words.join(&format!(r"[{S}\-]+")));
        let Some(re) = re::cached(&pattern, true) else { continue };
        t = re::replace_literal(&re, &t, &f.to);
    }
    t
}

/// Spoken commands: « à la ligne », « nouveau paragraphe », "new line", "new paragraph".
pub fn apply_spoken_commands(text: &str) -> String {
    let mut t = text.to_string();
    for (re, rep) in SPOKEN.iter() {
        t = re::replace_literal(re, &t, rep);
    }
    capitalize_sentences(&t)
}

// ── Voice shortcuts ──────────────────────────────────────────────────────────────────────────────────────────

/// Replaces each trigger with a marker ⟦n⟧ the AI must leave alone; returns the table of markers.
pub fn mask_snippets(text: &str, snippets: &[Snippet]) -> (String, BTreeMap<String, String>) {
    let mut t = text.to_string();
    let mut map = BTreeMap::new();
    for s in snippets {
        if u::trim_whitespaces(&s.trigger).is_empty() {
            continue;
        }
        let lowered = u::lowercased(&s.trigger);
        let words: Vec<String> = lowered.split(' ').filter(|w| !w.is_empty()).map(fold_pattern).collect();
        let pattern = format!(
            r"(?<![\p{{L}}\p{{N}}]){}(?![\p{{L}}\p{{N}}])[.!]?",
            words.join(&format!(r"[{S},.;:'’\-]+"))
        );
        let Some(re) = re::cached(&pattern, true) else { continue };
        while let Some((start, end)) = re::first(&re, &t) {
            let key = format!("⟦{}⟧", map.len() + 1);
            map.insert(key.clone(), s.text.clone());
            t.replace_range(start..end, &key);
        }
    }
    (t, map)
}

pub fn unmask_snippets(text: &str, map: &BTreeMap<String, String>) -> String {
    let mut t = text.to_string();
    for (k, v) in map {
        t = t.replace(k.as_str(), v);
    }
    t
}

/// A pattern that ignores accents: "e" also finds "é è ê ë".
fn fold_pattern(word: &str) -> String {
    let folded = u::fold_diacritics(word);
    u::graphemes(&folded)
        .map(|g| match g {
            "a" => "[aàâä]".to_string(),
            "e" => "[eéèêë]".to_string(),
            "i" => "[iîï]".to_string(),
            "o" => "[oôö]".to_string(),
            "u" => "[uùûü]".to_string(),
            "c" => "[cç]".to_string(),
            "y" => "[yÿ]".to_string(),
            other => re::escape(other),
        })
        .collect()
}

// ── Does the dictation need the AI? ──────────────────────────────────────────────────────────────────────────

/// Signs that a dictation needs the AI in the faithful tone: a self-correction, a list, tics, repeated words.
/// Without them Whisper's text is already clean: about 2 s of waiting saved.
static AI_CUES: LazyLock<Regex> = LazyLock::new(|| {
    // `scratch that`, `let me rephrase`, `or rather`: English, new in Plume 2.
    re::build(
        r"(?<![\p{L}])(non,? pardon|pardon|je veux dire|plutôt|attends|non non|je reprends|je recommence|correction|i mean|actually|sorry|wait|premièrement|deuxièmement|firstly|secondly|ben|bah|bref|scratch that|let me rephrase|or rather)(?![\p{L}])",
        true,
    )
    .expect("valid pattern")
});

static LETTER_RUN: LazyLock<Regex> = LazyLock::new(|| re::build(r"\p{L}+", false).expect("valid pattern"));
static STARTS_WITH_LETTER: LazyLock<Regex> = LazyLock::new(|| re::build(r"^\p{L}", false).expect("valid pattern"));

/// `(?<![\p{L}])(\p{L}{2,})[\s,]+\1(?![\p{L}])`, case-insensitive: a word said twice in a row.
/// `fancy-regex` compares back-references with their case, ICU without: this is the same search by hand.
/// The group can only be a whole run of letters (the look-behind and the separators that must follow it say so).
fn has_repeated_word(text: &str) -> bool {
    let is_sep = |c: char| c == ',' || matches!(c, '\t' | '\n' | '\x0C' | '\r') || is_unicode_z(c);
    for (start, end) in re::find_all(&LETTER_RUN, text) {
        let group = &text[start..end];
        if group.chars().count() < 2 {
            continue;
        }
        let after_group = &text[end..];
        let seps: usize = after_group.chars().take_while(|&c| is_sep(c)).map(char::len_utf8).sum();
        if seps == 0 {
            continue;
        }
        let rest = &after_group[seps..];
        if let Some(len) = match_backref_ci(rest, group) {
            if !STARTS_WITH_LETTER.is_match(&rest[len..]).unwrap_or(false) {
                return true;
            }
        }
    }
    false
}

fn is_unicode_z(c: char) -> bool {
    matches!(c, ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'..='\u{200A}' | '\u{2028}' | '\u{2029}' | '\u{202F}' | '\u{205F}' | '\u{3000}')
}

/// Case-insensitive backreference: `text` starts with `group`, compared character by character with simple case
/// folding (as ICU compares a back-reference under `caseInsensitive`). Returns the length matched in `text`.
fn match_backref_ci(text: &str, group: &str) -> Option<usize> {
    let mut it = text.char_indices();
    let mut end = 0;
    for g in group.chars() {
        let (i, c) = it.next()?;
        if !chars_eq_ci(g, c) {
            return None;
        }
        end = i + c.len_utf8();
    }
    Some(end)
}

fn chars_eq_ci(a: char, b: char) -> bool {
    if a == b {
        return true;
    }
    let la: Vec<char> = a.to_lowercase().collect();
    let lb: Vec<char> = b.to_lowercase().collect();
    if la == lb {
        return true;
    }
    let ua: Vec<char> = a.to_uppercase().collect();
    let ub: Vec<char> = b.to_uppercase().collect();
    ua == ub
}

/// Does the dictation need the AI clean-up in the faithful tone?
pub fn needs_ai(text: &str) -> bool {
    if re::first(&AI_CUES, text).is_some() || has_repeated_word(text) {
        return true;
    }
    words(text).len() > 90 // long: the AI splits it into paragraphs
}

// ── Lists ────────────────────────────────────────────────────────────────────────────────────────────────────

const ORDINALS: [[&str; 2]; 6] = [
    ["premièrement", "firstly"],
    ["deuxièmement", "secondly"],
    ["troisièmement", "thirdly"],
    ["quatrièmement", "fourthly"],
    ["cinquièmement", "fifthly"],
    ["sixièmement", "sixthly"],
];

static ORDINAL_RES: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    ORDINALS
        .iter()
        .map(|alts| re::build(&format!(r"(?<![\p{{L}}])({})(?![\p{{L}}])", alts.join("|")), true).expect("valid pattern"))
        .collect()
});

static SENTENCE_STOP: LazyLock<Regex> =
    LazyLock::new(|| re::build(&format!(r"[.!?][{S}]+"), false).expect("valid pattern"));

static LIST_LINE: LazyLock<Regex> =
    LazyLock::new(|| re::build(&format!(r"^(\d+\.|-)[{S}]+"), false).expect("valid pattern"));

fn clean_item(s: &str) -> String {
    let mut t = s.trim_matches(|c| " ,;:.\n\t".contains(c)).to_string();
    if u::lowercased(&t).ends_with(" et") {
        t = drop_last_graphemes(&t, 3);
    }
    if u::lowercased(&t).ends_with(" and") {
        t = drop_last_graphemes(&t, 4);
    }
    let t = t.trim_matches(|c| " ,;:".contains(c));
    u::capitalize_first(t)
}

fn drop_last_graphemes(s: &str, n: usize) -> String {
    let count = u::count(s);
    u::prefix(s, count.saturating_sub(n)).to_string()
}

/// "…three things: firstly milk, secondly eggs and thirdly bread." becomes a numbered list.
/// A fixed rule (not the AI): the result no longer depends on a draw.
pub fn format_lists(text: &str) -> String {
    let mut marks: Vec<(usize, usize)> = vec![];
    let mut from = 0;
    for re_ord in ORDINAL_RES.iter() {
        // Swift searched the range `from..<end`: the look-behind does not see before `from`.
        let Some((s, e)) = re::first(re_ord, &text[from..]) else { break };
        marks.push((from + s, from + e));
        from += e;
    }
    if marks.len() < 2 {
        return normalize_list_lines(text);
    }
    let mut intro = clean_item(&text[..marks[0].0]);
    let mut items = vec![];
    let mut tail = String::new();
    for (i, m) in marks.iter().enumerate() {
        let end = if i + 1 < marks.len() { marks[i + 1].0 } else { text.len() };
        let mut segment = &text[m.1..end];
        if i == marks.len() - 1 {
            if let Some((s, e)) = re::first(&SENTENCE_STOP, segment) {
                tail = u::trim_whitespaces_and_newlines(&segment[e..]).to_string();
                segment = &segment[..s];
            }
        }
        items.push(clean_item(segment));
    }
    if items.iter().any(String::is_empty) {
        return text.to_string();
    }
    if !intro.is_empty() && !intro.ends_with(':') {
        intro.push_str(" :");
    }
    let mut out = if intro.is_empty() { String::new() } else { intro + "\n" };
    out += &items.iter().enumerate().map(|(i, it)| format!("{}. {}", i + 1, it)).collect::<Vec<_>>().join("\n");
    if !tail.is_empty() {
        out += "\n\n";
        out += &tail;
    }
    normalize_list_lines(&out)
}

/// The same look for every list, from the rule or from the AI: capital letter, no final punctuation.
pub fn normalize_list_lines(text: &str) -> String {
    text.split('\n')
        .map(|line| {
            let Some((_, e)) = re::first(&LIST_LINE, line) else { return line.to_string() };
            let mut item = u::trim_whitespaces(&line[e..]).to_string();
            loop {
                let Some(last) = u::graphemes(&item).next_back() else { break };
                if last == "." || last == ";" || last == "," || u::is_whitespace(last) {
                    let n = item.len() - last.len();
                    item.truncate(n);
                } else {
                    break;
                }
            }
            format!("{}{}", &line[..e], u::capitalize_first(&item))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// ── Layout ───────────────────────────────────────────────────────────────────────────────────────────────────

static TIDY: LazyLock<Vec<(Regex, bool, &'static str)>> = LazyLock::new(|| {
    // (pattern, uses `$1`, literal replacement)
    let p = |s: &str| re::build(s, false).expect("valid pattern");
    vec![
        (p(r"[ \t]{2,}"), false, " "),
        (p(r"[ \t]+([,.])"), true, ""),
        (p(r"([,.])\1+"), true, ""),
        (p(&format!(r",[{S}]*([.!?])")), true, ""),
        (p(&format!(r"^[{S}]*[,.;][{S}]*")), false, ""),
        (p(r"\n[ \t]+"), false, "\n"),
        (p(r"[ \t]+\n"), false, "\n"),
        (p(r"\n{3,}"), false, "\n\n"),
    ]
});

/// Spaces, repeated punctuation, blank lines.
pub fn tidy(text: &str) -> String {
    let mut t = text.to_string();
    for (re, group, rep) in TIDY.iter() {
        t = if *group { re::replace_group1(re, &t) } else { re::replace_literal(re, &t, rep) };
    }
    u::trim_whitespaces(&t).to_string()
}

/// Capital letter at the start of the text and after the end of a sentence or a line break.
///
/// Note: Swift builds a `Character` from the upper-cased letter and crashes when it is two characters ("ß" → "SS");
/// here the letter is simply replaced by its upper case.
pub fn capitalize_sentences(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut cap_next = true;
    let mut saw_end = false; // final punctuation seen: capitalise only if a space follows (not "example.com")
    for c in u::graphemes(text) {
        if c == "\n" {
            cap_next = true;
            saw_end = false;
        } else if c == "." || c == "!" || c == "?" {
            saw_end = true;
            cap_next = false;
        } else if u::is_whitespace(c) {
            if saw_end {
                cap_next = true;
            }
            saw_end = false;
        } else if cap_next && u::is_letter(c) {
            out.push_str(&u::uppercased(c));
            cap_next = false;
            continue;
        } else if c != "-" && c != "«" && c != "\"" && c != "*" {
            cap_next = false;
            saw_end = false;
        }
        out.push_str(c);
    }
    out
}

/// Joins the chunks of a long dictation.
pub fn join_chunks<S: AsRef<str>>(parts: &[S]) -> String {
    let mut out = String::new();
    for p in parts.iter().map(|p| u::trim_whitespaces(p.as_ref())) {
        if p.is_empty() {
            continue;
        }
        if out.is_empty() || u::graphemes(&out).next_back() == Some("\n") {
            out.push_str(p);
        } else {
            out.push(' ');
            out.push_str(p);
        }
    }
    u::trim_whitespaces_and_newlines(&out).to_string()
}

/// Words of a text: lower case, without accents, split on anything that is not a letter or a number.
pub fn words(text: &str) -> Vec<String> {
    let folded = u::fold_diacritics(&u::lowercased(text));
    let mut out = vec![];
    let mut cur = String::new();
    for g in u::graphemes(&folded) {
        if u::is_letter(g) || u::is_number(g) {
            cur.push_str(g);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}
