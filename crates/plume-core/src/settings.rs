//! Settings (`settings.json`) and their parts, as the Swift app reads and writes them (Swift `Settings.swift`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};
use uuid::Uuid;

use crate::date::Timestamp;
use crate::hotkey::Hotkey;
use crate::json::{self, get_bool, get_str, get_uuid, opt, JsonStyle};
use crate::lang::{Lang, Os};
use crate::learner;
use crate::log::Cat;
use crate::persistence::Persistence;

macro_rules! string_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident = $raw:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum $name { $($variant),+ }
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];
            /// The value written in the JSON files.
            pub fn raw(self) -> &'static str { match self { $($name::$variant => $raw),+ } }
            pub fn from_raw(s: &str) -> Option<$name> { match s { $($raw => Some($name::$variant),)+ _ => None } }
        }
        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> { s.serialize_str(self.raw()) }
        }
        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let s = String::deserialize(d)?;
                $name::from_raw(&s).ok_or_else(|| serde::de::Error::custom(format!("unknown value {s:?}")))
            }
        }
    };
}
pub(crate) use string_enum;

string_enum! {
    /// Theme of the app: the system's, or a chosen one.
    Appearance { System = "system", Light = "light", Dark = "dark" }
}

impl Appearance {
    pub fn label(self, lang: Lang) -> &'static str {
        match self {
            Appearance::System => lang.pick("Système", "System"),
            Appearance::Light => lang.pick("Clair", "Light"),
            Appearance::Dark => lang.pick("Sombre", "Dark"),
        }
    }

    /// The theme actually shown, given the system's.
    pub fn is_dark(self, system_is_dark: bool) -> bool {
        match self {
            Appearance::System => system_is_dark,
            Appearance::Light => false,
            Appearance::Dark => true,
        }
    }

    /// One-gesture toggle: switch to the other theme than the one shown. If that theme is the system's, go back to
    /// "System" rather than freezing a choice.
    pub fn toggled(self, system_is_dark: bool) -> Appearance {
        let want_dark = !self.is_dark(system_is_dark);
        if want_dark == system_is_dark {
            return Appearance::System;
        }
        if want_dark {
            Appearance::Dark
        } else {
            Appearance::Light
        }
    }
}

string_enum! {
    /// AI clean-up engine. Apple Intelligence was removed on 2026-12-03: an old "apple" value reads as the default.
    Engine { Off = "off", ClaudeCode = "claudeCode", Claude = "claude", Local = "local" }
}

impl Engine {
    pub fn label(self, lang: Lang) -> &'static str {
        match self {
            Engine::Off => lang.pick("Sans IA (règles seulement)", "No AI (rules only)"),
            Engine::ClaudeCode => lang.pick("Claude Haiku, par ton abonnement", "Claude Haiku, with your subscription"),
            Engine::Claude => lang.pick("Claude Haiku, par clé API", "Claude Haiku, with an API key"),
            Engine::Local => lang.pick("Modèle local (Ollama, LM Studio)", "Local model (Ollama, LM Studio)"),
        }
    }

    pub fn short(self, lang: Lang) -> &'static str {
        match self {
            Engine::Off => lang.pick("Désactivé", "Off"),
            Engine::ClaudeCode => lang.pick("Claude (abonnement)", "Claude (subscription)"),
            Engine::Claude => lang.pick("Claude (clé API)", "Claude (API key)"),
            Engine::Local => lang.pick("Modèle local", "Local model"),
        }
    }
}

string_enum! {
    /// Writing style, chosen from the app in front.
    Style { Code = "code", Chat = "chat", Email = "email", Neutral = "neutral" }
}

