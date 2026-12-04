//! Regular expressions as `NSRegularExpression` (ICU) runs them, on top of `fancy-regex`.
//!
//! ICU's `\s` is `[\t\n\f\r\p{Z}]` (no vertical tab, no U+0085): patterns spell it out with `S` below.
//! Look-behinds see the text before the search start only when the Swift code searched the whole string;
//! callers that searched a substring pass that substring.

use fancy_regex::{Regex, RegexBuilder};

/// ICU's `\s`, to use inside a character class.
pub(crate) const S: &str = r"\t\n\x0C\r\p{Z}";

/// Compiles a pattern built at run time (dictionary corrections, snippets, review terms), keeping the last ones:
/// the same few hundred patterns come back at every dictation.
pub(crate) fn cached(pattern: &str, case_insensitive: bool) -> Option<Regex> {
    use std::cell::RefCell;
    use std::collections::HashMap;
    thread_local! {
        static CACHE: RefCell<HashMap<(String, bool), Option<Regex>>> = RefCell::new(HashMap::new());
    }
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if let Some(r) = c.get(&(pattern.to_string(), case_insensitive)) {
            return r.clone();
        }
        if c.len() > 2000 {
            c.clear();
        }
        let r = build(pattern, case_insensitive);
        c.insert((pattern.to_string(), case_insensitive), r.clone());
        r
    })
}

pub(crate) fn build(pattern: &str, case_insensitive: bool) -> Option<Regex> {
    let p = if case_insensitive { format!("(?i){pattern}") } else { pattern.to_string() };
    RegexBuilder::new(&p).backtrack_limit(50_000_000).build().ok()
}

/// Every match, left to right, not overlapping: `(start, end)` in bytes.
pub(crate) fn find_all(re: &Regex, text: &str) -> Vec<(usize, usize)> {
    re.find_iter(text).filter_map(Result::ok).map(|m| (m.start(), m.end())).collect()
}

pub(crate) fn first(re: &Regex, text: &str) -> Option<(usize, usize)> {
    re.find(text).ok().flatten().map(|m| (m.start(), m.end()))
}

/// `stringByReplacingMatches(in:withTemplate:)` with a literal replacement.
pub(crate) fn replace_literal(re: &Regex, text: &str, with: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for (s, e) in find_all(re, text) {
        out.push_str(&text[last..s]);
        out.push_str(with);
        last = e;
    }
    out.push_str(&text[last..]);
    out
}

/// Replacement with ICU's `$1` template.
pub(crate) fn replace_group1(re: &Regex, text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for caps in re.captures_iter(text).filter_map(Result::ok) {
        let m = caps.get(0).expect("whole match");
        out.push_str(&text[last..m.start()]);
        if let Some(g) = caps.get(1) {
            out.push_str(g.as_str());
        }
        last = m.end();
    }
    out.push_str(&text[last..]);
    out
}

/// `NSRegularExpression.escapedPattern(for:)` (the escaped characters differ, the meaning is the same).
pub(crate) fn escape(s: &str) -> String {
    fancy_regex::escape(s).into_owned()
}
