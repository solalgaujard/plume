//! Names written as the dictionary writes them.
//!
//! A recogniser spells a name it does not know the way it sounds: "Hormozi" comes out as "Ormozy". Two signs together
//! tell such a word: the recogniser was unsure of it, and it sounds like a word of the user's dictionary. Neither is
//! enough alone. A sure word is left as it is, whatever it sounds like.

use std::ops::Range;

use crate::unicode as u;

/// A word heard with this confidence or more is never changed.
const SURE: f32 = 0.95;

/// How far from the name the heard words may sound: a share of its length, and a number of sounds at most. The less
/// sure the recogniser, the further. Ordinary words only become a name that sounds the same.
fn tolerance(confidence: f32, ordinary: bool) -> (f32, f32) {
    match confidence {
        _ if ordinary => (0.0, 0.0),
        c if c < 0.6 => (0.3, 1.6),
        c if c < 0.85 => (0.2, 1.0),
        _ => (0.05, 0.2),
    }
}

/// Rewrites, in a text heard as `words` (each with its confidence), what sounds like a name of the `dictionary`.
/// `is_ordinary` tells the words of the language, which are rarely a name misheard.
pub fn restore(words: &[(&str, f32)], dictionary: &[String], is_ordinary: &dyn Fn(&str) -> bool) -> String {
    let (text, atoms) = lay_out(words);
    let mut found = Vec::new();
    for (start, first) in atoms.iter().enumerate().filter(|(_, atom)| atom.confidence < SURE) {
        let mut confidence = first.confidence;
        for end in start..atoms.len().min(start + 5) {
            let atom = &atoms[end];
            if atom.confidence >= SURE || (end > start && ends_a_clause(&text[atoms[end - 1].span.end..atom.span.start])) {
                break;
            }
            confidence = confidence.min(atom.confidence);
            if !in_an_address(&text, first.span.start, atom.span.end) {
                found.push(Heard { span: start..end + 1, confidence });
            }
        }
    }
    let names: Vec<(&String, Vec<Sound>)> = dictionary.iter().map(|name| (name, sound(name))).filter(|(_, sound)| sound.len() >= 3).collect();
    let mut matches: Vec<(f32, Range<usize>, &str)> = found
        .iter()
        .filter_map(|heard| {
            let span = atoms[heard.span.start].span.start..atoms[heard.span.end - 1].span.end;
            let words = &text[span.clone()];
            let (mut gap, mut name) = closest(words, heard, false, &names)?;
            // Asked last: the system takes a while to answer, and few words sound like a name.
            if atoms[heard.span.clone()].iter().all(|atom| is_ordinary(&text[atom.span.clone()])) {
                (gap, name) = closest(words, heard, true, &names)?;
            }
            Some((gap, span, name))
        })
        .collect();
    // The best likeness first; what overlaps it is dropped.
    matches.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.1.len().cmp(&a.1.len())));
    let mut kept: Vec<(Range<usize>, &str)> = Vec::new();
    for (_, span, name) in matches {
        if kept.iter().all(|(other, _)| span.end <= other.start || other.end <= span.start) {
            kept.push((span, name));
        }
    }
    kept.sort_by_key(|(span, _)| span.start);
    let mut out = String::with_capacity(text.len());
    let mut done = 0;
    for (span, name) in kept {
        out.push_str(&text[done..span.start]);
        out.push_str(name);
        done = span.end;
    }
    out.push_str(&text[done..]);
    out
}

/// What lies between two words when a name cannot run over it: a comma, a full stop…, then a space.
fn ends_a_clause(between: &str) -> bool {
    between.contains(' ') && !between.trim().is_empty()
}

/// Whether the words are a piece of "camille@example.com" or "example.com/page".
fn in_an_address(text: &str, start: usize, end: usize) -> bool {
    let joins = |c: Option<char>| c.is_some_and(|c| ".@/_".contains(c));
    let mut after = text[end..].chars();
    let mut before = text[..start].chars().rev();
    (joins(after.next()) && after.next().is_some_and(char::is_alphanumeric)) || (joins(before.next()) && before.next().is_some_and(char::is_alphanumeric))
}

/// A few words in a row (a range of atoms), as sure as the least sure of them.
struct Heard {
    span: Range<usize>,
    confidence: f32,
}

