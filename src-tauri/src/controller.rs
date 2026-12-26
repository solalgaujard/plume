//! Conducts a dictation from the first key press to the inserted text: microphone, pill, transcription,
//! insertion, history. Everything it decides happens on one thread, fed by messages: the actions of the
//! dictation key, the clicks on the pill, the menu, and its own timers.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use plume_core::date::Timestamp;
use plume_core::dictation_policy;
use plume_core::history::HistoryEntry;
use plume_core::hotkey::{Action, Event, HotkeyMachine, Key as MachineKey};
use plume_core::lang::{Lang, Os};
use plume_core::settings::{Defaults, Settings, Style, WordFix};
use plume_engine::audio::Recorder;
use plume_engine::cleanup;
use plume_engine::session::{DictationContext, DictationResult, DictationSession, Services};
use plume_engine::sounds::{self, Sound};
use plume_platform::{FrontApp, InputEvent, InputHandler, Key, Permission, PermissionKind};
use serde_json::json;

use crate::state::{lock, Activity, Llms, Plume};

pub enum Msg {
    /// What the dictation key asks for, and when it was pressed.
    Action(Action, Instant),
    /// A click on a zone of the pill: "start", "finish", "cancel", "dismiss".
    Pill(String),
    PasteLast { delay: Duration },
    /// The pill may appear now (a short press shows nothing).
    Reveal(u64),
    /// A dictation ends by itself after twenty minutes.
    MaxDuration(u64),
    /// A dictation has been delivered (or dropped): one less in progress.
    Delivered,
    /// Corrections learned by watching a hand edit.
    Learned(Vec<WordFix>),
    /// Transcribe a kept recording. One that was `interrupted` (Plume or the machine stopped) goes to the history; one
    /// chosen in the menu goes to the clipboard too.
    Retranscribe { path: PathBuf, interrupted: bool },
    /// The dictation key changed in the settings.
    HotkeyChanged,
}

pub fn tr<'a>(lang: Lang, fr: &'a str, en: &'a str) -> &'a str {
    lang.pick(fr, en)
}

/// The writing style that goes with the app in front.
pub fn style_for(app: &FrontApp, settings: &Settings, os: Os) -> Style {
    if let Some(rule) = settings.app_rules.iter().find(|r| r.bundle_id.eq_ignore_ascii_case(&app.id)) {
        return rule.style;
    }
    if Defaults::browsers(os).iter().any(|b| b.eq_ignore_ascii_case(&app.id)) {
        let title = app.window_title.to_lowercase();
        if let Some((_, style)) = Defaults::TITLE_KEYWORDS.iter().find(|(keyword, _)| title.contains(keyword)) {
            return *style;
        }
    }
    Style::Neutral
}

/// The handler given to the keyboard and mouse listener: feeds the key state machine and the pill.
pub fn input_handler(plume: Arc<Plume>, machine: Arc<Mutex<HotkeyMachine>>) -> InputHandler {
    let started = Instant::now();
    // `PLUME_TRACE_INPUT`: logs the kind of every keyboard event (never which key), to see what reaches Plume
    // on a system where the dictation key does nothing.
    let trace = std::env::var_os("PLUME_TRACE_INPUT").is_some();
    Box::new(move |event| {
        if trace && !matches!(event, InputEvent::MouseMove { .. }) {
            log::info!("input: {event:?}");
        }
        let machine_event = match event {
            InputEvent::MouseMove { .. } | InputEvent::MouseDown { .. } | InputEvent::MouseUp { .. } => {
                return plume.pill.on_mouse(&plume, event);
            }
            InputEvent::Hotkey { down, command } => Event::Hotkey { down, command },
            InputEvent::Modifier { command } => Event::Modifier { command },
            InputEvent::Key(key) => Event::Key {
                key: match key {
                    Key::Space => MachineKey::Space,
                    Key::Escape => MachineKey::Escape,
                    Key::PasteLast => MachineKey::PasteLast,
                    Key::Other => MachineKey::Other,
                },
                session_active: plume.activity() != Activity::Idle,
            },
        };
        let output = lock(&machine).handle(machine_event, started.elapsed().as_secs_f64());
        if trace && !output.actions.is_empty() {
            log::info!("actions: {:?}", output.actions);
        }
        for action in output.actions {
            plume.send(Msg::Action(action, Instant::now()));
        }
        output.swallow
    })
}