impl Style {
    pub fn label(self, lang: Lang) -> &'static str {
        match self {
            Style::Code => lang.pick("Code et IA (VS Code, terminal, Claude)", "Code and AI (VS Code, terminal, Claude)"),
            Style::Chat => lang.pick("Messages (WhatsApp, Slack)", "Messages (WhatsApp, Slack)"),
            Style::Email => lang.pick("Emails", "Emails"),
            Style::Neutral => lang.pick("Neutre (le reste)", "Neutral (everything else)"),
        }
    }

    pub fn short(self, lang: Lang) -> &'static str {
        match self {
            Style::Code => "Code",
            Style::Chat => "Messages",
            Style::Email => "Email",
            Style::Neutral => lang.pick("Neutre", "Neutral"),
        }
    }

    /// Name of the style, for the "AI and tone" page.
    pub fn title(self, lang: Lang) -> &'static str {
        match self {
            Style::Code => lang.pick("Code et IA", "Code and AI"),
            Style::Chat => "Messages",
            Style::Email => "Emails",
            Style::Neutral => lang.pick("Tout le reste", "Everything else"),
        }
    }

    /// Example apps, for the "AI and tone" page.
    pub fn examples(self, lang: Lang) -> &'static str {
        match self {
            Style::Code => "VS Code, terminal, Claude",
            Style::Chat => "WhatsApp, Slack, Messages",
            Style::Email => "Mail, Gmail, Outlook",
            Style::Neutral => lang.pick("Notes, documents, navigateur", "Notes, documents, browser"),
        }
    }
}

/// What the AI does with a dictation, per style: nothing, a faithful clean-up, or a polished rewrite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tone {
    None,
    Faithful,
    Polished,
}

impl Tone {
    pub const ALL: &'static [Tone] = &[Tone::None, Tone::Faithful, Tone::Polished];

    pub fn raw(self) -> &'static str {
        match self {
            Tone::None => "none",
            Tone::Faithful => "faithful",
            Tone::Polished => "polished",
        }
    }

    pub fn label(self, lang: Lang) -> &'static str {
        match self {
            Tone::None => lang.pick("Sans IA", "No AI"),
            Tone::Faithful => lang.pick("Fidèle", "Faithful"),
            Tone::Polished => lang.pick("Plus pro", "More professional"),
        }
    }
}

string_enum! {
    /// Language of the interface (new in Plume 2): the system's, or a chosen one.
    InterfaceLanguage { System = "system", Fr = "fr", En = "en" }
}

impl InterfaceLanguage {
    /// The language to show, given the system's locale (BCP 47, e.g. "fr-FR").
    pub fn resolve(self, system_locale: &str) -> Lang {
        match self {
            InterfaceLanguage::System => Lang::from_locale(system_locale),
            InterfaceLanguage::Fr => Lang::Fr,
            InterfaceLanguage::En => Lang::En,
        }
    }
}

string_enum! {
    /// Size tier of the Whisper model (new in Plume 2). `Auto` lets the engine choose from this machine's measured
    /// speed; the engine maps each tier to a model file.
    TranscriptionModel { Auto = "auto", Large = "large", Medium = "medium", Small = "small" }
}

/// A correction of the dictionary.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WordFix {
    pub id: Uuid,
    pub from: String,
    pub to: String,
    /// Learned automatically (retouch, history or review): can be undone.
    pub learned: Option<bool>,
    /// Where it was learned: "retouche", "historique", "revue".
    pub source: Option<String>,
}

impl WordFix {
    pub fn new(from: impl Into<String>, to: impl Into<String>, learned: Option<bool>, source: Option<String>) -> WordFix {
        WordFix { id: Uuid::new_v4(), from: from.into(), to: to.into(), learned, source }
    }

    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("id".into(), Value::String(json::uuid_string(&self.id)));
        m.insert("from".into(), Value::String(self.from.clone()));
        m.insert("to".into(), Value::String(self.to.clone()));
        if let Some(l) = self.learned {
            m.insert("learned".into(), Value::Bool(l));
        }
        if let Some(s) = &self.source {
            m.insert("source".into(), Value::String(s.clone()));
        }
        Value::Object(m)
    }

    /// Strict, like Swift's synthesized decoding: `id`, `from`, `to` required; `learned`, `source` optional.
    pub fn from_json(v: &Value) -> Option<WordFix> {
        let m = v.as_object()?;
        Some(WordFix {
            id: get_uuid(m, "id")?,
            from: get_str(m, "from")?,
            to: get_str(m, "to")?,
            learned: opt(m, "learned", Value::as_bool).ok()?,
            source: opt(m, "source", |v| v.as_str().map(str::to_string)).ok()?,
        })
    }
}