/// The name that sounds the closest to `text`, if one is close enough.
fn closest<'a>(text: &str, heard: &Heard, ordinary: bool, names: &[(&'a String, Vec<Sound>)]) -> Option<(f32, &'a str)> {
    let (share, most) = tolerance(heard.confidence, ordinary);
    let heard_sound = sound(text);
    names
        .iter()
        .filter(|(name, _)| heard.span.len() <= name.split_whitespace().count() + 1)
        .filter_map(|(name, name_sound)| {
            let longest = heard_sound.len().max(name_sound.len()) as f32;
            let gap = distance(&heard_sound, name_sound);
            // Too many ordinary words come close to a short name.
            let most = if name_sound.len() < 5 { most.min(0.25) } else { most };
            (gap <= (share * longest).min(most)).then_some((gap / longest, name.as_str()))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
}

/// A run of letters and digits: "l'Oftanza," holds two, "l" and "Oftanza".
struct Atom {
    span: Range<usize>,
    confidence: f32,
}

fn lay_out(words: &[(&str, f32)]) -> (String, Vec<Atom>) {
    let mut text = String::new();
    let mut atoms = Vec::new();
    for (word, confidence) in words {
        if !text.is_empty() {
            text.push(' ');
        }
        let base = text.len();
        text.push_str(word);
        let mut start = None;
        for (i, c) in word.char_indices().chain([(word.len(), ' ')]) {
            match (c.is_alphanumeric(), start) {
                (true, None) => start = Some(i),
                (false, Some(from)) => {
                    atoms.push(Atom { span: base + from..base + i, confidence: *confidence });
                    start = None;
                }
                _ => {}
            }
        }
    }
    (text, atoms)
}

// ── Sounds ───────────────────────────────────────────────────────────────────────────────────────────────────────

/// A sound, coarse on purpose: what a French or an English ear confuses is close or equal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sound {
    Vowel(char),
    Consonant(char),
}

/// How a text sounds, read with the spelling rules French and English share most.
fn sound(text: &str) -> Vec<Sound> {
    let mut out = Vec::new();
    for word in text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        sound_word(word, &mut out);
    }
    out.dedup();
    out
}

fn sound_word(word: &str, out: &mut Vec<Sound>) {
    use Sound::{Consonant as C, Vowel as V};
    // An accent on an "e" says how it sounds; the others say nothing here.
    let letters: Vec<char> = word
        .to_lowercase()
        .chars()
        .flat_map(|c| match c {
            'é' | 'è' | 'ê' | 'ë' => vec!['é'],
            'ç' => vec!['ç'],
            'œ' => vec!['e'],
            other => u::fold_diacritics(&other.to_string()).chars().collect(),
        })
        .collect();
    let is_vowel = |c: Option<&char>| c.is_some_and(|c| "aeiouyé".contains(*c));
    let soft = |c: Option<&char>| c.is_some_and(|c| "eiyé".contains(*c));
    let mut i = 0;
    while i < letters.len() {
        let rest: String = letters[i..].iter().take(4).collect();
        let at = |n: usize| letters.get(i + n);
        let before = i.checked_sub(1).and_then(|p| letters.get(p));
        let starts = |s: &str| rest.starts_with(s);
        let ends = |s: &str| rest == s;
        // A vowel, then n or m, then anything but a vowel or another n or m: one nasal sound.
        let nasal = |vowels: usize| at(vowels).is_some_and(|c| "nm".contains(*c)) && !is_vowel(at(vowels + 1)) && !at(vowels + 1).is_some_and(|c| "nm".contains(*c));
        let (sounds, taken): (&[Sound], usize) = if (starts("ai") || starts("ei")) && nasal(2) {
            (&[V('ĩ')], 3)
        } else if (starts("i") || starts("y") || starts("u")) && nasal(1) && !starts("um") {
            (&[V('ĩ')], 2)
        } else if (starts("a") || starts("e")) && nasal(1) {
            (&[V('ã')], 2)
        } else if starts("o") && nasal(1) {
            (&[V('õ')], 2)
        } else if starts("eau") {
            (&[V('o')], 3)
        } else if starts("au") {
            (&[V('o')], 2)
        } else if starts("ou") || starts("oo") {
            (&[V('w')], 2)
        } else if starts("oi") {
            (&[V('w'), V('a')], 2)
        } else if ["ai", "ei", "ay", "ey"].into_iter().any(starts) || (i > 0 && ["er", "et", "ez", "ee"].into_iter().any(ends)) {
            (&[V('é')], 2)
        } else if i > 1 && (ends("e") || ends("es")) {
            (&[], 2)
        } else if starts("tch") || starts("sch") {
            (&[C('ʃ')], 3)
        } else if starts("ch") || starts("sh") {
            (&[C('ʃ')], 2)
        } else if starts("ph") {
            (&[C('f')], 2)
        } else if starts("ck") || starts("qu") || starts("cc") {
            (&[C('k')], 2)
        } else if starts("dg") || starts("dj") {
            (&[C('ʒ')], 2)
        } else if starts("gu") && soft(at(2)) {
            (&[C('g')], 2)
        } else if starts("sc") && soft(at(2)) {
            (&[C('s')], 2)
        } else if i > 1 && letters.len() - i == 1 && "stdxzp".contains(letters[i]) {
            (&[], 1)
        } else {
            (
                match letters[i] {
                    'h' => &[],
                    'é' => &[V('é')],
                    'e' => &[V('e')],
                    'a' => &[V('a')],
                    'i' | 'y' => &[V('i')],
                    'o' => &[V('o')],
                    'u' => &[V('u')],
                    'c' if soft(at(1)) => &[C('s')],
                    'c' | 'k' | 'q' => &[C('k')],
                    'ç' => &[C('s')],
                    's' if is_vowel(before) && is_vowel(at(1)) => &[C('z')],
                    's' => &[C('s')],
                    'x' => &[C('k'), C('s')],
                    'g' if soft(at(1)) => &[C('ʒ')],
                    'j' => &[C('ʒ')],
                    'b' => &[C('b')],
                    'd' => &[C('d')],
                    'f' => &[C('f')],
                    'g' => &[C('g')],
                    'l' => &[C('l')],
                    'm' => &[C('m')],
                    'n' => &[C('n')],
                    'p' => &[C('p')],
                    'r' => &[C('r')],
                    't' => &[C('t')],
                    'v' => &[C('v')],
                    'w' => &[C('w')],
                    'z' => &[C('z')],
                    '0' => &[C('0')],
                    '1' => &[C('1')],
                    '2' => &[C('2')],
                    '3' => &[C('3')],
                    '4' => &[C('4')],
                    '5' => &[C('5')],
                    '6' => &[C('6')],
                    '7' => &[C('7')],
                    '8' => &[C('8')],
                    '9' => &[C('9')],
                    _ => &[],
                },
                1,
            )
        };
        out.extend_from_slice(sounds);
        i += taken;
    }
}

