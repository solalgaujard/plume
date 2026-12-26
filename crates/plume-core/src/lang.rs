//! Language of what the user reads, and the operating system Plume runs on.

/// Language of the labels and messages shown to the user (the Swift app was French only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Lang {
    #[default]
    Fr,
    En,
}

impl Lang {
    /// Language of the AI prompts for a dictated text: the French ones when it is in French, else the English ones.
    pub fn of_text(text: &str) -> Lang {
        // Frequent in French and rare elsewhere: neither "la", which Spanish has, nor "du", which German has.
        const FRENCH: &str = " je j tu il elle on nous vous c ça est et un une au aux dans avec pour pas qui mais ou où faut fait les ce cette sur mon mes moi toi oui ouais là y ne n qu été être comme plus très ";
        let lower = text.to_lowercase();
        let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
        let french = words.iter().filter(|w| FRENCH.contains(&format!(" {w} "))).count();
        if french * 8 >= words.len().max(1) {
            Lang::Fr
        } else {
            Lang::En
        }
    }

    /// Picks one of `fr`/`en` from a BCP 47 locale (`"fr-FR"` → French; anything else → English).
    pub fn from_locale(locale: &str) -> Lang {
        if locale.to_ascii_lowercase().starts_with("fr") {
            Lang::Fr
        } else {
            Lang::En
        }
    }

    /// Picks the French or the English string.
    pub fn pick<'a>(self, fr: &'a str, en: &'a str) -> &'a str {
        match self {
            Lang::Fr => fr,
            Lang::En => en,
        }
    }
}

/// Operating system, for the values that differ between systems (hotkeys, app identifiers).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Os {
    MacOS,
    Windows,
    Linux,
}

impl Os {
    /// The system this crate was compiled for (a compile-time constant, not a system call).
    pub const fn current() -> Os {
        if cfg!(target_os = "macos") {
            Os::MacOS
        } else if cfg!(target_os = "windows") {
            Os::Windows
        } else {
            Os::Linux
        }
    }
}

/// Languages the default speech model recognises by itself.
const EUROPEAN: [&str; 25] = [
    "bg", "cs", "da", "de", "el", "en", "es", "et", "fi", "fr", "hr", "hu", "it", "lt", "lv", "mt", "nl", "pl", "pt", "ro", "ru", "sk", "sl", "sv", "uk",
];

pub fn is_european(code: &str) -> bool {
    EUROPEAN.contains(&code)
}
