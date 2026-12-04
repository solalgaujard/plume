//! Dates as Swift's `Date` stores them (a number of seconds), ISO 8601 as Foundation reads and writes it,
//! and a calendar that receives its time zone from the app (the core never asks the system for it).

use std::fmt;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// A point in time: seconds since 1970-01-01T00:00:00Z, with a fractional part (like Swift `Date`).
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
pub struct Timestamp(pub f64);

impl Timestamp {
    pub fn now() -> Timestamp {
        let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        Timestamp(d.as_secs_f64())
    }

    pub fn from_unix(seconds: f64) -> Timestamp {
        Timestamp(seconds)
    }

    pub fn unix(self) -> f64 {
        self.0
    }

    /// `addingTimeInterval`.
    pub fn adding(self, seconds: f64) -> Timestamp {
        Timestamp(self.0 + seconds)
    }

    /// ISO 8601 as `JSONEncoder.dateEncodingStrategy = .iso8601` writes it: UTC, whole seconds (rounded down).
    pub fn to_iso8601(self) -> String {
        let secs = self.0.floor() as i64;
        let (y, m, d, hh, mm, ss) = civil_from_unix(secs);
        format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
    }

    /// ISO 8601 with milliseconds (`ISO8601DateFormatter` with `.withFractionalSeconds`), as the log writes it.
    pub fn to_iso8601_millis(self) -> String {
        let millis = (self.0 * 1000.0).round() as i64;
        let secs = millis.div_euclid(1000);
        let ms = millis.rem_euclid(1000);
        let (y, m, d, hh, mm, ss) = civil_from_unix(secs);
        format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}.{ms:03}Z")
    }

    /// Reads ISO 8601 as `JSONDecoder.dateDecodingStrategy = .iso8601` does (measured on macOS 26): an optional
    /// fraction, `Z` or an offset (`+02:00`, `+0200`, `+02`); lenient on the day of the month (`02-30` is March 2).
    pub fn parse_iso8601(s: &str) -> Option<Timestamp> {
        parse_iso(s, false)
    }

    /// Reads the log's timestamps (`ISO8601DateFormatter` with `.withFractionalSeconds`): the fraction is required.
    pub fn parse_iso8601_millis(s: &str) -> Option<Timestamp> {
        parse_iso(s, true)
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_iso8601())
    }
}

/// Days since 1970-01-01 of a civil date (proleptic Gregorian). Howard Hinnant's algorithm.
pub(crate) fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Civil date of a day number.
pub(crate) fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn civil_from_unix(secs: i64) -> (i64, i64, i64, i64, i64, i64) {
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let (y, m, d) = civil_from_days(days);
    (y, m, d, rem / 3600, rem % 3600 / 60, rem % 60)
}

fn digits(b: &[u8], i: &mut usize, min: usize, max: usize) -> Option<i64> {
    let start = *i;
    let mut v: i64 = 0;
    while *i < b.len() && *i - start < max && b[*i].is_ascii_digit() {
        v = v * 10 + i64::from(b[*i] - b'0');
        *i += 1;
    }
    if *i - start < min {
        None
    } else {
        Some(v)
    }
}

fn expect(b: &[u8], i: &mut usize, c: u8) -> Option<()> {
    if *i < b.len() && b[*i] == c {
        *i += 1;
        Some(())
    } else {
        None
    }
}

fn parse_iso(s: &str, fraction_required: bool) -> Option<Timestamp> {
    let b = s.as_bytes();
    let mut i = 0;
    let year = digits(b, &mut i, 4, 4)?;
    expect(b, &mut i, b'-')?;
    let month = digits(b, &mut i, 1, 2)?;
    expect(b, &mut i, b'-')?;
    let day = digits(b, &mut i, 1, 2)?;
    expect(b, &mut i, b'T')?;
    let hour = digits(b, &mut i, 1, 2)?;
    expect(b, &mut i, b':')?;
    let minute = digits(b, &mut i, 1, 2)?;
    expect(b, &mut i, b':')?;
    let second = digits(b, &mut i, 1, 2)?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 24 || minute > 59 || second > 60 {
        return None;
    }
    let mut fraction = 0.0;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        let start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == start {
            return None;
        }
        fraction = format!("0.{}", &s[start..i]).parse::<f64>().ok()?;
        // Foundation keeps the millisecond.
        if fraction_required {
            fraction = (fraction * 1000.0).floor() / 1000.0;
        }
    } else if fraction_required {
        return None;
    }
    let offset = match b.get(i) {
        Some(b'Z') => {
            i += 1;
            0
        }
        Some(&sign @ (b'+' | b'-')) => {
            i += 1;
            let oh = digits(b, &mut i, 2, 2)?;
            let mut om = 0;
            if i < b.len() {
                if b[i] == b':' {
                    i += 1;
                }
                om = digits(b, &mut i, 2, 2)?;
            }
            let o = oh * 3600 + om * 60;
            if sign == b'-' {
                -o
            } else {
                o
            }
        }
        _ => return None,
    };
    if i != b.len() {
        return None;
    }
    let days = days_from_civil(year, month, 1) + day - 1;
    let secs = days * 86400 + hour * 3600 + minute * 60 + second - offset;
    Some(Timestamp(secs as f64 + fraction))
}

