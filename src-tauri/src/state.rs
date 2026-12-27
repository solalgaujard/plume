//! What the parts of the app share, and what the interface sees of it (`ui/src/backend/contract.ts`).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{DateTime, Utc};
use plume_core::history::{History, HistoryEntry};
use plume_core::hotkey::{Hotkey, HotkeyMachine};
use plume_core::settings::{Engine, Settings, SettingsStore, AUTO};
use plume_core::{review, Lang};
use plume_engine::cleanup::LlmSource;
use plume_engine::llm::{self, ClaudeApiLlm, ClaudeCodeLlm, Llm, LocalLlm};
use plume_engine::models::{Model, ModelStore, OTHER_LANGUAGES};
use plume_engine::recordings::Recordings;
use plume_engine::transcriber::Transcriber;
use plume_platform::{InputListener, Permission, PermissionKind};
use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::Update;
use uuid::Uuid;

use crate::controller::Msg;
use crate::paths::Paths;
use crate::pill::Pill;
use crate::setup::Readiness;

const REVIEW: &str = "revue.json";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Activity {
    #[default]
    Idle,
    Listening,
    Processing,
}

/// Seconds spent in each step of a dictation.
#[derive(Clone, Debug, Serialize)]
pub struct Timing {
    pub id: Uuid,
    pub date: DateTime<Utc>,
    pub audio: f64,
    pub transcription: f64,
    pub ai: f64,
    pub total: f64,
}

pub struct Plume {
    pub app: AppHandle,
    pub paths: Paths,
    /// Language of the system ("fr-FR").
    pub locale: String,
    settings: Mutex<SettingsStore>,
    pub history: Mutex<History>,
    pub review: Mutex<review::State>,
    pub review_running: AtomicBool,
    pub transcriber: Arc<Transcriber>,
    pub models: ModelStore,
    pub readiness: Mutex<Readiness>,
    /// Counts the calls to `setup::prepare`: only the last one goes on.
    pub preparations: AtomicU64,
    pub recordings: Recordings,
    /// The same one for all the dictations: it can be ready before it is asked.
    claude_code: Arc<ClaudeCodeLlm>,
    /// To the thread that conducts the dictations.
    pub control: Sender<Msg>,
    pub activity: Mutex<Activity>,
    /// Files being transcribed.
    pub reading: AtomicUsize,
    /// What the dictation key means, press after press; and the listener that reads it.
    pub keys: Mutex<HotkeyMachine>,
    pub listener: Mutex<Option<InputListener>>,
    /// A new version, ready to be installed.
    pub update: Mutex<Option<Update>>,
    /// Of the last dictations, most recent first.
    pub timings: Mutex<VecDeque<Timing>>,
    pub pill: Pill,
}

pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The shared state, from any handle of the app.
pub fn plume(app: &AppHandle) -> Arc<Plume> {
    app.state::<Arc<Plume>>().inner().clone()
}

impl Plume {
    pub fn new(app: &AppHandle, paths: Paths, control: Sender<Msg>) -> Plume {
        let data = &paths.data;
        let review = std::fs::read(data.join(REVIEW)).ok().and_then(|data| serde_json::from_slice(&data).ok());
        Plume {
            app: app.clone(),
            locale: plume_platform::system_locale(),
            settings: Mutex::new(SettingsStore::open(data)),
            history: Mutex::new(History::open(data)),
            review: Mutex::new(review.unwrap_or_default()),
            review_running: AtomicBool::default(),
            transcriber: Arc::default(),
            models: ModelStore::new(data.join("models")),
            readiness: Mutex::new(Readiness::Ready),
            preparations: AtomicU64::default(),
            recordings: Recordings::new(data.join("enregistrements")),
            claude_code: Arc::new(ClaudeCodeLlm::for_dictation(paths.neutral())),
            control,
            activity: Mutex::default(),
            reading: AtomicUsize::default(),
            keys: Mutex::default(),
            listener: Mutex::default(),
            update: Mutex::default(),
            timings: Mutex::default(),
            pill: Pill::new(app.clone()),
            paths,
        }
    }

    pub fn send(&self, message: Msg) {
        let _ = self.control.send(message);
    }

    pub fn emit(&self, event: &str, payload: impl Serialize + Clone) {
        let _ = self.app.emit(event, payload);
    }

    // Settings

    pub fn settings(&self) -> Arc<Settings> {
        lock(&self.settings).settings()
    }

    /// Changes the settings, writes them and tells the interface, when something really changed.
    pub fn change_settings<T>(&self, change: impl FnOnce(&mut Settings) -> T) -> T {
        let mut store = lock(&self.settings);
        let mut settings = (*store.settings()).clone();
        let result = change(&mut settings);
        if settings != *store.settings() {
            store.set(settings);
            self.emit("settings_changed", &*store.settings());
        }
        result
    }

    /// Language of the interface.
    pub fn lang(&self) -> Lang {
        self.settings().interface_language.resolve(&self.locale)
    }

    pub fn hotkey(&self) -> Hotkey {
        self.settings().hotkey.on_this_system()
    }

    pub fn api_key(&self) -> Option<String> {
        api_key_entry().ok()?.get_password().ok().filter(|key| !key.is_empty())
    }