struct Controller {
    plume: Arc<Plume>,
    machine: Arc<Mutex<HotkeyMachine>>,
    session: Option<Arc<DictationSession>>,
    recorder: Option<Recorder>,
    is_command: bool,
    hands_free: bool,
    processing: usize,
    /// Identifies the current dictation for its timers.
    generation: u64,
    /// The pill has not appeared yet for this dictation.
    reveal_pending: bool,
    started_ms: u64,
    /// Apps whose accessibility tree was asked for, with the time of their last dictation.
    awake: Arc<Mutex<HashMap<u32, Instant>>>,
}

pub fn run(plume: Arc<Plume>, machine: Arc<Mutex<HotkeyMachine>>, messages: Receiver<Msg>) {
    let mut controller = Controller {
        plume,
        machine,
        session: None,
        recorder: None,
        is_command: false,
        hands_free: false,
        processing: 0,
        generation: 0,
        reveal_pending: false,
        started_ms: 0,
        awake: Arc::new(Mutex::new(HashMap::new())),
    };
    for message in messages {
        controller.handle(message);
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

impl Controller {
    fn lang(&self) -> Lang {
        self.plume.lang()
    }

    fn notify(&self) {
        let activity = if self.session.is_some() {
            Activity::Listening
        } else if self.processing > 0 {
            Activity::Processing
        } else {
            Activity::Idle
        };
        self.plume.activity.store(activity as u8, std::sync::atomic::Ordering::Relaxed);
        self.plume.emit_status();
        crate::tray::set_activity(&self.plume.app, activity);
    }

    fn after(&self, delay: Duration, message: Msg) {
        let plume = self.plume.clone();
        std::thread::spawn(move || {
            std::thread::sleep(delay);
            plume.send(message);
        });
    }

    fn handle(&mut self, message: Msg) {
        match message {
            Msg::Action(Action::Begin { command, hands_free }, pressed) => self.begin(command, hands_free, pressed),
            Msg::Action(Action::End, _) => self.finish(),
            Msg::Action(Action::Cancel { silent }, _) => self.cancel(silent),
            Msg::Action(Action::LockHandsFree, _) => {
                if self.session.is_some() {
                    self.hands_free = true;
                    self.reveal();
                    self.plume.pill.listening(&self.plume, true, self.is_command, self.started_ms);
                }
            }
            Msg::Action(Action::SwitchToCommand, _) => {
                if self.session.is_some() && !self.is_command {
                    self.is_command = true;
                    if !self.reveal_pending {
                        self.plume.pill.listening(&self.plume, self.hands_free, true, self.started_ms);
                    }
                }
            }
            Msg::Action(Action::PasteLast, _) => self.paste_last(Duration::ZERO),
            Msg::PasteLast { delay } => self.paste_last(delay),
            Msg::Pill(action) => self.pill(&action),
            Msg::Reveal(generation) => {
                if generation == self.generation {
                    self.reveal();
                }
            }
            Msg::MaxDuration(generation) => {
                if generation == self.generation && self.session.is_some() {
                    lock(&self.machine).reset();
                    self.finish();
                }
            }
            Msg::Delivered => {
                self.processing = self.processing.saturating_sub(1);
                self.notify();
            }
            Msg::Learned(fixes) => self.learned(&fixes),
            Msg::Retranscribe { path, interrupted } => self.retranscribe(path, interrupted),
            Msg::HotkeyChanged => lock(&self.machine).forget(),
        }
    }

    /// Clicks on the pill: dictate hands-free, finish, cancel, or close a message.
    fn pill(&mut self, action: &str) {
        match action {
            "start" => {
                if self.session.is_none() {
                    self.begin(false, true, Instant::now());
                    if self.session.is_some() {
                        lock(&self.machine).enter_hands_free();
                    }
                }
            }
            "finish" => {
                if self.session.is_some() {
                    lock(&self.machine).reset();
                    self.finish();
                }
            }
            "cancel" => {
                if self.session.is_some() {
                    lock(&self.machine).reset();
                    self.cancel(false);
                }
            }
            "dismiss" if self.plume.pill.is_message() => self.plume.pill.rest(&self.plume),
            _ => {}
        }
    }

    fn paste_last(&self, delay: Duration) {
        let last = lock(&self.plume.history).last_pasteable().map(|e| e.text.clone());
        let Some(text) = last else { return };
        let settings = self.plume.settings();
        std::thread::spawn(move || {
            std::thread::sleep(delay);
            insert(&text, &settings);
        });
    }

    fn begin(&mut self, command: bool, hands_free: bool, pressed: Instant) {
        if self.session.is_some() {
            return;
        }
        let plume = self.plume.clone();
        let lang = self.lang();
        crate::learner::stop(&plume);
        let refused = if plume_platform::permission(PermissionKind::Microphone) != Permission::Granted {
            plume_platform::request_permission(PermissionKind::Microphone);
            Some(tr(lang, "Micro non autorisé : Réglages > Confidentialité", "Microphone not allowed: Settings > Privacy").to_string())
        } else if !plume.transcriber.has_model() {
            Some(lock(&plume.readiness).text(lang))
        } else {
            None
        };
        if let Some(why) = refused {
            plume.pill.flash(&plume, &why, true, 2.4);
            lock(&self.machine).reset();
            return;
        }
        let settings = plume.settings();
        // The microphone before anything else: what is said while it opens is lost.
        // `PLUME_FEED_WAV`: a file takes its place (end-to-end tests, machines without one).
        let recorder = match std::env::var_os("PLUME_FEED_WAV") {
            Some(file) => Recorder::open_file(std::path::Path::new(&file)),
            None => Recorder::open(settings.microphone_uid.clone()),
        };
        let front = plume_platform::front_app();
        let style = style_for(&front, &settings, plume.os);
        let sid: String = plume_core::json::uuid_string(&uuid_v4()).chars().take(6).collect::<String>().to_lowercase();
        let ctx = DictationContext {
            settings: settings.clone(),
            style,
            app_name: front.name.clone(),
            app_id: front.id.clone(),
            command: false,
            window_title: front.window_title.clone(),
            sid: sid.clone(),
            interface: lang,
        };
        let session = Arc::new(DictationSession::new(ctx, services(&plume), Some(&plume.recordings)));
        let (for_samples, for_level, app) = (session.clone(), plume.clone(), plume.app.clone());
        let opened = recorder.deliver(move |samples| for_samples.append(&samples), move |level| for_level.pill.push_level(&app, level));
        if let Err(error) = opened {
            log::error!("microphone unavailable: {error}");
            session.cancel();
            plume.pill.flash(&plume, tr(lang, "Micro indisponible", "Microphone unavailable"), true, 2.4);
            lock(&self.machine).reset();
            return;
        }
        let opening = pressed.elapsed().as_millis();
        self.session = Some(session);
        self.recorder = Some(recorder);
        self.is_command = command;
        self.hands_free = hands_free;
        self.generation += 1;
        self.reveal_pending = true;
        self.started_ms = now_ms();
        // Electron apps only show their fields when asked: ask at the start of the dictation, so that the field
        // is readable when the text is written (space before the word, edits to learn from).
        if (settings.auto_learn || settings.smart_spacing) && front.pid != 0 {
            self.keep_awake(front.pid);
        }
        log::info!("dictation {sid} started in {} (style {style:?}, command {command}, hands-free {hands_free}), microphone open after {opening} ms", front.id);
        crate::pill::place(&plume.app);
        // The pill and the sound come a little later: a key that is only brushed shows nothing.
        self.after(Duration::from_millis(if hands_free { 0 } else { 180 }), Msg::Reveal(self.generation));
        self.after(Duration::from_secs_f64(dictation_policy::MAX_DURATION), Msg::MaxDuration(self.generation));
        self.notify();
    }

    fn keep_awake(&self, pid: u32) {
        let first = lock(&self.awake).insert(pid, Instant::now()).is_none();
        let awake = self.awake.clone();
        // Off the controller thread: an app that does not answer must not delay the start of the recording.
        std::thread::spawn(move || {
            if first {
                plume_platform::set_accessibility_tree(pid, true);
            }
            // Given back three minutes after the last dictation: an Electron app with its tree on works a
            // little more at every change of its display.
            const IDLE: Duration = Duration::from_secs(180);
            std::thread::sleep(IDLE);
            let mut awake = lock(&awake);
            if awake.get(&pid).is_some_and(|last| last.elapsed() >= IDLE) {
                awake.remove(&pid);
                drop(awake);
                plume_platform::set_accessibility_tree(pid, false);
            }
        });
    }

    fn reveal(&mut self) {
        if !self.reveal_pending || self.session.is_none() {
            return;
        }
        self.reveal_pending = false;
        // The model loads while the person speaks. Not at the press: a key that is only brushed loads nothing.
        let transcriber = self.plume.transcriber.clone();
        std::thread::spawn(move || transcriber.prepare());
        let settings = self.plume.settings();
        self.plume.pill.listening(&self.plume, self.hands_free, self.is_command, self.started_ms);
        if settings.sounds {
            sounds::play(Sound::Start);
        }
        if settings.duck_volume {
            let generation = self.generation;
            let plume = self.plume.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(120));
                if plume.activity() == Activity::Listening && generation > 0 {
                    plume_platform::duck_volume();
                }
            });
        }
    }

    /// Closes the microphone. Returns the seconds of sound it lost.
    fn stop_capture(&mut self) -> f64 {
        let lost = self.recorder.take().map_or(0.0, Recorder::stop);
        self.reveal_pending = false;
        plume_platform::restore_volume();
        lost
    }

    fn cancel(&mut self, silent: bool) {
        let Some(session) = self.session.take() else { return };
        let plume = self.plume.clone();
        let was_visible = plume.pill.is_shown();
        self.stop_capture();
        self.hands_free = false;
        self.is_command = false;
        let settings = plume.settings();
        if !silent && was_visible && settings.sounds {
            sounds::play(Sound::Cancel);
        }
        let duration = session.duration();
        if !dictation_policy::keeps_cancelled(duration) {
            session.cancel();
            log::info!("dictation {} cancelled (silent: {silent})", session.ctx.sid);
            plume.pill.rest(&plume);
            self.notify();
            return;
        }
        log::info!("dictation {} cancelled, kept ({duration:.0}s of audio)", session.ctx.sid);
        let lang = self.lang();
        let shortcut = paste_last_shortcut(plume.os);
        plume.pill.flash(
            &plume,
            &match lang {
                Lang::Fr => format!("Dictée annulée, gardée dans l'historique : {shortcut} pour la coller"),
                Lang::En => format!("Dictation cancelled, kept in the history: {shortcut} to paste it"),
            },
            false,
            3.5,
        );
        self.notify();
        std::thread::spawn(move || {
            let result = session.finish("_annulee");
            if result.raw.is_empty() && result.text.is_empty() {
                return;
            }
            let ctx = &session.ctx;
            let text = if result.text.is_empty() { result.raw.clone() } else { result.text.clone() };
            let mut entry =
                HistoryEntry::new(Timestamp::now(), &ctx.app_name, &result.raw, text, result.seconds, 0.0, HistoryEntry::CANCELLED_ENGINE);
            entry.style = Some(ctx.style.raw().to_string());
            entry.sid = Some(ctx.sid.clone());
            add_to_history(&plume, entry);
        });
    }

    fn finish(&mut self) {
        let Some(session) = self.session.take() else { return };
        let plume = self.plume.clone();
        let stopped = Instant::now();
        let lost = self.stop_capture();
        let command = self.is_command;
        self.is_command = false;
        self.hands_free = false;
        let duration = session.duration();
        if !dictation_policy::is_dictation(duration) {
            session.cancel();
            let held = now_ms().saturating_sub(self.started_ms);
            log::info!("dictation {} dropped: {duration:.2}s of sound in {held} ms", session.ctx.sid);
            if held > 1000 {
                plume.pill.flash(&plume, tr(self.lang(), "Le micro n'a envoyé aucun son", "The microphone sent no sound"), true, 2.4);
            } else {
                plume.pill.rest(&plume);
            }
            self.notify();
            return;
        }
        if lost > 0.0 {
            log::warn!("dictation {}: the microphone lost {lost:.2}s of {duration:.0}s", session.ctx.sid);
        }
        if plume.settings().sounds {
            sounds::play(Sound::Stop);
        }
        plume.pill.processing(&plume, command);
        self.processing += 1;
        self.notify();
        std::thread::spawn(move || {
            let result = session.finish("");
            deliver(&plume, &result, &session.ctx, command, stopped, lost);
            plume.send(Msg::Delivered);
        });
    }

    /// Corrections learned by watching a hand edit.
    fn learned(&self, fixes: &[WordFix]) {
        let added = lock(&self.plume.settings).learn(fixes, "retouche");
        if added.is_empty() {
            return;
        }
        self.plume.emit("settings_changed", self.plume.settings().to_json());
        let text = format!("{} {}", tr(self.lang(), "Appris :", "Learned:"), added.join(", "));
        self.plume.pill.flash(&self.plume, &text, false, 2.2);
    }

    fn retranscribe(&mut self, path: PathBuf, interrupted: bool) {
        let plume = self.plume.clone();
        let lang = self.lang();
        let samples = plume_engine::audio::load_wav_16k(&path).unwrap_or_default();
        if samples.is_empty() {
            plume.pill.flash(&plume, tr(lang, "Enregistrement illisible", "Unreadable recording"), true, 2.4);
            return;
        }
        let settings = plume.settings();
        let front = plume_platform::front_app();
        let ctx = DictationContext {
            style: style_for(&front, &settings, plume.os),
            settings,
            app_name: front.name,
            app_id: front.id,
            command: false,
            window_title: String::new(),
            sid: "again".into(),
            interface: lang,
        };
        plume.pill.processing(&plume, false);
        self.processing += 1;
        self.notify();
        std::thread::spawn(move || {
            let session = DictationSession::new(ctx, services(&plume), None);
            for block in samples.chunks(16_000) {
                session.append(block);
            }
            let result = session.finish("");
            let (say, error) = if result.failed {
                (tr(lang, "Transcription ratée, audio gardé", "Transcription failed, audio kept").to_string(), true)
            } else if result.text.is_empty() {
                (tr(lang, "Rien entendu", "Nothing heard").to_string(), false)
            } else {
                let entry = HistoryEntry::new(
                    Timestamp::now(),
                    &session.ctx.app_name,
                    &result.raw,
                    &result.text,
                    result.seconds,
                    0.0,
                    HistoryEntry::RETRANSCRIPTION_ENGINE,
                );
                add_to_history(&plume, entry);
                if interrupted {
                    let shortcut = paste_last_shortcut(plume.os);
                    (lang.pick(&format!("Dictée interrompue retrouvée : {shortcut} pour la coller"), &format!("Interrupted dictation recovered: {shortcut} to paste it")).into(), false)
                } else {
                    plume_platform::copy_to_clipboard(&result.text);
                    let paste = if plume.os == Os::MacOS { "Cmd+V" } else { "Ctrl+V" };
                    (lang.pick(&format!("Texte copié : {paste} pour coller"), &format!("Text copied: {paste} to paste")).into(), false)
                }
            };
            plume.pill.flash(&plume, &say, error, if interrupted { 8.0 } else { 3.0 });
            plume.send(Msg::Delivered);
        });
    }
}

