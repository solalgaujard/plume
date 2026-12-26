//! What Plume learns from the corrections made by hand. Reading the field belongs to the platform; this is the logic.

use std::sync::LazyLock;

use crate::re::{self, Regex};
use crate::settings::WordFix;
use crate::text_rules::words;
use crate::unicode as u;

/// Seconds without a change that mean the correction is over.
pub const SETTLE: f64 = 2.5;

/// Follows a dictation in the field where it was written, read after read, and says when a correction is made.
#[derive(Debug)]
pub struct Follower {
    /// The dictation as inserted, then as last learned.
    base: String,
    /// What surrounds it in the field, to find it again while the person writes elsewhere.
    before: String,
    after: String,
    last: String,
    last_change: f64,
}

/// What a read of the field says: a correction to learn (from, to), and whether there is nothing left to follow.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Step {
    pub correction: Option<(String, String)>,
    pub finished: bool,
}

impl Follower {
    /// `None` when the dictation is not in the field.
    pub fn new(inserted: &str, field: &str, at: f64) -> Option<Follower> {
        let start = field.rfind(inserted).filter(|_| !inserted.is_empty())?;
        Some(Follower {
            base: inserted.into(),
            before: u::suffix(&field[..start], 24).into(),
            after: u::prefix(&field[start + inserted.len()..], 24).into(),
            last: inserted.into(),
            last_change: at,
        })
    }

    /// `field`: its whole text, `None` when it cannot be read.
    pub fn observe(&mut self, field: Option<&str>, at: f64) -> Step {
        let Some(now) = field.and_then(|field| self.find(field)).filter(|now| !now.is_empty()) else {
            // The message was sent, or the field closed: the last correction seen counts.
            return Step { correction: self.close(), finished: true };
        };
        if now != self.last {
            self.last = now;
            self.last_change = at;
            return Step::default();
        }
        let settled = at - self.last_change >= SETTLE;
        Step { correction: if settled { self.close() } else { None }, finished: false }
    }

    /// The correction in progress, if there is one.
    pub fn close(&mut self) -> Option<(String, String)> {
        let from = std::mem::replace(&mut self.base, self.last.clone());
        (from != self.last).then(|| (from, self.last.clone()))
    }

    /// The text between its two neighbours.
    fn find(&self, field: &str) -> Option<String> {
        let start = field.find(&self.before)? + self.before.len();
        let end = if self.after.is_empty() { field.len() } else { start + field[start..].find(&self.after)? };
        Some(field[start..end].into())
    }
}

struct Token<'a> {
    text: &'a str,
    starts_sentence: bool,
}

static TOKEN: LazyLock<Regex> = LazyLock::new(|| re::rule(r"[\p{L}\p{N}][\p{L}\p{N}'’\-]*"));

fn tokens(text: &str) -> Vec<Token<'_>> {
    TOKEN
        .find_iter(text)
        .flatten()
        .map(|found| Token { text: found.as_str(), starts_sentence: text[..found.start()].trim_end().chars().next_back().is_none_or(|c| ".!?:".contains(c)) })
        .collect()
}

/// The corrections between a text and the same text corrected.
///
/// Kept: one or two words replaced by one or two that look alike, when the new one is a name (a capital inside a
/// sentence, or a word the language does not know), or when a word that does not exist became one that does. Left out:
/// what is added, removed or said another way. `is_ordinary` tells the words of the language.
pub fn corrections(from: &str, to: &str, is_ordinary: &dyn Fn(&str) -> bool) -> Vec<WordFix> {
    let (a, b) = (tokens(from), tokens(to));
    if a.is_empty() || b.is_empty() || a.len() > 400 || b.len() > 600 {
        return Vec::new();
    }
    // Longest common subsequence: `common[i][j]` words shared by the ends of both texts from there.
    let mut common = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            common[i][j] = if a[i].text == b[j].text { common[i + 1][j + 1] + 1 } else { common[i + 1][j].max(common[i][j + 1]) };
        }
    }
    // A field emptied then filled with something else teaches nothing.
    let shared = common[0][0];
    if a.len() - shared > 2 && shared * 10 < a.len() * 6 {
        return Vec::new();
    }
    let mut fixes = Vec::new();
    let (mut i, mut j, mut from_i, mut from_j) = (0, 0, 0, 0);
    loop {
        let done = i == a.len() && j == b.len();
        if done || (i < a.len() && j < b.len() && a[i].text == b[j].text) {
            fixes.extend(correction(&a[from_i..i], &b[from_j..j], is_ordinary));
            if done {
                return fixes;
            }
            (i, j) = (i + 1, j + 1);
            (from_i, from_j) = (i, j);
        } else if j < b.len() && (i == a.len() || common[i][j + 1] >= common[i + 1][j]) {
            j += 1;
        } else {
            i += 1;
        }
    }
}

fn correction(old: &[Token], new: &[Token], is_ordinary: &dyn Fn(&str) -> bool) -> Option<WordFix> {
    if !(1..=2).contains(&old.len()) || !(1..=2).contains(&new.len()) {
        return None;
    }
    let join = |tokens: &[Token]| tokens.iter().map(|t| t.text).collect::<Vec<_>>().join(" ");
    let (from, to) = (join(old), join(new));
    let is_name = new.iter().any(|token| {
        let mut letters = token.text.chars();
        let capital = letters.next().is_some_and(char::is_uppercase);
        letters.any(char::is_uppercase) || (capital && (!token.starts_sentence || !is_ordinary(token.text)))
    });
    let mends = old.len() == 1 && new.len() == 1 && !is_ordinary(&from) && is_ordinary(&to);
    let alike = from.to_lowercase() == to.to_lowercase() || similarity(&from, &to) >= 0.45;
    (u::count(&to) >= 3 && (is_name || mends) && alike).then(|| WordFix::new(from, to))
}

