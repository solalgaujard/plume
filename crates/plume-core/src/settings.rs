//! The settings, kept in `settings.json`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::hotkey::Hotkey;
use crate::lang::{is_european, Lang};
use crate::learner::is_name_like;
use crate::{defaults, files};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Appearance {
    System,
    Light,
    Dark,
}

/// What cleans a text up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Engine {
    /// The local rules only.
    Off,
    /// Claude through the Claude Code CLI, with the user's subscription.
    ClaudeCode,
    /// Claude through an API key.
    Claude,
    /// A model server on this machine.
    Local,
}

impl Engine {
    pub fn name(self, lang: Lang) -> &'static str {
        match self {
            Engine::Off => lang.pick("Règles", "Rules"),
            Engine::ClaudeCode => lang.pick("Claude (abonnement)", "Claude (subscription)"),
            Engine::Claude => lang.pick("Claude (clé API)", "Claude (API key)"),
            Engine::Local => lang.pick("Modèle local", "Local model"),
        }
    }
}

/// The kind of writing, from the app in front.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Style {
    Code,
    Chat,
    Email,
    Neutral,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InterfaceLanguage {
    System,
    Fr,
    En,
}

impl InterfaceLanguage {
    /// The language to show, given the system's ("fr-FR").
    pub fn resolve(self, locale: &str) -> Lang {
        match self {
            InterfaceLanguage::Fr => Lang::Fr,
            InterfaceLanguage::System if locale.starts_with("fr") => Lang::Fr,
            _ => Lang::En,
        }
    }
}

/// A correction of the dictionary: written `to` whenever `from` is heard.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WordFix {
    pub id: Uuid,
    pub from: String,
    pub to: String,
    /// Learned by Plume, so it can be forgotten; and how: "retouche", "historique", "revue".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub learned: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

impl WordFix {
    pub fn new(from: impl Into<String>, to: impl Into<String>) -> WordFix {
        WordFix { id: Uuid::new_v4(), from: from.into(), to: to.into(), learned: None, source: None }
    }
}

/// A voice shortcut: say the trigger, the text is written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snippet {
    pub id: Uuid,
    pub trigger: String,
    pub text: String,
}

/// The style of an app, known by its bundle identifier on macOS and by its program on Windows ("code.exe").
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppRule {
    pub id: Uuid,
    #[serde(rename = "bundleID")]
    pub bundle_id: String,
    pub name: String,
    pub style: Style,
}

/// The spoken language is recognised by itself, among the European ones.
pub const AUTO: &str = "auto";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub hotkey: Hotkey,
    pub appearance: Appearance,
    /// `AUTO`, or the code of a language outside Europe ("ja").
    pub language: String,
    pub interface_language: InterfaceLanguage,
    /// Engine of the faithful tone; and of the professional tone and the command mode.
    pub engine: Engine,
    pub polish_engine: Engine,
    /// Per style: whether the AI is used, and whether it writes in a professional tone.
    pub ai_for_style: BTreeMap<Style, bool>,
    pub polish_for_style: BTreeMap<Style, bool>,
    #[serde(rename = "localURL")]
    pub local_url: String,
    pub local_model: String,
    /// The names to spell this way, and the corrections.
    pub vocabulary: Vec<String>,
    pub fixes: Vec<WordFix>,
    pub snippets: Vec<Snippet>,
    pub app_rules: Vec<AppRule>,
    #[serde(rename = "microphoneUID", skip_serializing_if = "Option::is_none")]
    pub microphone_uid: Option<String>,
    pub sounds: bool,
    /// Lowers the sound of the machine during a dictation.
    pub duck_volume: bool,
    /// Writes a space before the text when it follows a word.
    pub smart_spacing: bool,
    /// Gives the clipboard back after the insertion.
    pub keep_clipboard: bool,
    pub spoken_commands: bool,
    /// Learns from the corrections made by hand; and from a daily review by Claude.
    pub auto_learn: bool,
    pub auto_review: bool,
    /// The pill shows the words while they are spoken.
    pub live_words: bool,
    /// The pill stays as a thin line between two dictations.
    pub idle_pill: bool,
    /// Installs the new versions of Plume by itself.
    pub auto_update: bool,
    /// Version of the default words already added to the dictionary.
    pub seeded_defaults: u32,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            hotkey: Hotkey::available()[0],
            appearance: Appearance::System,
            language: AUTO.into(),
            interface_language: InterfaceLanguage::System,
            // No text leaves the machine unless the person asks for it.
            engine: Engine::Off,
            polish_engine: Engine::Off,
            // Code and prompts: what is said is what is wanted, at once.
            ai_for_style: BTreeMap::from([(Style::Code, false), (Style::Chat, true), (Style::Email, true), (Style::Neutral, true)]),
            polish_for_style: BTreeMap::from([(Style::Email, true)]),
            local_url: "http://127.0.0.1:11434/v1/chat/completions".into(),
            local_model: String::new(),
            vocabulary: defaults::vocabulary(),
            fixes: defaults::fixes(),
            snippets: Vec::new(),
            app_rules: defaults::app_rules(),
            microphone_uid: None,
            sounds: true,
            duck_volume: true,
            smart_spacing: true,
            keep_clipboard: true,
            spoken_commands: true,
            auto_learn: true,
            auto_review: false,
            live_words: true,
            idle_pill: true,
            auto_update: true,
            seeded_defaults: defaults::VERSION,
        }
    }
}

