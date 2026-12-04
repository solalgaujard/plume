//! JSON as Foundation's `JSONEncoder` writes it, and the tolerant reading the Swift app does.
//!
//! Writing goes through `serde_json::Value` and then this writer, so that a file written by the Rust core is the
//! file the Swift app would have written: same key order (sorted), same number format, same escapes, same layout.

use serde_json::{Map, Number, Value};
use uuid::Uuid;

use crate::date::Timestamp;

/// How `JSONEncoder` was configured for a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JsonStyle {
    /// `.prettyPrinted`: two spaces, `"key" : value`.
    pub pretty: bool,
    /// Foundation escapes `/` as `\/` unless `.withoutEscapingSlashes` is set.
    pub escape_slashes: bool,
}

impl JsonStyle {
    /// `history.jsonl`, archives: `[.sortedKeys, .withoutEscapingSlashes]`.
    pub const JOURNAL: JsonStyle = JsonStyle { pretty: false, escape_slashes: false };
    /// `settings.json`, `stats.json`, `revue.json`: `[.prettyPrinted, .sortedKeys]`.
    pub const PRETTY: JsonStyle = JsonStyle { pretty: true, escape_slashes: true };
    /// `JSONEncoder()` with no option (log lines).
    pub const COMPACT: JsonStyle = JsonStyle { pretty: false, escape_slashes: true };
}

/// Writes a value as Foundation would, with sorted keys.
pub fn to_string(value: &Value, style: JsonStyle) -> String {
    let mut out = String::new();
    write_value(&mut out, value, style, 0);
    out
}

fn indent(out: &mut String, level: usize) {
    for _ in 0..level {
        out.push_str("  ");
    }
}

fn write_value(out: &mut String, value: &Value, style: JsonStyle, level: usize) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&number(n)),
        Value::String(s) => write_string(out, s, style.escape_slashes),
        Value::Array(items) => {
            out.push('[');
            if style.pretty {
                out.push('\n');
                if items.is_empty() {
                    out.push('\n');
                }
                for (i, v) in items.iter().enumerate() {
                    indent(out, level + 1);
                    write_value(out, v, style, level + 1);
                    if i + 1 < items.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
                indent(out, level);
            } else {
                for (i, v) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_value(out, v, style, level + 1);
                }
            }
            out.push(']');
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            if style.pretty {
                out.push('\n');
                if keys.is_empty() {
                    out.push('\n');
                }
                for (i, k) in keys.iter().enumerate() {
                    indent(out, level + 1);
                    write_string(out, k, style.escape_slashes);
                    out.push_str(" : ");
                    write_value(out, &map[*k], style, level + 1);
                    if i + 1 < keys.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
                indent(out, level);
            } else {
                for (i, k) in keys.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_string(out, k, style.escape_slashes);
                    out.push(':');
                    write_value(out, &map[*k], style, level + 1);
                }
            }
            out.push('}');
        }
    }
}