    pub fn set_api_key(&self, key: &str) -> keyring::Result<()> {
        match key {
            "" => api_key_entry()?.delete_credential().or_else(|error| if matches!(error, keyring::Error::NoEntry) { Ok(()) } else { Err(error) }),
            key => api_key_entry()?.set_password(key),
        }
    }

    // History

    pub fn add_to_history(&self, entry: HistoryEntry) {
        lock(&self.history).add(entry.clone());
        self.emit("history_added", entry);
        self.emit("stats_changed", self.stats());
        crate::tray::refresh(&self.app);
    }

    pub fn save_review(&self) {
        let text = serde_json::to_vec_pretty(&*lock(&self.review)).unwrap_or_default();
        plume_core::write_file(&self.paths.data.join(REVIEW), &text);
        self.emit("review_changed", self.review());
    }

    /// Nothing is being dictated or transcribed, nor was in the last minutes.
    pub fn is_quiet(&self, minutes: i64) -> bool {
        let last = lock(&self.history).entries().first().map(|entry| entry.date);
        let idle = *lock(&self.activity) == Activity::Idle && self.reading.load(Ordering::Relaxed) == 0;
        idle && last.is_none_or(|last| (Utc::now() - last).num_minutes() >= minutes)
    }

    // What the interface sees

    pub fn status(&self) -> Value {
        let granted = |kind| plume_platform::permission(kind) == Permission::Granted;
        let mut permissions = json!({ "microphone": granted(PermissionKind::Microphone) });
        if cfg!(target_os = "macos") {
            permissions["accessibility"] = json!(granted(PermissionKind::Accessibility));
        }
        json!({
            "permissions": permissions,
            "transcription": *lock(&self.readiness),
            "hotkeyActive": lock(&self.listener).is_some(),
            "activity": *lock(&self.activity),
        })
    }

    pub fn system(&self) -> Value {
        let mac = cfg!(target_os = "macos");
        let hotkeys: Vec<Value> = Hotkey::available()
            .iter()
            .map(|hotkey| {
                let (keys, command) = keycaps(*hotkey);
                json!({ "id": hotkey, "keys": keys, "commandModifier": command })
            })
            .collect();
        let microphones: Vec<Value> = plume_engine::audio::input_devices().into_iter().map(|d| json!({ "uid": d.id, "name": d.name })).collect();
        let model = Model::for_language(&self.settings().language);
        json!({
            "platform": if mac { "macos" } else { "windows" },
            "osVersion": plume_platform::os_version(),
            "version": env!("CARGO_PKG_VERSION"),
            "update": lock(&self.update).as_ref().map(|update| update.version.clone()),
            "locale": self.locale,
            "glass": mac,
            "shortcuts": {
                "primary": if mac { "cmd" } else { "ctrl" },
                "pasteLast": if mac { ["ctrl", "cmd", "V"] } else { ["alt", "shift", "V"] },
                "cancel": ["escape"],
            },
            "hotkeys": hotkeys,
            "permissions": if mac { vec!["microphone", "accessibility"] } else { vec!["microphone"] },
            "fnKeyFree": plume_platform::fn_key_does_nothing(),
            "microphones": microphones,
            "model": { "name": model.name(), "megabytes": model.megabytes() },
            "languages": std::iter::once(AUTO).chain(OTHER_LANGUAGES).collect::<Vec<_>>(),
            "recordingsKept": self.recordings.list().len(),
            "launchAtLogin": crate::commands::launch_at_login(&self.app),
            "claudeCode": llm::claude_binary().is_some(),
            "apiKeySet": self.api_key().is_some(),
        })
    }

    pub fn stats(&self) -> Value {
        let history = lock(&self.history);
        json!({ "lifetime": history.stats(), "today": history.today() })
    }

    pub fn review(&self) -> Value {
        json!({ "state": *lock(&self.review), "running": self.review_running.load(Ordering::Relaxed) })
    }

    pub fn emit_status(&self) {
        self.emit("status_changed", self.status());
    }

    pub fn emit_system(&self) {
        self.emit("system_changed", self.system());
    }
}

fn api_key_entry() -> keyring::Result<keyring::Entry> {
    keyring::Entry::new("Plume", "anthropic")
}

/// What is drawn for a dictation key, and the key that turns it into the command mode.
pub fn keycaps(hotkey: Hotkey) -> (&'static [&'static str], &'static str) {
    let other = if cfg!(target_os = "macos") { "ctrl" } else { "shift" };
    match hotkey {
        Hotkey::Fn => (&["fn"], other),
        Hotkey::RightOption => (&["rightOption"], other),
        Hotkey::RightCommand => (&["rightCommand"], other),
        Hotkey::RightControl => (&["rightControl"], if cfg!(target_os = "macos") { "option" } else { other }),
        Hotkey::CtrlWin => (&["ctrl", "win"], other),
    }
}

impl LlmSource for Plume {
    fn llm(&self, engine: Engine, settings: &Settings) -> Option<Arc<dyn Llm>> {
        match engine {
            Engine::Off => None,
            Engine::ClaudeCode => llm::claude_binary().map(|_| self.claude_code.clone() as Arc<dyn Llm>),
            Engine::Claude => self.api_key().map(|key| Arc::new(ClaudeApiLlm { key }) as Arc<dyn Llm>),
            Engine::Local => Some(Arc::new(LocalLlm { url: settings.local_url.clone(), model: settings.local_model.clone() })),
        }
    }
}