impl Settings {
    /// Reads a file key by key: one that is missing or makes no sense takes its default. Also says whether everything
    /// was understood. `None`: this is not a settings file.
    pub fn decode(data: &[u8]) -> Option<(Settings, bool)> {
        let file: Map<String, Value> = serde_json::from_slice(data).ok()?;
        let mut whole = true;
        let mut settings = serde_json::to_value(Settings::default()).ok()?;
        for (key, value) in file {
            let before = settings.as_object_mut()?.insert(key.clone(), value);
            if Settings::deserialize(&settings).is_err() {
                whole = false;
                settings.as_object_mut()?.insert(key, before.unwrap_or_default());
            }
        }
        let mut settings: Settings = serde_json::from_value(settings).ok()?;
        // Earlier versions asked for European languages by name, one or several ("fr+en").
        if settings.language.split('+').any(is_european) {
            settings.language = AUTO.into();
        }
        Some((settings, whole))
    }

    /// These settings with some keys changed, as the interface asks for it.
    pub fn patched(&self, changes: Map<String, Value>) -> Result<Settings, serde_json::Error> {
        let mut all = serde_json::to_value(self)?;
        if let Some(all) = all.as_object_mut() {
            all.extend(changes);
        }
        serde_json::from_value(all)
    }

    pub fn polish(&self, style: Style) -> bool {
        self.polish_for_style.get(&style).copied().unwrap_or(false)
    }

    pub fn engine_for(&self, style: Style) -> Engine {
        if self.polish(style) { self.polish_engine } else { self.engine }
    }

    pub fn ai_enabled(&self, style: Style) -> bool {
        self.ai_for_style.get(&style).copied().unwrap_or(true) && self.engine_for(style) != Engine::Off
    }

    /// Adds learned corrections; what looks like a name joins the vocabulary. Returns the words that are new.
    ///
    /// A word of the language heard for a name ("sonnet" for "Sonnet") only teaches the name: corrected everywhere, it
    /// would spoil the texts where the word is meant. `names::restore` finds the name again when the ear hesitates.
    pub fn learn(&mut self, fixes: &[WordFix], source: &str, is_ordinary: &dyn Fn(&str) -> bool) -> Vec<String> {
        let mut learned = Vec::new();
        for fix in fixes {
            let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
            let known = self.fixes.iter().any(|known| same(&known.from, &fix.from));
            let means_something = is_name_like(&fix.to) && !fix.from.contains(' ') && is_ordinary(&fix.from);
            let new_fix = !known && !same(&fix.from, &fix.to) && !means_something;
            let new_name = is_name_like(&fix.to) && !self.vocabulary.contains(&fix.to);
            if new_fix {
                self.fixes.insert(0, WordFix { learned: Some(true), source: Some(source.into()), ..fix.clone() });
            }
            if new_name {
                self.vocabulary.insert(0, fix.to.clone());
            }
            if new_fix || new_name {
                learned.push(fix.to.clone());
            }
        }
        learned
    }

    /// Forgets a learned correction, and its word when no other correction needs it.
    pub fn unlearn(&mut self, from: Option<&str>, to: &str) {
        self.fixes.retain(|fix| fix.learned != Some(true) || Some(fix.from.as_str()) != from || fix.to != to);
        if !self.fixes.iter().any(|fix| fix.to == to) && !defaults::vocabulary().iter().any(|word| word == to) {
            self.vocabulary.retain(|word| word != to);
        }
    }
}

/// The settings and their file, written at every change.
#[derive(Debug)]
pub struct SettingsStore {
    settings: Arc<Settings>,
    file: PathBuf,
}

impl SettingsStore {
    pub fn open(folder: &Path) -> SettingsStore {
        let file = folder.join("settings.json");
        let settings = match fs::read(&file) {
            Err(_) => Settings::default(),
            Ok(data) => {
                let (mut settings, whole) = Settings::decode(&data).unwrap_or_else(|| (Settings::default(), false));
                if !whole {
                    files::set_aside(&file);
                }
                if settings.seeded_defaults < defaults::VERSION {
                    let known: Vec<String> = settings.vocabulary.iter().map(|w| w.to_lowercase()).collect();
                    settings.vocabulary.extend(defaults::vocabulary().into_iter().filter(|w| !known.contains(&w.to_lowercase())));
                    settings.seeded_defaults = defaults::VERSION;
                }
                settings
            }
        };
        SettingsStore { settings: Arc::new(settings), file }
    }

    pub fn settings(&self) -> Arc<Settings> {
        self.settings.clone()
    }