/// A voice shortcut: a spoken trigger replaced by a text.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Snippet {
    pub id: Uuid,
    pub trigger: String,
    pub text: String,
}

impl Snippet {
    pub fn new(trigger: impl Into<String>, text: impl Into<String>) -> Snippet {
        Snippet { id: Uuid::new_v4(), trigger: trigger.into(), text: text.into() }
    }

    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("id".into(), Value::String(json::uuid_string(&self.id)));
        m.insert("trigger".into(), Value::String(self.trigger.clone()));
        m.insert("text".into(), Value::String(self.text.clone()));
        Value::Object(m)
    }

    pub fn from_json(v: &Value) -> Option<Snippet> {
        let m = v.as_object()?;
        Some(Snippet { id: get_uuid(m, "id")?, trigger: get_str(m, "trigger")?, text: get_str(m, "text")? })
    }
}

/// The style of an app. The JSON key stays `bundleID`; its value is an app identifier for the system: the bundle
/// identifier on macOS, the executable name in lower case on Windows and Linux (`code.exe`, `code`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AppRule {
    pub id: Uuid,
    pub bundle_id: String,
    pub name: String,
    pub style: Style,
}

impl AppRule {
    pub fn new(bundle_id: impl Into<String>, name: impl Into<String>, style: Style) -> AppRule {
        AppRule { id: Uuid::new_v4(), bundle_id: bundle_id.into(), name: name.into(), style }
    }

    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("id".into(), Value::String(json::uuid_string(&self.id)));
        m.insert("bundleID".into(), Value::String(self.bundle_id.clone()));
        m.insert("name".into(), Value::String(self.name.clone()));
        m.insert("style".into(), Value::String(self.style.raw().into()));
        Value::Object(m)
    }

    pub fn from_json(v: &Value) -> Option<AppRule> {
        let m = v.as_object()?;
        Some(AppRule {
            id: get_uuid(m, "id")?,
            bundle_id: get_str(m, "bundleID")?,
            name: get_str(m, "name")?,
            style: Style::from_raw(m.get("style")?.as_str()?)?,
        })
    }
}

/// All the settings (`settings.json`).
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub hotkey: Hotkey,
    /// Theme of the window and menus (the dictation pill keeps its colours).
    pub appearance: Appearance,
    /// "fr", "en", "de"… or "auto", or several joined by "+" ("fr+en").
    pub language: String,
    /// Engine of the faithful tone.
    pub engine: Engine,
    /// Engine of the "more professional" tone and of command mode (quality).
    pub polish_engine: Engine,
    /// AI clean-up on or off, per style (key = `Style::raw`). Code: Whisper alone is enough, and instant.
    pub ai_for_style: BTreeMap<String, bool>,
    pub vocabulary: Vec<String>,
    pub fixes: Vec<WordFix>,
    pub snippets: Vec<Snippet>,
    pub app_rules: Vec<AppRule>,
    pub sounds: bool,
    pub duck_volume: bool,
    pub microphone_uid: Option<String>,
    pub smart_spacing: bool,
    pub keep_clipboard: bool,
    pub spoken_commands: bool,
    pub local_url: String,
    pub local_model: String,
    /// "More professional" tone per style: rephrases lightly, keeping the voice (emails by default).
    pub polish_for_style: BTreeMap<String, bool>,
    /// Learn the words corrected by hand just after a dictation.
    pub auto_learn: bool,
    /// Small pill always visible at the bottom of the screen.
    pub idle_pill: bool,
    /// Daily review of the dictations by Claude, which enriches the dictionary.
    pub auto_review: bool,
    /// Version of the defaults already poured into the dictionary (to add new ones without overwriting).
    pub seeded_defaults: i64,
    /// New in Plume 2 (JSON key `transcriptionModel`).
    pub transcription_model: TranscriptionModel,
    /// New in Plume 2 (JSON key `interfaceLanguage`).
    pub interface_language: InterfaceLanguage,
}

impl Default for Settings {
    /// The defaults of the system this crate runs on (identical to the Swift app's on macOS).
    fn default() -> Settings {
        Settings::defaults_for(Os::current())
    }
}