/// A name, a brand or an acronym has a capital or a digit. An ordinary word does not join the vocabulary.
pub fn is_name_like(word: &str) -> bool {
    word.contains(|c: char| c.is_uppercase() || c.is_numeric())
}

/// How alike two texts are spelled, from 0 to 1, whatever the accents and the spaces.
pub fn similarity(a: &str, b: &str) -> f64 {
    let letters = |text: &str| words(text).concat().chars().collect::<Vec<char>>();
    let (a, b) = (letters(a), letters(b));
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut next = vec![i + 1];
        for (j, y) in b.iter().enumerate() {
            next.push((row[j + 1] + 1).min(next[j] + 1).min(row[j] + usize::from(x != y)));
        }
        row = next;
    }
    1.0 - row[b.len()] as f64 / a.len().max(b.len()) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORDINARY: [&str; 12] = ["le", "prompt", "est", "prêt", "julien", "passe", "demain", "client", "vient", "lundi", "une", "agence"];

    fn learned(from: &str, to: &str) -> Vec<String> {
        corrections(from, to, &|word| ORDINARY.contains(&word.to_lowercase().as_str())).into_iter().map(|f| format!("{} → {}", f.from, f.to)).collect()
    }

    #[test]
    fn a_name_corrected_by_hand_is_learned() {
        for (from, to, fix) in [
            ("Je passe chez Contosos demain matin.", "Je passe chez Contoso demain matin.", "Contosos → Contoso"),
            ("On parle de Blue Lagoon ce soir.", "On parle de BlueLagoon ce soir.", "Blue Lagoon → BlueLagoon"),
            ("Le client net app a validé.", "Le client NetApp a validé.", "net app → NetApp"),
            ("On en parle avec camille jeudi.", "On en parle avec Camille jeudi.", "camille → Camille"),
            ("Elixo est une agence.", "Helixo est une agence.", "Elixo → Helixo"),
            ("Le sprompt est prêt.", "Le prompt est prêt.", "sprompt → prompt"),
            ("Bonjour Contosos", "Bonjour Contoso", "Contosos → Contoso"),
        ] {
            assert_eq!(learned(from, to), [fix], "{from}");
        }
    }

    #[test]
    fn what_is_said_another_way_teaches_nothing() {
        for (from, to) in [
            ("Tu peux regarder le devis ?", "Vous pouvez regarder le devis ?"),
            ("Il fait beau aujourd'hui.", "Il fait très beau aujourd'hui, on sort."),
            ("Je te rappelle demain.", "Je te rappelle lundi."),
            ("Le client passe demain.", "Le client vient demain."),
            ("Le modèle IQ 5.5 est rapide.", "Le modèle Haiku 5.5 est rapide."),
            ("On en parle avec camille jeudi matin au bureau.", "Tu peux me rappeler Camille dès que possible, merci beaucoup."),
        ] {
            assert!(learned(from, to).is_empty(), "{from} / {to}: {:?}", learned(from, to));
        }
    }

    const SAID: &str = "Je passe chez Contosos demain.";
    const FIXED: &str = "Je passe chez Contoso demain.";

    fn follow() -> (Follower, impl Fn(&str) -> String) {
        let field = |text: &str| format!("Bonjour Nina. {text} À toute !");
        (Follower::new(SAID, &field(SAID), 0.0).unwrap(), field)
    }

    fn step(from: &str, to: &str, finished: bool) -> Step {
        Step { correction: Some((from.into(), to.into())), finished }
    }

    #[test]
    fn a_correction_is_learned_once_the_person_stops() {
        let (mut follower, field) = follow();
        assert_eq!(follower.observe(Some(&field(SAID)), 60.0), Step::default());
        assert_eq!(follower.observe(Some(&field(FIXED)), 61.0), Step::default());
        assert_eq!(follower.observe(Some(&field(FIXED)), 62.0), Step::default());
        assert_eq!(follower.observe(Some(&field(FIXED)), 63.6), step(SAID, FIXED, false));
        assert_eq!(follower.observe(Some(&field(FIXED)), 70.0), Step::default());
        assert_eq!(follower.observe(Some(&(field(FIXED) + " Et toi ?")), 80.0), Step::default());
        let again = "Je passe chez Contoso lundi.";
        follower.observe(Some(&field(again)), 90.0);
        assert_eq!(follower.observe(Some(&field(again)), 93.0), step(FIXED, again, false));
    }

    #[test]
    fn a_message_sent_right_after_its_correction_still_teaches() {
        let (mut follower, field) = follow();
        follower.observe(Some(&field(FIXED)), 1.0);
        assert_eq!(follower.observe(Some(""), 1.5), step(SAID, FIXED, true));
        let (mut untouched, _) = follow();
        assert_eq!(untouched.observe(None, 1.0), Step { correction: None, finished: true });
        let mut alone = Follower::new(SAID, SAID, 0.0).unwrap();
        alone.observe(Some(FIXED), 1.0);
        assert_eq!(alone.observe(Some(""), 1.5), step(SAID, FIXED, true));
        assert!(Follower::new(SAID, "un autre texte", 0.0).is_none());
    }

    #[test]
    fn a_name_has_a_capital_or_a_digit() {
        assert!(["Contoso", "NetApp", "q4"].into_iter().all(is_name_like) && !is_name_like("prompt"));
    }
}
