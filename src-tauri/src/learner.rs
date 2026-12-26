//! Learns from the corrections made by hand just after a dictation: Plume reads again the field it wrote in, and
//! `plume_core::learner` tells what the edits mean. A terminal has no field to read: nothing is learned there.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use plume_core::learner::{corrections, Follower, Step};
use plume_core::text_rules;

use crate::state::Plume;

const TICK: Duration = Duration::from_millis(500);
const MAX_WATCH: Duration = Duration::from_secs(90);
/// Seconds after the insertion when the dictation is looked for in the field: an Electron app needs about two before
/// its fields can be read.
const LOOKED_FOR_AT: [f64; 5] = [0.4, 1.0, 2.0, 3.5, 5.0];

/// The dictation being watched. There is one at a time.
static CURRENT: AtomicU64 = AtomicU64::new(0);

/// Ends the watch in progress. The last correction seen is learned.
pub fn stop() {
    CURRENT.fetch_add(1, Ordering::SeqCst);
}

/// To call right after `inserted` was written in the app in front.
pub fn watch(plume: &Arc<Plume>, inserted: &str) {
    let number = CURRENT.fetch_add(1, Ordering::SeqCst) + 1;
    let inserted = plain_spaces(inserted.trim());
    if text_rules::words(&inserted).len() >= 2 {
        let plume = plume.clone();
        std::thread::spawn(move || follow(&plume, &inserted, || CURRENT.load(Ordering::SeqCst) == number));
    }
}

/// Apps change the kind of some spaces.
fn plain_spaces(text: &str) -> String {
    text.replace(['\u{a0}', '\u{202f}'], " ")
}

fn follow(plume: &Arc<Plume>, inserted: &str, current: impl Fn() -> bool) {
    let started = Instant::now();
    let now = || started.elapsed().as_secs_f64();
    let read = || plume_platform::focused_text().map(|text| plain_spaces(&text));
    let mut follower = None;
    for at in LOOKED_FOR_AT {
        sleep(Duration::from_secs_f64((at - now()).max(0.0)));
        if !current() {
            return;
        }
        follower = read().and_then(|field| Follower::new(inserted, &field, now()));
        if follower.is_some() {
            break;
        }
    }
    let Some(mut follower) = follower else {
        log::debug!("the field cannot be read: nothing to learn from this dictation");
        return;
    };
    loop {
        sleep(TICK);
        let step = if current() && started.elapsed() < MAX_WATCH {
            follower.observe(read().as_deref(), now())
        } else {
            Step { correction: follower.close(), finished: true }
        };
        if let Some((from, to)) = step.correction {
            learn(plume, &from, &to);
        }
        if step.finished {
            return;
        }
    }
}

fn learn(plume: &Arc<Plume>, from: &str, to: &str) {
    let fixes = corrections(from, to, &plume_platform::is_ordinary_word);
    let learned = plume.change_settings(|settings| settings.learn(&fixes, "retouche", &plume_platform::is_ordinary_word));
    log::info!("edit seen: {} corrections, {} new", fixes.len(), learned.len());
    if !learned.is_empty() {
        plume.pill.flash(plume, &format!("{} {}", plume.lang().pick("Appris :", "Learned:"), learned.join(", ")), false, 2.2);
    }
}