impl Settings {
    /// The defaults for a system: the hotkey and the app rules differ.
    pub fn defaults_for(os: Os) -> Settings {
        Settings {
            hotkey: Hotkey::default_for(os),
            appearance: Appearance::System,
            language: "fr".into(),
            engine: Engine::ClaudeCode,
            polish_engine: Engine::ClaudeCode,
            ai_for_style: [("code", false), ("chat", true), ("email", true), ("neutral", true)]
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect(),
            vocabulary: Defaults::vocabulary(),
            fixes: Defaults::fixes(),
            snippets: vec![],
            app_rules: Defaults::app_rules(os),
            sounds: true,
            duck_volume: true,
            microphone_uid: None,
            smart_spacing: true,
            keep_clipboard: true,
            spoken_commands: true,
            local_url: "http://127.0.0.1:8179/v1/chat/completions".into(),
            local_model: "local".into(),
            polish_for_style: [("email".to_string(), true)].into_iter().collect(),
            auto_learn: true,
            idle_pill: true,
            auto_review: true,
            seeded_defaults: Defaults::VERSION,
            transcription_model: TranscriptionModel::Auto,
            interface_language: InterfaceLanguage::System,
        }
    }

    pub fn polish(&self, style: Style) -> bool {
        self.polish_for_style.get(style.raw()).copied().unwrap_or(false)
    }

    pub fn engine_for(&self, style: Style) -> Engine {
        if self.polish(style) {
            self.polish_engine
        } else {
            self.engine
        }
    }

    pub fn ai_enabled(&self, style: Style) -> bool {
        self.ai_for_style.get(style.raw()).copied().unwrap_or(true) && self.engine_for(style) != Engine::Off
    }

    pub fn tone(&self, style: Style) -> Tone {
        if !self.ai_for_style.get(style.raw()).copied().unwrap_or(true) {
            return Tone::None;
        }
        if self.polish(style) {
            Tone::Polished
        } else {
            Tone::Faithful
        }
    }

    pub fn set_tone(&mut self, tone: Tone, style: Style) {
        self.ai_for_style.insert(style.raw().into(), tone != Tone::None);
        // "No AI" keeps the faithful or polished choice for the day the AI comes back.
        if tone != Tone::None {
            self.polish_for_style.insert(style.raw().into(), tone == Tone::Polished);
        }
    }

    /// Adds learned corrections; what looks like a name also joins the vocabulary given to Whisper.
    /// Returns what is new (to say it on screen).
    pub fn learn(&mut self, new_fixes: &[WordFix], source: &str) -> Vec<String> {
        let mut added = vec![];
        for f in new_fixes {
            let mut f = f.clone();
            f.learned = Some(true);
            f.source = Some(source.to_string());
            let mut is_new = false;
            let from_low = crate::unicode::lowercased(&f.from);
            if from_low != crate::unicode::lowercased(&f.to)
                && !self.fixes.iter().any(|x| crate::unicode::lowercased(&x.from) == from_low)
            {
                self.fixes.insert(0, f.clone());
                is_new = true;
            }
            // A corrected common word stays a plain correction: room in Whisper's prompt is limited.
            if learner::is_name_like(&f.to) && !self.vocabulary.contains(&f.to) {
                self.vocabulary.insert(0, f.to.clone());
                is_new = true;
            }
            if is_new {
                added.push(f.to);
            }
        }
        added
    }

