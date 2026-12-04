//! What Plume learns from retouches, as pure logic (Swift `Learner` and `RetouchTracker`): corrections, how alike
//! two words are, where a text sits in its field. Reading the field through accessibility belongs to the platform.

use std::sync::LazyLock;

use fancy_regex::Regex;

use crate::re;
use crate::settings::WordFix;
use crate::unicode as u;

/// Quiet time that means "retouch finished", in seconds.
pub const SETTLE: f64 = 2.5;

/// Follows a dictation in the field where it was just written, read after read, and says when a retouch is to be
/// learned. Pure: it is given the field's text and the time, it reads nothing itself.
#[derive(Debug, Clone, PartialEq)]
pub struct RetouchTracker {
    /// Reference text: the inserted dictation, then the last version learned.
    base: String,
    /// Landmarks around the inserted text, to find it again even if the person types elsewhere in the field.
    before: String,
    after: String,
    last: String,
    last_change: f64,
    /// Quiet time that means "retouch finished".
    settle: f64,
}

/// What one read of the field says.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Step {
    /// Retouch to learn: from which text to which text.
    pub from: Option<String>,
    pub to: Option<String>,
    /// Nothing left to follow: the field was emptied, closed, or its landmarks are gone.
    pub finished: bool,
}

impl Step {
    pub fn new(from: Option<String>, to: Option<String>, finished: bool) -> Step {
        Step { from, to, finished }
    }
}

impl RetouchTracker {
    /// `None` if the inserted text is not in the field.
    pub fn new(inserted: &str, value: &str, at: f64, settle: f64) -> Option<RetouchTracker> {
        if inserted.is_empty() {
            return None;
        }
        let start = value.rfind(inserted)?;
        let end = start + inserted.len();
        Some(RetouchTracker {
            base: inserted.to_string(),
            before: u::suffix(&value[..start], 24).to_string(),
            after: u::prefix(&value[end..], 24).to_string(),
            last: inserted.to_string(),
            last_change: at,
            settle,
        })
    }

    /// The reference text (the inserted dictation, then the last version learned).
    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn before(&self) -> &str {
        &self.before
    }

    pub fn after(&self) -> &str {
        &self.after
    }

    pub fn settle(&self) -> f64 {
        self.settle
    }

    /// One read of the field (`None`: unreadable).
    pub fn observe(&mut self, value: Option<&str>, at: f64) -> Step {
        let region = value.and_then(|v| region(v, &self.before, &self.after));
        let Some(region) = region.filter(|r| !(r.is_empty() && !self.last.is_empty())) else {
            // Field emptied (message sent), closed, or landmarks erased: the last retouch seen counts.
            return self.close(true);
        };
        if region != self.last {
            self.last = region;
            self.last_change = at;
        } else if region != self.base && at - self.last_change >= self.settle {
            // Retouch finished: learn it, and keep following from the corrected text.
            let step = Step::new(Some(self.base.clone()), Some(region.clone()), false);
            self.base = region;
            return step;
        }
        Step::default()
    }

    /// End of the follow-up decided from outside (new dictation, maximum duration): the retouch in progress is learned.
    pub fn close(&mut self, finished: bool) -> Step {
        let step = if self.last != self.base {
            Step::new(Some(self.base.clone()), Some(self.last.clone()), finished)
        } else {
            Step::new(None, None, finished)
        };
        self.base = self.last.clone();
        step
    }
}

/// Web fields sometimes replace spaces with non-breaking ones: compare on plain spaces.
pub fn normalized(s: &str) -> String {
    s.chars().map(|c| if c == '\u{00A0}' || c == '\u{202F}' { ' ' } else { c }).collect()
}

/// The text between its landmarks (`None` if a landmark is missing).
pub fn region(value: &str, before: &str, after: &str) -> Option<String> {
    let mut start = 0;
    if !before.is_empty() {
        start = value.find(before)? + before.len();
    }
    let mut end = value.len();
    if !after.is_empty() {
        end = start + value[start..].find(after)?;
    }
    Some(value[start..end].to_string())
}

struct Token {
    text: String,
    sentence_start: bool,
}

static TOKEN: LazyLock<Regex> = LazyLock::new(|| re::build(r"[\p{L}\p{N}][\p{L}\p{N}'’\-]*", false).expect("valid pattern"));

fn tokens(s: &str) -> Vec<Token> {
    re::find_all(&TOKEN, s)
        .into_iter()
        .map(|(start, end)| {
            let before = u::trim_whitespaces_and_newlines(&s[..start]);
            let sentence_start = match u::graphemes(before).next_back() {
                None => true,
                Some(last) => [".", "!", "?", ":", "\n"].contains(&last),
            };
            Token { text: s[start..end].to_string(), sentence_start }
        })
        .collect()
}