fn services(plume: &Arc<Plume>) -> Services {
    Services { transcriber: plume.transcriber.clone(), llms: Arc::new(Llms { plume: Arc::downgrade(plume) }), is_ordinary: plume_platform::is_ordinary_word }
}

fn paste_last_shortcut(os: Os) -> &'static str {
    if os == Os::MacOS { "Ctrl+Cmd+V" } else { "Alt+Shift+V" }
}

fn uuid_v4() -> uuid::Uuid {
    uuid::Uuid::new_v4()
}

/// Writes the text where the cursor is, with a space before it when the text before the cursor needs one.
pub fn insert(text: &str, settings: &Settings) {
    let mut text = text.to_string();
    if settings.smart_spacing {
        if let Some(previous) = plume_platform::char_before_cursor() {
            if plume_platform::needs_space(previous, &text) {
                text.insert(0, ' ');
            }
        }
    }
    plume_platform::insert_text(&text, settings.keep_clipboard);
}

pub fn add_to_history(plume: &Arc<Plume>, entry: HistoryEntry) {
    lock(&plume.history).add(entry.clone());
    plume.emit("history_added", entry.to_json());
    plume.emit("stats_changed", plume.stats_json());
    crate::tray::refresh(&plume.app);
}

/// The end of a dictation: command mode if asked, insertion, what to tell the user, history.
fn deliver(plume: &Arc<Plume>, result: &DictationResult, ctx: &DictationContext, command: bool, stopped: Instant, lost: f64) {
    let lang = plume.lang();
    if result.failed && result.text.is_empty() {
        log::error!("dictation {} without text: transcription failed, audio kept", ctx.sid);
        plume.pill.flash(
            plume,
            tr(lang, "Transcription ratée, audio gardé : menu de Plume > Retranscrire", "Transcription failed, audio kept: Plume menu > Transcribe again"),
            true,
            4.0,
        );
        return;
    }
    if result.text.is_empty() {
        plume.pill.flash(plume, tr(lang, "Rien entendu", "Nothing heard"), false, 1.4);
        return;
    }
    let settings = plume.settings();
    let mut text = result.text.clone();
    let mut command_seconds = 0.0;
    if command {
        let started = Instant::now();
        // The selection, through accessibility or, failing that, through a copy.
        let selection = match plume_platform::selected_text() {
            Some(selected) => Some(selected).filter(|s| !s.is_empty()),
            None => plume_platform::selected_text_by_copy(),
        };
        let llms = Llms { plume: Arc::downgrade(plume) };
        match cleanup::command(&llms, &result.text, selection.as_deref(), &settings, lang) {
            Ok(written) => text = written,
            Err(error) => {
                log::error!("dictation {}: command mode failed: {error}", ctx.sid);
                plume.pill.flash(plume, &error.to_string(), true, 3.5);
                return;
            }
        }
        command_seconds = started.elapsed().as_secs_f64();
    }
    insert(&text, &settings);
    let wait = stopped.elapsed().as_secs_f64();
    log::info!("dictation {}: text inserted in {} ({} chars, waited {wait:.2}s)", ctx.sid, ctx.app_id, text.chars().count());
    if settings.auto_learn && !command {
        crate::learner::watch(plume, &text);
    }
    if lost > 1.0 {
        let text = lang.pick(&format!("Le micro a sauté {lost:.0} s : relis le texte"), &format!("The microphone skipped {lost:.0} s: check the text")).to_string();
        plume.pill.flash(plume, &text, true, 4.0);
    } else if result.ai_problem && ctx.settings.polish(ctx.style) {
        // A more professional tone was asked but the AI was set aside: say so, instead of pasting the raw text silently.
        plume.pill.flash(
            plume,
            tr(lang, "IA écartée : texte collé tel que dicté (détail dans l'historique)", "AI set aside: text pasted as dictated (details in the history)"),
            true,
            3.0,
        );
    } else {
        plume.pill.rest(plume);
    }
    let engine = dictation_policy::engine_label(command, !result.ai.is_empty(), &ctx.settings, ctx.style, lang);
    let mut entry = HistoryEntry::new(Timestamp::now(), &ctx.app_name, &result.raw, &text, result.seconds, wait, engine);
    entry.command = command;
    entry.ia = (!result.ai.is_empty()).then(|| result.ai.clone());
    entry.style = Some(ctx.style.raw().to_string());
    entry.sid = Some(ctx.sid.clone());
    {
        let mut timings = lock(&plume.timings);
        timings.push_front(json!({
            "id": plume_core::json::uuid_string(&entry.id),
            "date": entry.date.to_iso8601(),
            "audio": result.seconds,
            "transcription": result.transcription_wait,
            "ai": result.ai_wait + command_seconds,
            "total": wait,
        }));
        timings.truncate(20);
    }
    add_to_history(plume, entry);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, title: &str) -> FrontApp {
        FrontApp { id: id.into(), name: String::new(), window_title: title.into(), pid: 1 }
    }

    #[test]
    fn style_comes_from_the_app_then_from_the_browser_title() {
        let mac = Settings::defaults_for(Os::MacOS);
        assert_eq!(style_for(&app("com.microsoft.VSCode", ""), &mac, Os::MacOS), Style::Code);
        assert_eq!(style_for(&app("com.apple.mail", ""), &mac, Os::MacOS), Style::Email);
        assert_eq!(style_for(&app("com.google.Chrome", "Boîte de réception - Gmail"), &mac, Os::MacOS), Style::Email);
        assert_eq!(style_for(&app("com.google.Chrome", "Recette de crêpes"), &mac, Os::MacOS), Style::Neutral);
        assert_eq!(style_for(&app("com.example.unknown", "Gmail"), &mac, Os::MacOS), Style::Neutral);
        let windows = Settings::defaults_for(Os::Windows);
        assert_eq!(style_for(&app("code.exe", ""), &windows, Os::Windows), Style::Code);
        assert_eq!(style_for(&app("chrome.exe", "WhatsApp"), &windows, Os::Windows), Style::Chat);
    }
}