    // ── JSON ────────────────────────────────────────────────────────────────────────────────────────────────

    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        let bools = |map: &BTreeMap<String, bool>| {
            Value::Object(map.iter().map(|(k, v)| (k.clone(), Value::Bool(*v))).collect())
        };
        m.insert("hotkey".into(), Value::String(self.hotkey.raw().into()));
        m.insert("appearance".into(), Value::String(self.appearance.raw().into()));
        m.insert("language".into(), Value::String(self.language.clone()));
        m.insert("engine".into(), Value::String(self.engine.raw().into()));
        m.insert("polishEngine".into(), Value::String(self.polish_engine.raw().into()));
        m.insert("aiForStyle".into(), bools(&self.ai_for_style));
        m.insert("vocabulary".into(), Value::Array(self.vocabulary.iter().cloned().map(Value::String).collect()));
        m.insert("fixes".into(), Value::Array(self.fixes.iter().map(WordFix::to_json).collect()));
        m.insert("snippets".into(), Value::Array(self.snippets.iter().map(Snippet::to_json).collect()));
        m.insert("appRules".into(), Value::Array(self.app_rules.iter().map(AppRule::to_json).collect()));
        m.insert("sounds".into(), Value::Bool(self.sounds));
        m.insert("duckVolume".into(), Value::Bool(self.duck_volume));
        if let Some(uid) = &self.microphone_uid {
            m.insert("microphoneUID".into(), Value::String(uid.clone()));
        }
        m.insert("smartSpacing".into(), Value::Bool(self.smart_spacing));
        m.insert("keepClipboard".into(), Value::Bool(self.keep_clipboard));
        m.insert("spokenCommands".into(), Value::Bool(self.spoken_commands));
        m.insert("localURL".into(), Value::String(self.local_url.clone()));
        m.insert("localModel".into(), Value::String(self.local_model.clone()));
        m.insert("polishForStyle".into(), bools(&self.polish_for_style));
        m.insert("autoLearn".into(), Value::Bool(self.auto_learn));
        m.insert("idlePill".into(), Value::Bool(self.idle_pill));
        m.insert("autoReview".into(), Value::Bool(self.auto_review));
        m.insert("seededDefaults".into(), Value::from(self.seeded_defaults));
        m.insert("transcriptionModel".into(), Value::String(self.transcription_model.raw().into()));
        m.insert("interfaceLanguage".into(), Value::String(self.interface_language.raw().into()));
        Value::Object(m)
    }

    /// `settings.json` as the Swift app writes it (pretty, sorted keys, `\/` escaped).
    pub fn to_json_string(&self) -> String {
        json::to_string(&self.to_json(), JsonStyle::PRETTY)
    }

    /// Tolerant reading: a missing key, or a value of the wrong type, takes its default (the defaults of `os`).
    /// `None` only if the document is not a JSON object.
    pub fn from_json(v: &Value, os: Os) -> Option<Settings> {
        let m = v.as_object()?;
        let d = Settings::defaults_for(os);
        let list = |key: &str| m.get(key).and_then(Value::as_array);
        let bool_map = |key: &str, fallback: &BTreeMap<String, bool>| -> BTreeMap<String, bool> {
            match m.get(key).and_then(Value::as_object) {
                Some(o) => o
                    .iter()
                    .map(|(k, v)| v.as_bool().map(|b| (k.clone(), b)))
                    .collect::<Option<BTreeMap<_, _>>>()
                    .unwrap_or_else(|| fallback.clone()),
                None => fallback.clone(),
            }
        };
        let enum_of = |key: &str| m.get(key).and_then(Value::as_str);
        Some(Settings {
            hotkey: enum_of("hotkey").and_then(Hotkey::from_raw).unwrap_or(d.hotkey),
            appearance: enum_of("appearance").and_then(Appearance::from_raw).unwrap_or(d.appearance),
            language: get_str(m, "language").unwrap_or(d.language),
            engine: enum_of("engine").and_then(Engine::from_raw).unwrap_or(d.engine),
            polish_engine: enum_of("polishEngine").and_then(Engine::from_raw).unwrap_or(d.polish_engine),
            ai_for_style: bool_map("aiForStyle", &d.ai_for_style),
            vocabulary: list("vocabulary")
                .and_then(|a| a.iter().map(|v| v.as_str().map(str::to_string)).collect::<Option<Vec<_>>>())
                .unwrap_or(d.vocabulary),
            fixes: list("fixes").and_then(|a| a.iter().map(WordFix::from_json).collect()).unwrap_or(d.fixes),
            snippets: list("snippets").and_then(|a| a.iter().map(Snippet::from_json).collect()).unwrap_or(d.snippets),
            app_rules: list("appRules").and_then(|a| a.iter().map(AppRule::from_json).collect()).unwrap_or(d.app_rules),
            sounds: get_bool(m, "sounds").unwrap_or(d.sounds),
            duck_volume: get_bool(m, "duckVolume").unwrap_or(d.duck_volume),
            microphone_uid: get_str(m, "microphoneUID").or(d.microphone_uid),
            smart_spacing: get_bool(m, "smartSpacing").unwrap_or(d.smart_spacing),
            keep_clipboard: get_bool(m, "keepClipboard").unwrap_or(d.keep_clipboard),
            spoken_commands: get_bool(m, "spokenCommands").unwrap_or(d.spoken_commands),
            local_url: get_str(m, "localURL").unwrap_or(d.local_url),
            local_model: get_str(m, "localModel").unwrap_or(d.local_model),
            polish_for_style: bool_map("polishForStyle", &d.polish_for_style),
            auto_learn: get_bool(m, "autoLearn").unwrap_or(d.auto_learn),
            idle_pill: get_bool(m, "idlePill").unwrap_or(d.idle_pill),
            auto_review: get_bool(m, "autoReview").unwrap_or(d.auto_review),
            // A file written before the defaults were versioned: version 0, so the defaults are poured in.
            seeded_defaults: json::get_int(m, "seededDefaults").unwrap_or(0),
            transcription_model: enum_of("transcriptionModel")
                .and_then(TranscriptionModel::from_raw)
                .unwrap_or(d.transcription_model),
            interface_language: enum_of("interfaceLanguage")
                .and_then(InterfaceLanguage::from_raw)
                .unwrap_or(d.interface_language),
        })
    }

    /// Reads `settings.json` bytes (`None`: not JSON, or not an object).
    pub fn decode(data: &[u8], os: Os) -> Option<Settings> {
        let v: Value = serde_json::from_slice(data).ok()?;
        Settings::from_json(&v, os)
    }
}

