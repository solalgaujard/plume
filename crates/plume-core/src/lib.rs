//! What Plume decides without a microphone, a system or a window.

use std::sync::{Mutex, MutexGuard};

pub mod chunker;
pub mod cleaner;
pub mod defaults;
mod files;
pub mod guard;
pub mod history;
pub mod hotkey;
pub mod lang;
pub mod learner;
pub mod log;
pub mod names;
mod re;
pub mod review;
pub mod settings;
pub mod stats;
pub mod text_rules;
pub mod unicode;

pub use files::write as write_file;
pub use lang::Lang;

/// A thread that broke leaves its locks behind: what they hold is still good, and Plume goes on.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
