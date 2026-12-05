//! The state of the running app, shared by the windows, the menu bar and the dictation controller, and the
//! JSON it gives to the interface (the shapes are those of `ui/src/backend/contract.ts`).

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard};

use plume_core::date::{Calendar, Timestamp};
use plume_core::history::HistoryStore;
use plume_core::lang::{Lang, Os};
use plume_core::log::Log;
use plume_core::persistence::Persistence;
use plume_core::settings::{Engine, Settings, SettingsStore, TranscriptionModel};
use plume_core::whisper_state::WhisperState;
use plume_core::{review, vocabulary_rank};
use plume_engine::cleanup::LlmSource;
use plume_engine::llm::{self, ClaudeApiLlm, ClaudeCodeLlm, Llm, LocalLlm};
use plume_engine::models::{Model, ModelStore};
use plume_engine::recordings::Recordings;
use plume_engine::transcriber::Transcriber;
use plume_platform::{Hotkey, InputListener, Permission, PermissionKind};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::controller::Msg;
use crate::paths::Paths;
use crate::pill::Pill;

pub const CONTRACT_VERSION: u32 = 1;
const KEYRING_SERVICE: &str = "Plume";
const KEYRING_USER: &str = "anthropic";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    Idle = 0,
    Listening = 1,
    Processing = 2,
}

pub struct Plume {
    pub app: AppHandle,
    pub os: Os,
    pub paths: Paths,
    pub log: Log,
    pub calendar: Calendar,
    pub locale: String,
    pub settings: Mutex<SettingsStore>,
    pub history: Mutex<HistoryStore>,
    pub review: Mutex<review::State>,
    pub review_running: AtomicBool,
    pub transcriber: Arc<Transcriber>,
    pub transcription: Mutex<WhisperState>,
    /// The model in memory, and the model `auto` settled on for this machine.
    pub loaded_model: Mutex<Option<Model>>,
    pub auto_model: Mutex<Model>,
    /// `auto` already stepped down to a lighter model on this machine: it does not step up again by itself.
    pub auto_settled: AtomicBool,
    /// Counts the calls to `setup::prepare`: only the latest one keeps running.
    pub prepare_run: std::sync::atomic::AtomicU64,
    /// Seconds of audio transcribed per second, measured on this machine, per model.
    pub speeds: Mutex<HashMap<&'static str, f64>>,
    pub models: ModelStore,
    pub recordings: Recordings,
    pub control: Mutex<Option<Sender<Msg>>>,
    pub activity: AtomicU8,
    pub listener: Mutex<Option<InputListener>>,
    /// Stage timings of the last dictations, most recent first.
    pub timings: Mutex<VecDeque<Value>>,
    pub pill: Pill,
    /// Whisper only reads about fifty words: (the vocabulary this order was computed for, the order).
    pub prompt_vocabulary: Mutex<(Vec<String>, Vec<String>)>,
}

pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Plume {
    pub fn settings(&self) -> Settings {
        lock(&self.settings).settings().clone()
    }

    /// Language of the interface: the user's choice, or the system's.
    pub fn lang(&self) -> Lang {
        lock(&self.settings).settings().interface_language.resolve(&self.locale)
    }

    pub fn activity(&self) -> Activity {
        match self.activity.load(Ordering::Relaxed) {
            1 => Activity::Listening,
            2 => Activity::Processing,
            _ => Activity::Idle,
        }
    }

    pub fn send(&self, message: Msg) {
        if let Some(control) = lock(&self.control).as_ref() {
            let _ = control.send(message);
        }
    }

    pub fn emit(&self, event: &str, payload: Value) {
        let _ = self.app.emit(event, payload);
    }

    pub fn hotkey(&self) -> Hotkey {
        Hotkey::for_this_system(self.settings().hotkey.raw())
    }

    /// The vocabulary in the order Whisper should read it: the words that come back in recent dictations first.
    pub fn vocabulary_for_whisper(&self, vocabulary: &[String]) -> Vec<String> {
        let ranked = lock(&self.prompt_vocabulary);
        if ranked.0 == vocabulary {
            ranked.1.clone()
        } else {
            vocabulary.to_vec()
        }
    }

    /// Recomputes that order in the background after a dictation.
    pub fn refresh_vocabulary_rank(self: &Arc<Self>) {
        let vocabulary = self.settings().vocabulary;
        if vocabulary.len() <= vocabulary_rank::PROMPT_SIZE {
            return;
        }
        let texts: Vec<String> = lock(&self.history).items().iter().take(300).map(|e| e.text.clone()).collect();
        let plume = self.clone();
        std::thread::spawn(move || {
            let order = vocabulary_rank::ordered(&vocabulary, &texts);
            *lock(&plume.prompt_vocabulary) = (vocabulary, order);
        });
    }

    // -----------------------------------------------------------------------------------------------------------
    // Models
    // -----------------------------------------------------------------------------------------------------------

    /// The model the settings ask for (`auto`: the one settled on for this machine).
    pub fn wanted_model(&self) -> Model {
        match self.settings().transcription_model {
            TranscriptionModel::Auto => *lock(&self.auto_model),
            TranscriptionModel::Large => Model::LargeTurbo,
            TranscriptionModel::Medium => Model::Small,
            TranscriptionModel::Small => Model::Base,
        }
    }

    // -----------------------------------------------------------------------------------------------------------
    // Secrets
    // -----------------------------------------------------------------------------------------------------------

    pub fn api_key(&self) -> Option<String> {
        keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER).ok()?.get_password().ok().filter(|k| !k.is_empty())
    }

    pub fn set_api_key(&self, key: &str) -> Result<(), String> {
        let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER).map_err(|e| e.to_string())?;
        if key.is_empty() {
            match entry.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(e) => Err(e.to_string()),
            }
        } else {
            entry.set_password(key).map_err(|e| e.to_string())
        }
    }

    /// A neutral folder to run the Claude Code CLI from, so that it loads no project.
    pub fn claude_work_dir(&self) -> PathBuf {
        self.paths.data.join("claude-neutre")
    }

    // -----------------------------------------------------------------------------------------------------------
    // JSON for the interface
    // -----------------------------------------------------------------------------------------------------------

    pub fn permission(&self, kind: PermissionKind) -> bool {
        plume_platform::permission(kind) == Permission::Granted
    }

    pub fn status_json(&self) -> Value {
        let transcription = match &*lock(&self.transcription) {
            WhisperState::Loading => json!({ "state": "loading" }),
            WhisperState::Downloading { percent } => json!({ "state": "downloading", "percent": percent }),
            WhisperState::Ready => json!({ "state": "ready" }),
            WhisperState::Failed(message) => json!({ "state": "failed", "message": message }),
        };
        let mut permissions = json!({ "microphone": self.permission(PermissionKind::Microphone) });
        if self.os == Os::MacOS {
            permissions["accessibility"] = json!(self.permission(PermissionKind::Accessibility));
        }
        json!({
            "permissions": permissions,
            "transcription": transcription,
            "hotkeyActive": lock(&self.listener).is_some(),
            "activity": match self.activity() {
                Activity::Idle => "idle",
                Activity::Listening => "listening",
                Activity::Processing => "processing",
            },
        })
    }

    pub fn emit_status(&self) {
        self.emit("status_changed", self.status_json());
    }

    pub fn glass(&self) -> bool {
        crate::glass::available()
    }

    pub fn hotkey_tokens(hotkey: Hotkey) -> (Vec<&'static str>, &'static str) {
        match hotkey {
            Hotkey::Fn => (vec!["fn"], "ctrl"),
            Hotkey::RightOption => (vec!["rightOption"], "ctrl"),
            Hotkey::RightCommand => (vec!["rightCommand"], "ctrl"),
            Hotkey::RightControl if cfg!(target_os = "macos") => (vec!["rightControl"], "option"),
            Hotkey::RightControl => (vec!["rightControl"], "shift"),
            Hotkey::CtrlWin => (vec!["ctrl", "win"], "shift"),
        }
    }

    pub fn system_json(&self) -> Value {
        let mac = self.os == Os::MacOS;
        let hotkeys: Vec<Value> = Hotkey::available()
            .iter()
            .map(|h| {
                let (keys, command) = Self::hotkey_tokens(*h);
                json!({ "id": h.key(), "keys": keys, "commandModifier": command })
            })
            .collect();
        let speeds = lock(&self.speeds);
        let models: Vec<Value> = Model::ALL
            .iter()
            .map(|m| {
                json!({
                    "id": m.key(),
                    "installed": self.models.has(&m.file()),
                    "sizeMB": m.file().size / 1_000_000,
                    "speed": speeds.get(m.key()),
                })
            })
            .collect();
        let microphones: Vec<Value> =
            plume_engine::audio::input_devices().into_iter().map(|d| json!({ "uid": d.id, "name": d.name })).collect();
        json!({
            "platform": if mac { "macos" } else { "windows" },
            "osVersion": plume_platform::os_version(),
            "version": env!("CARGO_PKG_VERSION"),
            "locale": self.locale,
            "glass": self.glass(),
            "shortcuts": {
                "primary": if mac { "cmd" } else { "ctrl" },
                "pasteLast": if mac { json!(["ctrl", "cmd", "V"]) } else { json!(["alt", "shift", "V"]) },
                "cancel": ["escape"],
            },
            "hotkeys": hotkeys,
            "permissions": if mac { json!(["microphone", "accessibility"]) } else { json!(["microphone"]) },
            "microphones": microphones,
            "models": models,
            "autoModel": lock(&self.auto_model).key(),
            "recordingsKept": self.recordings.list().len(),
            "launchAtLogin": crate::commands::launch_at_login(&self.app),
            "claudeCode": llm::claude_binary().is_some(),
            "apiKeySet": self.api_key().is_some(),
        })
    }

    pub fn emit_system(&self) {
        self.emit("system_changed", self.system_json());
    }

    pub fn stats_json(&self) -> Value {
        let history = lock(&self.history);
        json!({
            "lifetime": history.stats().to_json(),
            "today": history.today(Timestamp::now(), &self.calendar).to_json(),
        })
    }

    pub fn review_json(&self) -> Value {
        json!({ "state": lock(&self.review).to_json(), "running": self.review_running.load(Ordering::Relaxed) })
    }

    pub fn state_json(&self) -> Value {
        let settings = self.settings().to_json();
        let history: Vec<Value> = lock(&self.history).items().iter().map(|e| e.to_json()).collect();
        json!({
            "contract": CONTRACT_VERSION,
            "system": self.system_json(),
            "status": self.status_json(),
            "settings": settings,
            "history": history,
            "stats": self.stats_json(),
            "review": self.review_json(),
        })
    }

    pub fn save_review(&self) {
        let text = lock(&self.review).to_json_string();
        Persistence::new(self.log.clone()).write(text.as_bytes(), &self.paths.data.join("revue.json"));
        self.emit("review_changed", self.review_json());
    }
}