impl serde::Serialize for Settings {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.to_json().serialize(s)
    }
}

impl<'de> serde::Deserialize<'de> for Settings {
    /// Tolerant, with the defaults of the system this crate was built for.
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        Settings::from_json(&v, Os::current()).ok_or_else(|| serde::de::Error::custom("settings: not an object"))
    }
}

/// Default values of the dictionary and of the app rules.
pub struct Defaults;

impl Defaults {
    /// Version of the defaults. Plume 2 starts a new, neutral base: version 1.
    pub const VERSION: i64 = 1;

    /// Product names Whisper often misspells.
    pub fn vocabulary() -> Vec<String> {
        ["Claude", "Claude Code", "ChatGPT", "OpenAI", "Anthropic", "Whisper", "GitHub", "VS Code", "WhatsApp", "Slack"]
            .iter()
            .map(|s| s.to_string())
            .collect()
    }

    /// Generic corrections of those names.
    pub fn fixes() -> Vec<WordFix> {
        [
            ("Cloud Code", "Claude Code"),
            ("Chat GPT", "ChatGPT"),
            ("Open AI", "OpenAI"),
            ("Git Hub", "GitHub"),
            ("Whats App", "WhatsApp"),
        ]
        .iter()
        .map(|(f, t)| WordFix::new(*f, *t, None, None))
        .collect()
    }

    /// No snippets by default: voice shortcuts are personal.
    pub fn snippets() -> Vec<Snippet> {
        vec![]
    }