/// A Gregorian calendar in a time zone given by the app (`Calendar` in Swift). The core never reads the system's
/// time zone: the app passes the offset of local time from UTC, in seconds, for any instant.
#[derive(Clone)]
pub struct Calendar {
    offset: Arc<dyn Fn(Timestamp) -> i64 + Send + Sync>,
}

impl fmt::Debug for Calendar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Calendar")
    }
}

/// A local date and time, as `Calendar.dateComponents` gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalDateTime {
    pub year: i64,
    pub month: i64,
    pub day: i64,
    pub hour: i64,
    pub minute: i64,
    pub second: i64,
    /// 0 = Sunday … 6 = Saturday.
    pub weekday: i64,
}

impl Calendar {
    /// UTC.
    pub fn utc() -> Calendar {
        Calendar::fixed(0)
    }

    /// A fixed offset from UTC, in seconds (no daylight saving time).
    pub fn fixed(offset_seconds: i64) -> Calendar {
        Calendar { offset: Arc::new(move |_| offset_seconds) }
    }

    /// Any time zone: `offset(t)` is the offset of local time from UTC at the instant `t`, in seconds.
    pub fn from_fn(offset: impl Fn(Timestamp) -> i64 + Send + Sync + 'static) -> Calendar {
        Calendar { offset: Arc::new(offset) }
    }

    pub fn offset_at(&self, t: Timestamp) -> i64 {
        (self.offset)(t)
    }

    fn local_seconds(&self, t: Timestamp) -> i64 {
        t.0.floor() as i64 + self.offset_at(t)
    }

    pub fn components(&self, t: Timestamp) -> LocalDateTime {
        let local = self.local_seconds(t);
        let days = local.div_euclid(86400);
        let rem = local.rem_euclid(86400);
        let (year, month, day) = civil_from_days(days);
        LocalDateTime {
            year,
            month,
            day,
            hour: rem / 3600,
            minute: rem % 3600 / 60,
            second: rem % 60,
            weekday: (days + 4).rem_euclid(7),
        }
    }

    /// Local day number (days since 1970-01-01 in local time).
    pub fn day_number(&self, t: Timestamp) -> i64 {
        self.local_seconds(t).div_euclid(86400)
    }

    /// `startOfDay(for:)`: the instant of local midnight of that day.
    pub fn start_of_day(&self, t: Timestamp) -> Timestamp {
        let midnight_local = self.day_number(t) * 86400;
        let mut guess = midnight_local - self.offset_at(t);
        let adjusted = midnight_local - self.offset_at(Timestamp(guess as f64));
        if adjusted != guess {
            guess = adjusted;
        }
        Timestamp(guess as f64)
    }

    /// `date(from: DateComponents(...))`: the instant of a local date and time.
    pub fn date(&self, year: i64, month: i64, day: i64, hour: i64, minute: i64) -> Timestamp {
        let local = days_from_civil(year, month, 1) + day - 1;
        let local = local * 86400 + hour * 3600 + minute * 60;
        let first = local - self.offset_at(Timestamp(local as f64));
        let second = local - self.offset_at(Timestamp(first as f64));
        Timestamp(second as f64)
    }

    /// Number of calendar days from the day of `from` to the day of `to`.
    pub fn days_between(&self, from: Timestamp, to: Timestamp) -> i64 {
        self.day_number(to) - self.day_number(from)
    }
}