/// Corrections learned between the inserted text and the retouched text.
///
/// Kept: one or two words replaced by one or two close words (spelling), the new one looking like a proper noun or a
/// brand (capital letter away from the start of a sentence, or an inner capital: "iPhone"). Ignored: additions,
/// deletions, rephrasings ("tu peux" → "vous pouvez"). `is_known_word` says whether a word is a common word (the
/// system spell checker in the app; `|_| true` by default, so without effect). It widens learning to two safe cases:
/// a name at the start of a sentence the checker does not know, and a non-word replaced by a real word.
pub fn corrections(inserted: &str, edited: &str, is_known_word: &dyn Fn(&str) -> bool) -> Vec<WordFix> {
    let a = tokens(inserted);
    let b = tokens(edited);
    if a.is_empty() || b.is_empty() || a.len() >= 400 || b.len() >= 600 {
        return vec![];
    }
    // Alignment by longest common subsequence (identical words).
    let mut dp = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            dp[i][j] = if a[i].text == b[j].text { dp[i + 1][j + 1] + 1 } else { dp[i + 1][j].max(dp[i][j + 1]) };
        }
    }
    // The text must stay essentially the same: if the field was emptied then filled with something else, two
    // unrelated sentences must teach nothing.
    let common = dp[0][0];
    if !(a.len() - common <= 2 || common as f64 >= 0.6 * a.len() as f64) {
        return vec![];
    }
    let mut fixes = vec![];
    let mut gap_a: Vec<&Token> = vec![];
    let mut gap_b: Vec<&Token> = vec![];
    let flush = |gap_a: &mut Vec<&Token>, gap_b: &mut Vec<&Token>, fixes: &mut Vec<WordFix>| {
        let ga = std::mem::take(gap_a);
        let gb = std::mem::take(gap_b);
        if !(1..=2).contains(&ga.len()) || !(1..=2).contains(&gb.len()) {
            return;
        }
        let old = ga.iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join(" ");
        let new = gb.iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join(" ");
        if u::count(&new) < 3 || old == new {
            return;
        }
        let case_only = u::lowercased(&old) == u::lowercased(&new);
        let looks_proper = gb.iter().any(|t| {
            let mut gs = u::graphemes(&t.text);
            let capital = gs.next().is_some_and(u::is_uppercase);
            let inner = gs.any(u::is_uppercase);
            inner || (capital && !t.sentence_start) || (capital && !is_known_word(&t.text))
        });
        // A non-word replaced by a common word: a mishearing beyond doubt.
        let fixes_non_word = ga.len() == 1 && gb.len() == 1 && !is_known_word(&old) && is_known_word(&new);
        if !(looks_proper || fixes_non_word) {
            return;
        }
        if !(case_only || similarity(&old, &new) >= 0.45) {
            return;
        }
        fixes.push(WordFix::new(old, new, Some(true), None));
    };
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i].text == b[j].text {
            flush(&mut gap_a, &mut gap_b, &mut fixes);
            i += 1;
            j += 1;
        } else if j < b.len() && (i == a.len() || dp[i][j + 1] >= dp[i + 1][j]) {
            gap_b.push(&b[j]);
            j += 1;
        } else {
            gap_a.push(&a[i]);
            i += 1;
        }
    }
    flush(&mut gap_a, &mut gap_b, &mut fixes);
    fixes
}

/// `corrections` with every word taken as known (the Swift default).
pub fn corrections_default(inserted: &str, edited: &str) -> Vec<WordFix> {
    corrections(inserted, edited, &|_| true)
}

/// Does the word look like a proper noun, a brand or an acronym (a capital or a digit)?
/// Only those join the vocabulary given to Whisper; a corrected common word stays a plain correction.
pub fn is_name_like(word: &str) -> bool {
    u::graphemes(word).any(|g| u::is_uppercase(g) || u::is_number(g))
}

/// Likeness from 0 to 1 (edit distance on letters, without accents or spaces).
pub fn similarity(x: &str, y: &str) -> f64 {
    let norm = |s: &str| -> Vec<String> {
        let folded = u::fold_diacritics(&u::lowercased(s));
        u::graphemes(&folded).filter(|g| u::is_letter(g) || u::is_number(g)).map(str::to_string).collect()
    };
    let a = norm(x);
    let b = norm(y);
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![0; b.len() + 1];
        cur[0] = i;
        for j in 1..=b.len() {
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + usize::from(a[i - 1] != b[j - 1]));
        }
        prev = cur;
    }
    1.0 - prev[b.len()] as f64 / a.len().max(b.len()) as f64
}