    /// Default style of the common apps, for a system.
    pub fn app_rules(os: Os) -> Vec<AppRule> {
        let list: &[(&str, &str, Style)] = match os {
            Os::MacOS => &[
                ("com.microsoft.VSCode", "Visual Studio Code", Style::Code),
                ("com.todesktop.230313mzl4w4u92", "Cursor", Style::Code),
                ("com.google.antigravity", "Antigravity", Style::Code),
                ("com.apple.Terminal", "Terminal", Style::Code),
                ("com.googlecode.iterm2", "iTerm", Style::Code),
                ("com.mitchellh.ghostty", "Ghostty", Style::Code),
                ("dev.warp.Warp-Stable", "Warp", Style::Code),
                ("com.anthropic.claudefordesktop", "Claude", Style::Code),
                ("com.openai.chat", "ChatGPT", Style::Code),
                ("com.openai.codex", "Codex", Style::Code),
                ("net.whatsapp.WhatsApp", "WhatsApp", Style::Chat),
                ("com.apple.MobileSMS", "Messages", Style::Chat),
                ("com.tinyspeck.slackmacgap", "Slack", Style::Chat),
                ("ru.keepcoder.Telegram", "Telegram", Style::Chat),
                ("com.hnc.Discord", "Discord", Style::Chat),
                ("com.tencent.xinWeChat", "WeChat", Style::Chat),
                ("com.apple.mail", "Mail", Style::Email),
                ("com.microsoft.Outlook", "Outlook", Style::Email),
                ("com.readdle.smartemail-Mac", "Spark", Style::Email),
            ],
            Os::Windows => &[
                ("code.exe", "Visual Studio Code", Style::Code),
                ("cursor.exe", "Cursor", Style::Code),
                ("antigravity.exe", "Antigravity", Style::Code),
                ("windowsterminal.exe", "Windows Terminal", Style::Code),
                ("powershell.exe", "PowerShell", Style::Code),
                ("pwsh.exe", "PowerShell 7", Style::Code),
                ("cmd.exe", "Command Prompt", Style::Code),
                ("warp.exe", "Warp", Style::Code),
                ("claude.exe", "Claude", Style::Code),
                ("chatgpt.exe", "ChatGPT", Style::Code),
                ("codex.exe", "Codex", Style::Code),
                ("whatsapp.exe", "WhatsApp", Style::Chat),
                ("slack.exe", "Slack", Style::Chat),
                ("telegram.exe", "Telegram", Style::Chat),
                ("discord.exe", "Discord", Style::Chat),
                ("weixin.exe", "WeChat", Style::Chat),
                ("ms-teams.exe", "Microsoft Teams", Style::Chat),
                ("outlook.exe", "Outlook", Style::Email),
                ("olk.exe", "Outlook (new)", Style::Email),
                ("thunderbird.exe", "Thunderbird", Style::Email),
            ],
            Os::Linux => &[
                ("code", "Visual Studio Code", Style::Code),
                ("cursor", "Cursor", Style::Code),
                ("gnome-terminal-server", "Terminal", Style::Code),
                ("konsole", "Konsole", Style::Code),
                ("ghostty", "Ghostty", Style::Code),
                ("warp-terminal", "Warp", Style::Code),
                ("slack", "Slack", Style::Chat),
                ("telegram-desktop", "Telegram", Style::Chat),
                ("discord", "Discord", Style::Chat),
                ("thunderbird", "Thunderbird", Style::Email),
            ],
        };
        list.iter().map(|(b, n, s)| AppRule::new(*b, *n, *s)).collect()
    }

    /// Browsers: the style comes from the window title (Gmail, WhatsApp Web, Claude…).
    pub fn browsers(os: Os) -> &'static [&'static str] {
        match os {
            Os::MacOS => &[
                "com.google.Chrome",
                "com.apple.Safari",
                "company.thebrowser.Browser",
                "org.mozilla.firefox",
                "com.brave.Browser",
                "com.microsoft.edgemac",
                "ai.perplexity.comet",
                "com.operasoftware.Opera",
            ],
            Os::Windows => &[
                "chrome.exe",
                "msedge.exe",
                "firefox.exe",
                "brave.exe",
                "opera.exe",
                "arc.exe",
                "vivaldi.exe",
                "comet.exe",
            ],
            Os::Linux => &["chrome", "chromium", "firefox", "brave", "opera", "vivaldi"],
        }
    }

    /// Words of a browser window title, and the style they mean.
    pub const TITLE_KEYWORDS: &'static [(&'static str, Style)] = &[
        ("gmail", Style::Email),
        ("outlook", Style::Email),
        ("mail", Style::Email),
        ("whatsapp", Style::Chat),
        ("messenger", Style::Chat),
        ("slack", Style::Chat),
        ("discord", Style::Chat),
        ("telegram", Style::Chat),
        ("claude", Style::Code),
        ("chatgpt", Style::Code),
        ("github", Style::Code),
        ("gemini", Style::Code),
        ("perplexity", Style::Code),
    ];
}

