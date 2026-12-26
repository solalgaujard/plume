//! Text as a person sees it: letters with their accents, never cut in two.

use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

/// The text without its accents: "éàç" gives "eac".
pub fn fold_diacritics(text: &str) -> String {
    text.nfd().filter(|c| !is_combining_mark(*c)).nfc().collect()
}

pub fn count(text: &str) -> usize {
    text.graphemes(true).count()
}

/// The first `n` characters.
pub fn prefix(text: &str, n: usize) -> &str {
    text.grapheme_indices(true).nth(n).map_or(text, |(at, _)| &text[..at])
}

/// The last `n` characters.
pub fn suffix(text: &str, n: usize) -> &str {
    &text[prefix(text, count(text).saturating_sub(n)).len()..]
}

pub fn capitalize_first(text: &str) -> String {
    let first = prefix(text, 1);
    first.to_uppercase() + &text[first.len()..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_accent_is_part_of_its_letter() {
        assert_eq!(fold_diacritics("Ça dépend, e\u{301}te\u{301}"), "Ca depend, ete");
        assert_eq!(count("e\u{301}t🇫🇷"), 3);
        assert_eq!((prefix("e\u{301}té", 1), suffix("e\u{301}té", 1), suffix("été", 9)), ("e\u{301}", "é", "été"));
        assert_eq!(capitalize_first("élan"), "Élan");
    }
}
