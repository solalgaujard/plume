//! Text as a person sees it: letters with their accents, counted and cut without breaking one.

use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

/// The text without its accents: "éàç" gives "eac".
pub fn fold_diacritics(s: &str) -> String {
    s.nfd().filter(|c| !is_combining_mark(*c)).nfc().collect()
}

pub fn lowercased(s: &str) -> String {
    s.to_lowercase()
}

/// What a person takes for one character each, whatever the number of bytes.
pub fn graphemes(s: &str) -> impl DoubleEndedIterator<Item = &str> {
    s.graphemes(true)
}

pub fn count(s: &str) -> usize {
    graphemes(s).count()
}

/// The first `n` characters.
pub fn prefix(s: &str, n: usize) -> &str {
    s.grapheme_indices(true).nth(n).map_or(s, |(at, _)| &s[..at])
}

/// The last `n` characters.
pub fn suffix(s: &str, n: usize) -> &str {
    let skipped = count(s).saturating_sub(n);
    &s[prefix(s, skipped).len()..]
}

fn first(g: &str, test: fn(char) -> bool) -> bool {
    g.chars().next().is_some_and(test)
}

pub fn is_letter(g: &str) -> bool {
    first(g, char::is_alphabetic)
}

pub fn is_number(g: &str) -> bool {
    first(g, char::is_numeric)
}

pub fn is_whitespace(g: &str) -> bool {
    first(g, char::is_whitespace)
}

pub fn is_uppercase(g: &str) -> bool {
    first(g, char::is_uppercase)
}

/// The text with a capital letter first.
pub fn capitalize_first(s: &str) -> String {
    let first = prefix(s, 1);
    first.to_uppercase() + &s[first.len()..]
}
