//! Regular expressions built from the user's words, and the few operations the rules need.

use std::cell::RefCell;
use std::collections::HashMap;

pub use fancy_regex::Regex;

/// A pattern written in the code, matched whatever the case.
pub fn rule(pattern: &str) -> Regex {
    Regex::new(&format!("(?i){pattern}")).expect("the patterns of the code are valid")
}

/// Whole words, whatever their case and what separates them ("meta-ads" for "Meta Ads"). The same few hundred words
/// come back at every dictation: their expressions are kept.
pub fn words(text: &str, separator: &str, letter: fn(char) -> String) -> Regex {
    thread_local!(static KEPT: RefCell<HashMap<String, Regex>> = RefCell::default());
    let words: Vec<String> = text.split([' ', '-']).filter(|w| !w.is_empty()).map(|w| w.chars().map(letter).collect()).collect();
    let pattern = format!(r"(?<![\p{{L}}\p{{N}}]){}(?![\p{{L}}\p{{N}}])", words.join(separator));
    KEPT.with_borrow_mut(|kept| kept.entry(pattern).or_insert_with_key(|pattern| rule(pattern)).clone())
}

pub fn literal(letter: char) -> String {
    fancy_regex::escape(letter.encode_utf8(&mut [0; 4])).into_owned()
}

/// How many times a word is in a text.
pub fn count_word(word: &str, text: &str) -> usize {
    words(word, r"[\s-]+", literal).find_iter(text).count()
}

pub fn replace(expression: &Regex, text: &str, with: &str) -> String {
    expression.replace_all(text, fancy_regex::NoExpand(with)).into_owned()
}
