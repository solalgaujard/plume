//! Whisper reads only about fifty words of the dictionary (its prompt is short). Rather than the last ones added,
//! it gets those that come back in recent dictations; on a tie, the dictionary's order is kept (Swift `VocabularyRank`).

use crate::formats;
use crate::unicode as u;

/// Number of words sent to Whisper.
pub const PROMPT_SIZE: usize = 55;

pub fn ordered(vocabulary: &[String], recent_texts: &[String]) -> Vec<String> {
    if vocabulary.len() <= PROMPT_SIZE || recent_texts.is_empty() {
        return vocabulary.to_vec();
    }
    let corpus = formats::folded(&recent_texts.join("\n"));
    let mut scored: Vec<(usize, &String, usize)> = vocabulary
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let needle = formats::folded(w);
            (i, w, if needle.is_empty() { 0 } else { u::occurrences(&corpus, &needle) })
        })
        .collect();
    scored.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
    scored.into_iter().map(|(_, w, _)| w.clone()).collect()
}