// ── Store ────────────────────────────────────────────────────────────────────────────────────────────────────

/// The settings and their file. Every change is written at once (Swift `SettingsStore`).
#[derive(Debug)]
pub struct SettingsStore {
    s: Settings,
    /// `None`: in memory only (tests, previews).
    file: Option<PathBuf>,
    persistence: Persistence,
}

impl SettingsStore {
    /// In memory, with these settings.
    pub fn in_memory(settings: Settings) -> SettingsStore {
        SettingsStore { s: settings, file: None, persistence: Persistence::read_only() }
    }

    /// On disk: `settings.json` of the given folder, read with the defaults of `os`.
    pub fn open(folder: &Path, os: Os, persistence: Persistence) -> SettingsStore {
        let file = folder.join(crate::persistence::DataFolder::SETTINGS);
        let decoded = std::fs::read(&file).ok().and_then(|d| Settings::decode(&d, os));
        let s = match decoded {
            Some(mut decoded) => {
                if decoded.seeded_defaults < Defaults::VERSION {
                    // New default words and corrections, without touching what the user changed.
                    for w in Defaults::vocabulary() {
                        if !decoded.vocabulary.contains(&w) {
                            decoded.vocabulary.push(w);
                        }
                    }
                    for f in Defaults::fixes() {
                        let low = crate::unicode::lowercased(&f.from);
                        if !decoded.fixes.iter().any(|x| crate::unicode::lowercased(&x.from) == low) {
                            decoded.fixes.push(f);
                        }
                    }
                    decoded.seeded_defaults = Defaults::VERSION;
                }
                decoded
            }
            None => {
                if file.exists() && !persistence.is_read_only() {
                    let backup = folder.join(format!("settings.illisible-{}.json", Timestamp::now().0 as i64));
                    let _ = std::fs::copy(&file, &backup);
                    persistence.log().error(
                        Cat::App,
                        "Unreadable settings: defaults used, old file kept",
                        &[("copy", backup.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())],
                    );
                }
                Settings::defaults_for(os)
            }
        };
        SettingsStore { s, file: Some(file), persistence }
    }

    pub fn settings(&self) -> &Settings {
        &self.s
    }

    /// Replaces the settings and writes them.
    pub fn set(&mut self, s: Settings) {
        self.s = s;
        self.save();
    }

    /// Changes the settings and writes them.
    pub fn update(&mut self, change: impl FnOnce(&mut Settings)) {
        change(&mut self.s);
        self.save();
    }

    fn save(&self) {
        let Some(file) = &self.file else { return };
        self.persistence.write(self.s.to_json_string().as_bytes(), file);
    }

    /// Adds learned corrections and their words to Whisper's vocabulary. Returns the new words.
    pub fn learn(&mut self, fixes: &[WordFix], source: &str) -> Vec<String> {
        let mut copy = self.s.clone();
        let added = copy.learn(fixes, source);
        if !added.is_empty() {
            self.set(copy);
        }
        if !fixes.is_empty() {
            let list = fixes.iter().map(|f| format!("{}→{}", f.from, f.to)).collect::<Vec<_>>().join(", ");
            self.persistence.log().info(
                Cat::Learn,
                "Learned",
                &[("source", source.to_string()), ("corrections", list), ("new_words", added.len().to_string())],
            );
        }
        added
    }

    /// Undoes a learning: the correction and, if it was added with it, the vocabulary word.
    pub fn unlearn(&mut self, from: Option<&str>, to: &str) {
        let mut s = self.s.clone();
        if let Some(from) = from {
            let low = crate::unicode::lowercased(from);
            s.fixes.retain(|f| !(f.learned == Some(true) && crate::unicode::lowercased(&f.from) == low && f.to == to));
        }
        if !s.fixes.iter().any(|f| f.to == to) && !Defaults::vocabulary().iter().any(|w| w == to) {
            s.vocabulary.retain(|w| w != to);
        }
        self.set(s);
        self.persistence
            .log()
            .info(Cat::Learn, "Learning undone", &[("from", from.unwrap_or("").to_string()), ("to", to.to_string())]);
    }
}