/// The language models behind the engines of the settings.
pub struct Llms {
    pub plume: std::sync::Weak<Plume>,
}

impl LlmSource for Llms {
    fn llm(&self, engine: Engine, settings: &Settings) -> Option<Box<dyn Llm>> {
        let plume = self.plume.upgrade()?;
        match engine {
            Engine::Off => None,
            Engine::ClaudeCode => {
                llm::claude_binary()?;
                Some(Box::new(ClaudeCodeLlm::for_dictation(plume.claude_work_dir())))
            }
            Engine::Claude => plume.api_key().map(|key| Box::new(ClaudeApiLlm::new(key)) as Box<dyn Llm>),
            Engine::Local => Some(Box::new(LocalLlm { url: settings.local_url.clone(), model: settings.local_model.clone() })),
        }
    }
}

/// The shared state, from a Tauri handle.
pub fn plume(app: &AppHandle) -> Arc<Plume> {
    app.state::<Arc<Plume>>().inner().clone()
}

/// Local time for the names of days, archives and recordings.
pub fn local_calendar() -> Calendar {
    use chrono::{Local, Offset, TimeZone};
    Calendar::from_fn(|t: Timestamp| {
        Local.timestamp_opt(t.unix() as i64, 0).single().map(|d| d.offset().fix().local_minus_utc() as i64).unwrap_or(0)
    })
}
