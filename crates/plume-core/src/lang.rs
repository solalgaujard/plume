//! Language of what the user reads, and the operating system Plume runs on.

/// Language of the labels and messages shown to the user (the Swift app was French only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Lang {
    #[default]
    Fr,
    En,
}

impl Lang {
    /// Language of the AI clean-up prompts for a dictation in this spoken language (`"fr"`, `"en"`, `"de"`…):
    /// the French prompt, tuned by hand on measurements, for French; the English one otherwise.
    /// Pass the language actually used for the chunk (the one picked among several, or the detected one).
    pub fn for_dictation(spoken: &str) -> Lang {
        if spoken.trim().eq_ignore_ascii_case("fr") {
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
