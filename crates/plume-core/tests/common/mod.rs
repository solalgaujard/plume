//! A small harness like the Swift self-test's: every check of a suite runs, failures are listed together, and the
//! number of checks is printed (`cargo test -- --nocapture` shows it).

#![allow(dead_code)]

use std::fmt::Debug;

use plume_core::date::Timestamp;
use plume_core::Calendar;

pub struct Checks {
    suite: &'static str,
    passed: usize,
    failures: Vec<String>,
}

impl Checks {
    pub fn new(suite: &'static str) -> Checks {
        Checks { suite, passed: 0, failures: vec![] }
    }

    #[track_caller]
    pub fn expect(&mut self, cond: bool, label: &str) {
        if cond {
            self.passed += 1;
        } else {
            let at = std::panic::Location::caller();
            self.failures.push(format!("FAILED  {} · {label}  (line {})", self.suite, at.line()));
        }
    }

    #[track_caller]
    pub fn equal<T: PartialEq + Debug>(&mut self, got: T, want: T, label: &str) {
        if got == want {
            self.passed += 1;
        } else {
            let at = std::panic::Location::caller();
            self.failures.push(format!(
                "FAILED  {} · {label}  (line {})\n         got:  {got:?}\n         want: {want:?}",
                self.suite,
                at.line()
            ));
        }
    }

    /// Prints the count and fails the test if a check failed.
    pub fn finish(self) {
        let total = self.passed + self.failures.len();
        println!("CHECKS {} {} passed of {}", self.suite, self.passed, total);
        if !self.failures.is_empty() {
            panic!("{} failure(s) of {total} checks:\n{}", self.failures.len(), self.failures.join("\n"));
        }
    }
}

/// Europe/Tallinn (EET, UTC+2; EEST, UTC+3 from the last Sunday of March to the last Sunday of October, 01:00 UTC),
/// so that the tests give the same result whatever the machine's time zone.
pub fn tallinn() -> Calendar {
    Calendar::from_fn(|t: Timestamp| {
        let secs = t.0.floor() as i64;
        let year = Calendar::utc().components(t).year;
        let start = last_sunday_utc(year, 3) + 3600;
        let end = last_sunday_utc(year, 10) + 3600;
        if secs >= start && secs < end {
            3 * 3600
        } else {
            2 * 3600
        }
    })
}

fn last_sunday_utc(year: i64, month: i64) -> i64 {
    let utc = Calendar::utc();
    // March and October have 31 days.
    let last_day = utc.date(year, month, 31, 0, 0).0 as i64;
    let wd = utc.components(Timestamp(last_day as f64)).weekday;
    last_day - wd * 86400
}

/// Reads back a 16-bit PCM WAV (the test's stand-in for the app's audio reader).
pub fn read_wav16(data: &[u8]) -> Vec<f32> {
    data[44..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect()
}

/// A fresh folder in the system's temporary directory.
pub fn temp_dir(prefix: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}