fn write_string(out: &mut String, s: &str, escape_slashes: bool) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '/' if escape_slashes => out.push_str("\\/"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn number(n: &Number) -> String {
    if let Some(i) = n.as_i64() {
        return i.to_string();
    }
    if let Some(u) = n.as_u64() {
        return u.to_string();
    }
    swift_double(n.as_f64().unwrap_or(0.0))
}

/// A `Double` as `JSONEncoder` writes it (Swift's `description`, without a trailing `.0`): shortest digits that
/// read back to the same value, in plain notation from 1e-4 to 2^53, in exponent notation outside (`1e-05`, `1e+16`).
pub fn swift_double(v: f64) -> String {
    if v == 0.0 {
        return if v.is_sign_negative() { "-0".into() } else { "0".into() };
    }
    if !v.is_finite() {
        // JSONEncoder refuses these; the core never writes them.
        return "0".into();
    }
    let a = v.abs();
    // Shortest digits that read back to `v`. When two candidates of that length are equally close, Swift keeps the
    // even one: `{:.N$e}` rounds the exact value half to even, Ryu (`{:e}`) does not always.
    let shortest = format!("{v:e}");
    let (m0, _) = shortest.split_once('e').unwrap_or((&shortest, "0"));
    let digits = m0.chars().filter(char::is_ascii_digit).count();
    let even = format!("{v:.prec$e}", prec = digits.saturating_sub(1));
    let s = if even.parse::<f64>() == Ok(v) { even } else { shortest };
    let (mantissa, exp) = s.split_once('e').unwrap_or((&s, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    if (1e-4..=9_007_199_254_740_992.0).contains(&a) {
        return plain(mantissa, exp);
    }
    let sign = if exp < 0 { '-' } else { '+' };
    format!("{mantissa}e{sign}{:02}", exp.abs())
}

/// "-1.2345" with exponent 2 → "-123.45"; no trailing ".0".
fn plain(mantissa: &str, exp: i32) -> String {
    let (sign, m) = match mantissa.strip_prefix('-') {
        Some(m) => ("-", m),
        None => ("", mantissa),
    };
    let digits: String = m.chars().filter(char::is_ascii_digit).collect();
    let point = 1 + exp; // position of the decimal point in `digits`
    let body = if point <= 0 {
        format!("0.{}{digits}", "0".repeat((-point) as usize))
    } else if point as usize >= digits.len() {
        format!("{digits}{}", "0".repeat(point as usize - digits.len()))
    } else {
        format!("{}.{}", &digits[..point as usize], &digits[point as usize..])
    };
    format!("{sign}{body}")
}

// ── Tolerant reading ─────────────────────────────────────────────────────────────────────────────────────────

/// A UUID as Swift writes it: upper case, with hyphens.
pub fn uuid_string(id: &Uuid) -> String {
    id.hyphenated().encode_upper(&mut Uuid::encode_buffer()).to_string()
}

/// `UUID(uuidString:)`: 36 characters with hyphens, any case. Other forms are refused, as in Swift.
pub fn parse_uuid(s: &str) -> Option<Uuid> {
    let b = s.as_bytes();
    if b.len() != 36 || [8, 13, 18, 23].iter().any(|&i| b[i] != b'-') {
        return None;
    }
    Uuid::parse_str(s).ok()
}

pub(crate) fn get_str(map: &Map<String, Value>, key: &str) -> Option<String> {
    map.get(key).and_then(Value::as_str).map(str::to_string)
}

pub(crate) fn get_bool(map: &Map<String, Value>, key: &str) -> Option<bool> {
    map.get(key).and_then(Value::as_bool)
}

pub(crate) fn get_f64(map: &Map<String, Value>, key: &str) -> Option<f64> {
    map.get(key).and_then(Value::as_f64)
}

/// `Int` from JSON: an integer, or a number with no fractional part (`3.0`, `1e2`), as `JSONDecoder` accepts.
pub(crate) fn get_int(map: &Map<String, Value>, key: &str) -> Option<i64> {
    let v = map.get(key)?;
    if let Some(i) = v.as_i64() {
        return Some(i);
    }
    let f = v.as_f64()?;
    (f.fract() == 0.0 && f.abs() < 9.2e18).then_some(f as i64)
}

pub(crate) fn get_uuid(map: &Map<String, Value>, key: &str) -> Option<Uuid> {
    map.get(key).and_then(Value::as_str).and_then(parse_uuid)
}

pub(crate) fn get_date(map: &Map<String, Value>, key: &str) -> Option<Timestamp> {
    map.get(key).and_then(Value::as_str).and_then(Timestamp::parse_iso8601)
}

/// An optional field (`decodeIfPresent`): absent or null is `Ok(None)`, a value of the wrong type is an error.
pub(crate) fn opt<T>(map: &Map<String, Value>, key: &str, read: impl Fn(&Value) -> Option<T>) -> Result<Option<T>, ()> {
    match map.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => read(v).map(Some).ok_or(()),
    }
}

pub(crate) fn date_value(t: Timestamp) -> Value {
    Value::String(t.to_iso8601())
}

pub(crate) fn f64_value(v: f64) -> Value {
    Number::from_f64(v).map(Value::Number).unwrap_or(Value::Null)
}
