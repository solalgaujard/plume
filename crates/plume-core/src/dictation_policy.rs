//! Thresholds and labels of a dictation (Swift `DictationPolicy`).

use crate::lang::Lang;
use crate::settings::{Settings, Style};

/// Below this, the key was only brushed: nothing is transcribed (seconds).
pub const MIN_DURATION: f64 = 0.35;
/// Beyond this, a cancelled dictation is not thrown away: its audio goes to the recordings ("_annulee") and its text
/// to the history, without inserting anything. Below, it is a false start: thrown away.
pub const KEEP_CANCELLED_AFTER: f64 = 3.0;
/// A dictation stops by itself after twenty minutes.
pub const MAX_DURATION: f64 = 20.0 * 60.0;

pub fn is_dictation(duration: f64) -> bool {
    duration >= MIN_DURATION
}

pub fn keeps_cancelled(duration: f64) -> bool {
    duration >= KEEP_CANCELLED_AFTER
}

/// What the history notes as engine: command mode's, the style's if the AI was used, otherwise the rules.
pub fn engine_label(command: bool, ai_used: bool, settings: &Settings, style: Style, lang: Lang) -> String {
    if command {
        return settings.polish_engine.short(lang).into();
    }
    if ai_used {
        settings.engine_for(style).short(lang).into()
    } else {
        lang.pick("Règles", "Rules").into()
    }
}
