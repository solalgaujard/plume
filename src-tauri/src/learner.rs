//! Learns the words corrected by hand right after a dictation, like Wispr Flow: replace "Jon" by "John"
//! in the text just inserted, and the correction enters the dictionary.
//!
//! Plume reads again the field it just wrote in, through the system's accessibility. Three things make this
//! reliable: Electron apps only expose their text when asked (done at the start of the dictation); the field
//! is not always readable at once, so the text is looked for over a few seconds; and people correct then send,
//! often in under three seconds: as soon as the field empties or another dictation starts, the last edit seen
//! is kept. No effect in terminals, which expose no text field: there, corrections are made in the history.
//! The decisions themselves are pure and live in `plume_core::learner`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use plume_core::learner::{self, RetouchTracker};
use plume_core::text_rules;

use crate::controller::Msg;
use crate::state::Plume;

/// How often the field is read again, and for how long at most.
const TICK: Duration = Duration::from_millis(500);
const MAX_WATCH: Duration = Duration::from_secs(90);
/// When the inserted text is looked for in the field (the tree of an Electron app takes about 2 s to come).
const LOCATE_AT: [f64; 5] = [0.4, 1.0, 2.0, 3.5, 5.0];

/// Only one watch at a time: a new dictation, or `stop`, ends the previous one.
static CURRENT: AtomicU64 = AtomicU64::new(0);

/// Ends the watch in progress, keeping what was seen so far.
pub fn stop(_plume: &Arc<Plume>) {
    CURRENT.fetch_add(1, Ordering::SeqCst);
}

/// To call right after a dictation was inserted.
pub fn watch(plume: &Arc<Plume>, inserted: &str) {
    let inserted = learner::normalized(plume_core::unicode::trim_whitespaces_and_newlines(inserted));
    let id = CURRENT.fetch_add(1, Ordering::SeqCst) + 1;
    if text_rules::words(&inserted).len() < 2 {
        return;
    }
    let plume = plume.clone();
    std::thread::spawn(move || follow(&plume, &inserted, id));
}

fn read_field() -> Option<String> {
    plume_platform::focused_text().map(|text| learner::normalized(&text))
}

fn follow(plume: &Arc<Plume>, inserted: &str, id: u64) {
    let started = Instant::now();
    let current = || CURRENT.load(Ordering::SeqCst) == id;
    let now = || started.elapsed().as_secs_f64();

    // First step: find the inserted text in the field.
    let mut tracker = None;
    for at in LOCATE_AT {
        std::thread::sleep(Duration::from_secs_f64((at - now()).max(0.0)));
        if !current() {
            return;
        }
        if let Some(found) = read_field().and_then(|value| RetouchTracker::new(inserted, &value, now(), learner::SETTLE)) {
            tracker = Some(found);
            break;
        }
    }
    let Some(mut tracker) = tracker else {
        log::debug!("no learning for this dictation: the field cannot be read or does not hold the text");
        return;
    };
    log::debug!("field read: following the edits");

    loop {
        std::thread::sleep(TICK);
        let step = if !current() || started.elapsed() >= MAX_WATCH {
            // A new dictation or the end of the watch: the edit in progress is kept.
            tracker.close(true)
        } else {
            tracker.observe(read_field().as_deref(), now())
        };
        if let (Some(from), Some(to)) = (&step.from, &step.to) {
            learn(plume, from, to);
        }
        if step.finished {
            return;
        }
    }
}

fn learn(plume: &Arc<Plume>, from: &str, to: &str) {
    // A word the system's spell checker does not know has a chance of being a name.
    let known = |word: &str| plume_platform::spelling_known(word, &["fr", "en"]).unwrap_or(true);
    let fixes = learner::corrections(from, to, &known);
    let list: Vec<String> = fixes.iter().map(|f| format!("{}→{}", f.from, f.to)).collect();
    log::info!("edit observed: {}", if list.is_empty() { "nothing to learn".to_string() } else { list.join(", ") });
    if !fixes.is_empty() {
        plume.send(Msg::Learned(fixes));
    }
}