/// Edit distance between two sequences of sounds, where close sounds cost little.
fn distance(a: &[Sound], b: &[Sound]) -> f32 {
    let mut previous: Vec<f32> = b.iter().scan(0.0, |sum, s| { let at = *sum; *sum += weight(*s); Some(at) }).collect();
    previous.push(b.iter().map(|s| weight(*s)).sum());
    for x in a {
        let mut row = vec![previous[0] + weight(*x)];
        for (j, y) in b.iter().enumerate() {
            row.push((previous[j] + swap(*x, *y)).min(previous[j + 1] + weight(*x)).min(row[j] + weight(*y)));
        }
        previous = row;
    }
    previous[b.len()]
}

/// Cost of a sound that is missing or in excess.
fn weight(s: Sound) -> f32 {
    match s {
        Sound::Vowel('e') => 0.3,
        Sound::Vowel(_) => 0.8,
        Sound::Consonant(_) => 1.0,
    }
}

/// Cost of one sound taken for another.
fn swap(a: Sound, b: Sound) -> f32 {
    const CLOSE: &[(&str, f32)] = &[
        ("eé", 0.2), ("éi", 0.5), ("oõ", 0.4), ("aã", 0.4), ("iĩ", 0.4), ("éĩ", 0.4), ("ãõ", 0.4), ("ow", 0.5), ("uw", 0.5), ("ae", 0.5), ("oe", 0.5), ("ue", 0.4), ("iu", 0.5),
        ("pb", 0.4), ("td", 0.4), ("kg", 0.4), ("fv", 0.4), ("sz", 0.2), ("ʃʒ", 0.4), ("mn", 0.5), ("sʃ", 0.6), ("vw", 0.3), ("lr", 0.8),
    ];
    match (a, b) {
        _ if a == b => 0.0,
        (Sound::Vowel(x), Sound::Vowel(y)) => CLOSE.iter().find(|(pair, _)| pair.contains(x) && pair.contains(y)).map_or(0.8, |(_, cost)| *cost),
        (Sound::Consonant(x), Sound::Consonant(y)) => CLOSE.iter().find(|(pair, _)| pair.contains(x) && pair.contains(y)).map_or(1.0, |(_, cost)| *cost),
        _ => 1.2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dictionary() -> Vec<String> {
        ["Hormozi", "Lauren Tan", "Matt Pocock", "PostHog", "Klaviyo", "Wispr Flow", "Lufthansa", "Haloscan", "Opus"].map(String::from).to_vec()
    }

    #[test]
    fn a_name_misheard_is_written_as_in_the_dictionary() {
        for (heard, written) in [("Ormozy", "Hormozi"), ("Hermozie", "Hormozi"), ("Laurentan", "Lauren Tan"), ("Matpocock", "Matt Pocock"), ("Clavio", "Klaviyo"), ("Aloscan", "Haloscan")] {
            assert_eq!(restore(&[(heard, 0.5)], &dictionary(), &|_| false), written, "{heard}");
        }
    }

    #[test]
    fn what_surrounds_a_name_is_kept() {
        let heard = [("chez", 0.99), ("Ormozy,", 0.4), ("et", 0.6), ("d'Ormozy.", 0.5), ("Voilà", 1.0)];
        assert_eq!(restore(&heard, &dictionary(), &|w| w == "et"), "chez Hormozi, et d'Hormozi. Voilà");
        assert_eq!(restore(&[("ormozi@example.com", 0.5)], &dictionary(), &|_| false), "ormozi@example.com");
    }

    #[test]
    fn an_ordinary_word_only_becomes_a_name_that_sounds_the_same() {
        assert_eq!(restore(&[("opuces", 0.5)], &dictionary(), &|_| true), "opuces");
        assert_eq!(restore(&[("poste", 0.3), ("ogre", 0.3)], &dictionary(), &|_| true), "poste ogre");
    }

    #[test]
    fn a_sure_word_is_left_alone() {
        assert_eq!(restore(&[("Ormozy", 0.97)], &dictionary(), &|_| false), "Ormozy");
    }
}