    pub fn set(&mut self, settings: Settings) {
        self.settings = Arc::new(settings);
        files::write(&self.file, &serde_json::to_vec_pretty(&*self.settings).unwrap_or_default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(json: &str) -> (Settings, bool) {
        Settings::decode(json.as_bytes()).unwrap()
    }

    #[test]
    fn a_key_that_makes_no_sense_takes_its_default_and_the_others_stay() {
        let (settings, whole) = decode(r#"{"engine":"apple","appearance":"dark","sounds":false,"vocabulary":["Zorglub"],"unknown":42}"#);
        assert!(!whole);
        assert_eq!((settings.engine, settings.appearance, settings.sounds), (Engine::Off, Appearance::Dark, false));
        assert_eq!(settings.vocabulary, ["Zorglub"]);
        assert!(Settings::decode(b"[1]").is_none());
    }

    #[test]
    fn a_file_of_an_earlier_version_is_read_whole() {
        let old = r#"{"aiForStyle":{"code":false},"appRules":[{"bundleID":"com.a","id":"6F2A7C1E-0B1D-4C55-9C0A-1B2C3D4E5F60","name":"A","style":"code"}],"fixes":[{"from":"a","id":"6F2A7C1E-0B1D-4C55-9C0A-1B2C3D4E5F60","learned":true,"source":"revue","to":"B"}],"hotkey":"rightOption","language":"fr+en","localURL":"http://x","microphoneUID":"BuiltIn","seededDefaults":2,"transcriptionModel":"auto"}"#;
        let (settings, whole) = decode(old);
        assert!(whole);
        assert_eq!((settings.hotkey, settings.language.as_str()), (Hotkey::RightOption, AUTO));
        assert_eq!((settings.fixes[0].to.as_str(), settings.app_rules[0].bundle_id.as_str(), settings.local_url.as_str()), ("B", "com.a", "http://x"));
        assert_eq!(decode(r#"{"language":"ja"}"#).0.language, "ja");
    }

    #[test]
    fn the_ai_leaves_code_alone_and_polishes_emails() {
        let settings = Settings { engine: Engine::ClaudeCode, polish_engine: Engine::ClaudeCode, ..Settings::default() };
        assert!(!settings.ai_enabled(Style::Code) && settings.ai_enabled(Style::Chat));
        assert!(settings.polish(Style::Email) && !settings.polish(Style::Chat));
        let off = Settings { engine: Engine::Off, ..settings };
        assert!(!off.ai_enabled(Style::Chat) && off.ai_enabled(Style::Email));
        assert!([Style::Code, Style::Chat, Style::Email, Style::Neutral].iter().all(|style| !Settings::default().ai_enabled(*style)));
    }

    #[test]
    fn what_is_learned_can_be_forgotten() {
        let mut settings = Settings { vocabulary: vec!["Contoso".into()], fixes: Vec::new(), ..Settings::default() };
        let learn = |settings: &mut Settings, from: &str, to: &str| settings.learn(&[WordFix::new(from, to)], "retouche", &|word| word == "sonné");
        assert_eq!(learn(&mut settings, "Elixo", "Helixo"), ["Helixo"]);
        assert_eq!(settings.vocabulary, ["Helixo", "Contoso"]);
        assert_eq!((settings.fixes[0].source.as_deref(), settings.fixes[0].learned), (Some("retouche"), Some(true)));
        assert!(learn(&mut settings, "elixo", "Helixo").is_empty() && learn(&mut settings, "contoso", "Contoso").is_empty());
        // An ordinary word is a correction, not a name.
        assert_eq!(learn(&mut settings, "sprompt", "prompt"), ["prompt"]);
        assert_eq!(settings.vocabulary, ["Helixo", "Contoso"]);
        settings.unlearn(Some("Elixo"), "Helixo");
        assert_eq!((&settings.vocabulary, settings.fixes.len()), (&vec!["Contoso".to_string()], 1));
        // A word of the language teaches the name and stays itself elsewhere.
        assert_eq!(learn(&mut settings, "sonné", "Sonnet"), ["Sonnet"]);
        assert_eq!((settings.vocabulary[0].as_str(), settings.fixes.len()), ("Sonnet", 1));
    }

    #[test]
    fn new_default_words_join_an_older_dictionary_once() {
        let folder = std::env::temp_dir().join(format!("plume-settings-{}", Uuid::new_v4()));
        fs::create_dir_all(&folder).unwrap();
        let write = |json: &str| fs::write(folder.join("settings.json"), json).unwrap();
        write(r#"{"vocabulary":["Zorglub","github"],"seededDefaults":1}"#);
        let mut store = SettingsStore::open(&folder);
        assert_eq!(store.settings().vocabulary.len(), defaults::vocabulary().len() + 1);
        store.set(Settings { vocabulary: vec!["Zorglub".into()], ..(*store.settings()).clone() });
        assert_eq!(SettingsStore::open(&folder).settings().vocabulary, ["Zorglub"]);
        write("not json");
        assert_eq!(SettingsStore::open(&folder).settings().vocabulary, defaults::vocabulary());
        assert!(fs::read_dir(&folder).unwrap().flatten().any(|f| f.file_name().to_string_lossy().contains("unreadable")));
    }
}
