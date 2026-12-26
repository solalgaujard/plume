//! Numbers, durations and dates for the screen (Swift `Formats`, French only there; English added).

use crate::date::{Calendar, Timestamp};
use crate::lang::Lang;
use crate::unicode as u;

/// Non-breaking space (between a number and its unit).
pub const NBSP: &str = "\u{00A0}";
/// Narrow non-breaking space (French thousands separator).
pub const NNBSP: &str = "\u{202F}";

/// "113 707" in French (narrow non-breaking space between thousands), "113,707" in English.
pub fn count(n: i64, lang: Lang) -> String {
    let sep = match lang {
        Lang::Fr => NNBSP,
        Lang::En => ",",
    };
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push_str(sep);
        }
        out.push(c);
    }
    if n < 0 {
        format!("-{out}")
    } else {
        out
    }
}

/// A large number in words: "980", "12 400", "1,2 million", "3 millions" (English: "1.2 million", "3 million").
pub fn compact(n: i64, lang: Lang) -> String {
    if n < 1_000_000 {
        return count(n, lang);
    }
    let m = (n as f64 / 100_000.0).round() / 10.0;
    let whole = m == m.round();
    let text = if whole {
        format!("{}", m as i64)
    } else {
        let s = format!("{m:.1}");
        match lang {
            Lang::Fr => s.replace('.', ","),
            Lang::En => s,
        }
    };
    let unit = match lang {
        Lang::Fr => {
            if m >= 2.0 {
                "millions"
            } else {
                "million"
            }
        }
        Lang::En => "million",
    };
    format!("{text}{NBSP}{unit}")
}

/// "1 dictée", "0 dictée", "2 dictées": in French the plural starts at 2; in English at anything but 1.
pub fn plural(n: i64, one: &str, many: &str, lang: Lang) -> String {
    let word = match lang {
        Lang::Fr => {
            if n >= 2 {
                many
            } else {
                one
            }
        }
        Lang::En => {
            if n == 1 {
                one
            } else {
                many
            }
        }
    };
    format!("{}{NBSP}{word}", count(n, lang))
}

/// Spoken duration: "12 s", "1 min 30", "2 min", "1 h 05".
pub fn duration(seconds: f64) -> String {
    let s = (seconds.round() as i64).max(0);
    if s < 60 {
        return format!("{s}{NBSP}s");
    }
    if s < 3600 {
        let rest = s % 60;
        return if rest == 0 {
            format!("{}{NBSP}min", s / 60)
        } else {
            format!("{}{NBSP}min{NBSP}{rest:02}", s / 60)
        };
    }
    format!("{}{NBSP}h{NBSP}{:02}", s / 3600, (s % 3600) / 60)
}

/// Time saved, in minutes: "12 min", "35 h 10".
pub fn saved(minutes: f64) -> String {
    let m = (minutes.round() as i64).max(0);
    if m >= 60 {
        format!("{}{NBSP}h{NBSP}{:02}", m / 60, m % 60)
    } else {
        format!("{m}{NBSP}min")
    }
}

/// Wait after the dictation: "0,7 s" (English "0.7 s").
pub fn latency(seconds: f64, lang: Lang) -> String {
    let s = format!("{:.1}", seconds.max(0.0));
    let s = match lang {
        Lang::Fr => s.replace('.', ","),
        Lang::En => s,
    };
    format!("{s}{NBSP}s")
}

/// Time of day: "03:29".
pub fn time(date: Timestamp, calendar: &Calendar) -> String {
    let c = calendar.components(date);
    format!("{:02}:{:02}", c.hour, c.minute)
}

const MONTHS_FR: [&str; 12] =
    ["janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre", "décembre"];
const MONTHS_EN: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const WEEKDAYS_FR: [&str; 7] = ["dimanche", "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi"];
const WEEKDAYS_EN: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// Title of a day in the history: "Aujourd'hui", "Hier", "Lundi 30 novembre", with the year if it differs.
pub fn day_title(date: Timestamp, now: Timestamp, calendar: &Calendar, lang: Lang) -> String {
    let delta = calendar.days_between(date, now);
    if delta == 0 {
        return lang.pick("Aujourd'hui", "Today").into();
    }
    if delta == 1 {
        return lang.pick("Hier", "Yesterday").into();
    }
    let c = calendar.components(date);
    let same_year = c.year == calendar.components(now).year;
    let s = match lang {
        Lang::Fr => {
            let base = format!("{} {} {}", WEEKDAYS_FR[c.weekday as usize], c.day, MONTHS_FR[(c.month - 1) as usize]);
            if same_year {
                base
            } else {
                format!("{base} {}", c.year)
            }
        }
        Lang::En => {
            let base = format!("{}, {} {}", WEEKDAYS_EN[c.weekday as usize], MONTHS_EN[(c.month - 1) as usize], c.day);
            if same_year {
                base
            } else {
                format!("{base}, {}", c.year)
            }
        }
    };
    u::capitalize_first(&s)
}

/// Short date: "18 octobre", "18 octobre 2025" if the year differs (English "October 18", "October 18, 2025").
pub fn short_date(date: Timestamp, now: Timestamp, calendar: &Calendar, lang: Lang) -> String {
    let c = calendar.components(date);
    let same_year = c.year == calendar.components(now).year;
    match lang {
        Lang::Fr => {
            let base = format!("{} {}", c.day, MONTHS_FR[(c.month - 1) as usize]);
            if same_year {
                base
            } else {
                format!("{base} {}", c.year)
            }
        }
        Lang::En => {
            let base = format!("{} {}", MONTHS_EN[(c.month - 1) as usize], c.day);
            if same_year {
                base
            } else {
                format!("{base}, {}", c.year)
            }
        }
    }
}

/// Date and time of a recent event: "aujourd'hui à 03:29", "hier à 18:02", "le 12 novembre à 09:15".
pub fn moment(date: Timestamp, now: Timestamp, calendar: &Calendar, lang: Lang) -> String {
    let delta = calendar.days_between(date, now);
    let t = time(date, calendar);
    match (delta, lang) {
        (0, Lang::Fr) => format!("aujourd'hui à {t}"),
        (0, Lang::En) => format!("today at {t}"),
        (1, Lang::Fr) => format!("hier à {t}"),
        (1, Lang::En) => format!("yesterday at {t}"),
        (_, Lang::Fr) => format!("le {} à {t}", short_date(date, now, calendar, lang)),
        (_, Lang::En) => format!("on {} at {t}", short_date(date, now, calendar, lang)),
    }
}

/// Text folded for search: no case, no accents.
pub fn folded(s: &str) -> String {
    u::fold_diacritics(s).to_lowercase()
}
