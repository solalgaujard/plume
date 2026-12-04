//! Plume core: pure logic shared by every platform, ported from the Swift app's `DicteeCore`.
//!
//! No global state, no operating system call beyond reading and writing files in folders the app passes in.
//! Behaviour matches the Swift app (the tests port its self-test; a script compares both on real data).
//! Labels shown to the user take a [`Lang`]; values written in files keep the Swift app's French strings.

pub mod chunker;
pub mod cleaner;
pub mod date;
pub mod dictation_policy;
pub mod formats;
pub mod guard;
pub mod history;
pub mod hotkey;
pub mod json;
pub mod lang;
pub mod learner;
pub mod log;
pub mod persistence;
mod re;
pub mod review;
pub mod settings;
pub mod spoken_language;
pub mod stats;
pub mod text_rules;
pub mod unicode;
mod unicode_tables;
pub mod vocabulary_rank;
pub mod wav;
pub mod whisper_state;

pub use date::{Calendar, Timestamp};
pub use lang::{Lang, Os};
