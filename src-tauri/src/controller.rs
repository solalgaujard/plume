//! Conducts the dictations, from the press of the key to the text in the app in front.
//!
//! One thread decides: it receives the actions of the key, the clicks on the pill and the choices of the menu, and it
//! keeps the time. Another writes the texts, one after the other, in the order they were spoken.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::sleep;
use std::time::{Duration, Instant};

use chrono::Utc;
use plume_core::defaults;
use plume_core::history::HistoryEntry;
use plume_core::hotkey::{Action, Event};
use plume_core::settings::{Engine, Settings, Style};
use plume_engine::audio::{self, Recorder};
use plume_engine::cleanup;
use plume_engine::session::{DictationContext, DictationResult, DictationSession, Services};
use plume_engine::sounds::{self, Sound};
use plume_platform::{FrontApp, InputEvent, InputHandler, Permission, PermissionKind};
use serde_json::json;
use uuid::Uuid;

use crate::pill::{Phase, PillAction};
use crate::state::{lock, Activity, Plume, Timing};

/// The pill and the start sound wait this long: a key that is only brushed shows nothing.
const SHOWN_AFTER: Duration = Duration::from_millis(180);
/// Seconds of sound under which there is nothing to transcribe, and from which a cancelled dictation is kept.
const SHORTEST: f64 = 0.35;
const KEPT_IF_CANCELLED: f64 = 3.0;
/// A dictation ends by itself after this long.
const LONGEST: Duration = Duration::from_secs(20 * 60);
/// Between two rounds of what is done while nothing happens.
const ROUND: Duration = Duration::from_secs(2);
/// How long the fields of an app stay readable after its last dictation: it costs the app a little work.
const READABLE_FOR: Duration = Duration::from_secs(180);

pub enum Msg {
    /// What the dictation key asks for, and when it was pressed.
    Key(Action, Instant),
    Pill(PillAction),
    /// Transcribes a file. The text goes to the history, and to the clipboard when the person asked for it.
    Transcribe(PathBuf, Source),
    /// A text was written, or given up.
    Written(Arc<Text>),
    /// Something the pill shows may have changed.
    Refresh,
}

/// Where the audio of a file comes from.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A dictation that Plume did not have the time to write.
    Interrupted,
    /// A dictation kept, chosen in the menu.
    Recording,
    /// Any audio or video file.
    File,
}

/// The dictation being spoken.
struct Dictation {
    session: Arc<DictationSession>,
    recorder: Recorder,
    hands_free: bool,
    shown: bool,
    /// Seconds of sound at the last round.
    heard: f64,
    started: Instant,
    /// The same moment, for the clock of the pill.
    since: i64,
}

/// A text on its way.
pub struct Text {
    command: bool,
    /// The person changed their mind.
    given_up: AtomicBool,
}

/// A dictation whose text is to be written.
struct Delivery {
    session: Arc<DictationSession>,
    text: Arc<Text>,
    stopped: Instant,
    /// Seconds of sound the microphone lost.
    lost: f64,
    /// The microphone went away while the person spoke.
    unplugged: bool,
}

struct Controller {
    plume: Arc<Plume>,
    dictation: Option<Dictation>,
    writing: Vec<Arc<Text>>,
    writer: Sender<Delivery>,
    /// Apps asked to make their fields readable, with their last dictation.
    readable: HashMap<u32, Instant>,
}

pub fn run(plume: Arc<Plume>, messages: Receiver<Msg>) {
    let (writer, deliveries) = mpsc::channel();
    {
        let plume = plume.clone();
        std::thread::spawn(move || {
            for delivery in deliveries {
                deliver(&plume, &delivery);
                plume.send(Msg::Written(delivery.text));
            }
        });
    }
    let mut controller = Controller { plume, dictation: None, writing: Vec::new(), writer, readable: HashMap::new() };
    loop {
        controller.refresh();
        match messages.recv_timeout(controller.patience()) {
            Ok(message) => controller.handle(message),
            Err(RecvTimeoutError::Timeout) => controller.round(),
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

impl Controller {
    fn handle(&mut self, message: Msg) {
        match message {
            Msg::Key(Action::Begin { command, hands_free }, pressed) => self.begin(command, hands_free, pressed),
            Msg::Key(Action::End, _) => self.finish(false),
            Msg::Key(Action::Cancel { silent }, _) => self.cancel(silent),
            Msg::Key(Action::LockHandsFree, _) => {
                if let Some(dictation) = &mut self.dictation {
                    dictation.hands_free = true;
                }
            }
            Msg::Key(Action::SwitchToCommand, _) => {
                if let Some(dictation) = &self.dictation {
                    dictation.session.set_command();
                }
            }
            Msg::Key(Action::PasteLast, _) => paste_last(&self.plume, Duration::ZERO),
            Msg::Pill(PillAction::Start) => {
                self.begin(false, true, Instant::now());
                if self.dictation.is_some() {
                    lock(&self.plume.keys).enter_hands_free();
                }
            }
            Msg::Pill(PillAction::Finish) => {
                lock(&self.plume.keys).reset();
                self.finish(false);
            }
            Msg::Pill(PillAction::Cancel) => {
                lock(&self.plume.keys).reset();
                self.cancel(false);
            }
            Msg::Pill(PillAction::Dismiss) => self.plume.pill.dismiss(&self.plume),
            Msg::Transcribe(path, source) => self.transcribe(path, source),
            Msg::Written(done) => self.writing.retain(|text| !Arc::ptr_eq(text, &done)),
            Msg::Refresh => {}
        }
    }

    /// How long to wait for a message.
    fn patience(&self) -> Duration {
        match &self.dictation {
            Some(dictation) if !dictation.shown => SHOWN_AFTER.saturating_sub(dictation.started.elapsed()),
            _ => ROUND,
        }
    }

    /// What is done while nothing happens.
    fn round(&mut self) {
        if let Some(dictation) = &mut self.dictation {
            let heard = std::mem::replace(&mut dictation.heard, dictation.session.duration());
            let unplugged = heard > 0.0 && heard == dictation.heard;
            if unplugged || dictation.started.elapsed() >= LONGEST {
                lock(&self.plume.keys).reset();
                self.finish(unplugged);
            } else if dictation.started.elapsed() >= ROUND && !dictation.session.has_sound() {
                // Better now than after five minutes of speech.
                let text = self.plume.lang().pick("Le micro est muet : Plume n'entend rien", "The microphone is muted: Plume hears nothing");
                self.plume.pill.flash(&self.plume, text, true, 2.5);
            }
            return;
        }
        self.plume.transcriber.rest();
        if self.plume.pill.is_at_rest() {
            crate::pill::place(&self.plume.app); // the mouse may have moved to another screen
        }
        self.readable.retain(|&app, last| {
            let recent = last.elapsed() < READABLE_FOR;
            if !recent {
                std::thread::spawn(move || plume_platform::set_accessibility_tree(app, false));
            }
            recent
        });
    }

    /// Makes the pill, the menu bar and the window tell what goes on.
    fn refresh(&mut self) {
        if self.dictation.as_ref().is_some_and(|d| !d.shown && (d.hands_free || d.started.elapsed() >= SHOWN_AFTER)) {
            self.reveal();
        }
        let phase = match &self.dictation {
            Some(Dictation { shown: true, hands_free, since, session, .. }) => Phase::Listening { hands_free: *hands_free, command: session.is_command(), since: *since },
            _ if !self.writing.is_empty() => Phase::Processing { command: self.writing.iter().any(|text| text.command) },
            _ if self.plume.settings().idle_pill => Phase::Idle,
            _ => Phase::Hidden,
        };
        self.plume.pill.show(&self.plume, phase);
        let activity = match (&self.dictation, self.writing.is_empty()) {
            (Some(_), _) => Activity::Listening,
            (None, false) => Activity::Processing,
            (None, true) => Activity::Idle,
        };
        if std::mem::replace(&mut *lock(&self.plume.activity), activity) != activity {
            self.plume.emit_status();
            crate::tray::set_activity(&self.plume.app, activity);
        }
    }

    /// The press was not an accident: the model loads while the person speaks, the sounds say Plume listens.
    fn reveal(&mut self) {
        let Some(dictation) = &mut self.dictation else { return };
        dictation.shown = true;
        let transcriber = self.plume.transcriber.clone();
        std::thread::spawn(move || transcriber.prepare());
        let settings = self.plume.settings();
        if settings.live_words || settings.ai_enabled(dictation.session.ctx.style) {
            let (plume, shown) = (self.plume.clone(), settings.live_words);
            dictation.session.go_live(move |text| {
                if shown {
                    plume.pill.say(&plume, text);
                }
            });
        }
        if settings.sounds {
            sounds::play(Sound::Start);
        }
        if settings.duck_volume {
            let plume = self.plume.clone();
            std::thread::spawn(move || {
                sleep(Duration::from_millis(120)); // the start sound first
                if *lock(&plume.activity) == Activity::Listening {
                    plume_platform::duck_volume();
                }
            });
        }
    }

    fn begin(&mut self, command: bool, hands_free: bool, pressed: Instant) {
        if self.dictation.is_some() {
            return;
        }
        crate::learner::stop();
        match self.open(command, hands_free, pressed) {
            Ok(dictation) => self.dictation = Some(dictation),
            Err(why) => {
                lock(&self.plume.keys).reset();
                self.plume.pill.flash(&self.plume, &why, true, 2.4);
            }
        }
    }

    /// Starts to listen, or says why it cannot.
    fn open(&mut self, command: bool, hands_free: bool, pressed: Instant) -> Result<Dictation, String> {
        let plume = self.plume.clone();
        let lang = plume.lang();
        let permission = plume_platform::permission(PermissionKind::Microphone);
        if permission != Permission::Granted {
            if permission == Permission::Undetermined {
                plume_platform::request_permission(PermissionKind::Microphone);
            }
            return Err(lang.pick("Micro non autorisé : Réglages > Confidentialité", "Microphone not allowed: Settings > Privacy").into());
        }
        if !plume.transcriber.has_model() {
            return Err(lock(&plume.readiness).text(lang));
        }
        let settings = plume.settings();
        // The microphone before anything else: what is said while it opens is lost. `PLUME_FEED_WAV`: a file takes its
        // place (tests).
        let recorder = match std::env::var_os("PLUME_FEED_WAV") {
            Some(file) => Recorder::open_file(file.as_ref()),
            None => Recorder::open(settings.microphone_uid.clone()),
        };
        let front = plume_platform::front_app();
        let readable = settings.auto_learn || settings.smart_spacing;
        let ctx = context(&plume, settings, &front);
        let (sid, style) = (ctx.sid.clone(), ctx.style);
        let session = Arc::new(DictationSession::new(ctx, services(&plume), Some(&plume.recordings)));
        if command {
            session.set_command();
        }
        let (heard, shown) = (session.clone(), plume.clone());
        if let Err(error) = recorder.deliver(move |samples| heard.append(&samples), move |level| shown.pill.push_level(&shown, level)) {
            log::error!("microphone unavailable: {error}");
            session.cancel();
            return Err(lang.pick("Micro indisponible", "Microphone unavailable").into());
        }
        log::info!(
            "dictation {sid} started in {} (style {style:?}, command {command}, hands-free {hands_free}), microphone open after {} ms",
            front.id,
            pressed.elapsed().as_millis()
        );
        // An Electron app shows its fields only when asked, and takes a moment: asked now, they can be read when the
        // text is written. On a thread of its own, for an app that does not answer.
        if readable && front.pid != 0 && self.readable.insert(front.pid, Instant::now()).is_none() {
            std::thread::spawn(move || plume_platform::set_accessibility_tree(front.pid, true));
        }
        crate::pill::place(&plume.app);
        let _ = plume.app.run_on_main_thread(plume_platform::read_keyboard_layout);
        Ok(Dictation { session, recorder, hands_free, shown: false, heard: 0.0, started: Instant::now(), since: Utc::now().timestamp_millis() })
    }

    /// Takes the dictation being spoken, its microphone closed, with the seconds of sound it lost.
    fn stop(&mut self) -> Option<(Dictation, f64)> {
        let dictation = self.dictation.take()?;
        let lost = dictation.recorder.stop();
        plume_platform::restore_volume();
        Some((dictation, lost))
    }

    fn finish(&mut self, unplugged: bool) {
        let stopped = Instant::now();
        let Some((Dictation { session, started, .. }, lost)) = self.stop() else { return };
        let (plume, sid, seconds) = (&self.plume, &session.ctx.sid, session.duration());
        if seconds < SHORTEST {
            session.cancel();
            log::info!("dictation {sid} dropped: {seconds:.2}s of sound in {:.2}s", started.elapsed().as_secs_f64());
            if started.elapsed() > Duration::from_secs(1) {
                plume.pill.flash(plume, plume.lang().pick("Le micro n'a envoyé aucun son", "The microphone sent no sound"), true, 2.4);
            }
            return;
        }
        if lost > 0.0 {
            log::warn!("dictation {sid}: the microphone lost {lost:.2}s of {seconds:.0}s");
        }
        session.close();
        if session.ctx.settings.sounds {
            sounds::play(Sound::Stop);
        }
        let text = self.expect(session.is_command());
        let _ = self.writer.send(Delivery { session, text, stopped, lost, unplugged });
    }

    fn expect(&mut self, command: bool) -> Arc<Text> {
        let text = Arc::new(Text { command, given_up: AtomicBool::new(false) });
        self.writing.push(text.clone());
        text
    }

    /// Gives up the dictation being spoken, or else the texts being written. What was said long enough stays in the
    /// history.
    fn cancel(&mut self, silent: bool) {
        let Some((Dictation { session, shown, .. }, _)) = self.stop() else {
            for text in self.writing.drain(..) {
                text.given_up.store(true, Ordering::Relaxed);
            }
            return;
        };
        let plume = self.plume.clone();
        if !silent && shown && plume.settings().sounds {
            sounds::play(Sound::Cancel);
        }
        let seconds = session.duration();
        log::info!("dictation {} cancelled after {seconds:.0}s (silent {silent})", session.ctx.sid);
        if seconds < KEPT_IF_CANCELLED {
            return session.cancel();
        }
        session.close();
        std::thread::spawn(move || keep_cancelled(&plume, &session.ctx, &session.result("_annulee")));
    }

    fn transcribe(&mut self, path: PathBuf, source: Source) {
        let (plume, lang) = (self.plume.clone(), self.plume.lang());
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        // A talk takes a while: the pill stays free for dictations.
        let text = if source == Source::File {
            plume.pill.flash(&plume, lang.pick(&format!("Transcription de {name}…"), &format!("Transcribing {name}…")), false, 4.0);
            None
        } else {
            Some(self.expect(false))
        };
        plume.reading.fetch_add(1, Ordering::Relaxed);
        std::thread::spawn(move || {
            let samples = read_audio(&path);
            // Nobody knows any more which window it was spoken for.
            let front = FrontApp { window_title: String::new(), ..plume_platform::front_app() };
            let mut ctx = context(&plume, plume.settings(), &front);
            if source == Source::File {
                (ctx.app_name, ctx.is_talk) = (name, true);
            }
            let session = DictationSession::new(ctx, services(&plume), None);
            session.append(&samples);
            session.close();
            let result = session.result("");
            let (message, is_error, seconds) = if samples.is_empty() {
                (lang.pick("Ce fichier n'a pas pu être lu", "This file could not be read").to_string(), true, 3.0)
            } else if result.text.is_empty() {
                let (french, english) = if result.failed { ("Transcription ratée", "Transcription failed") } else { ("Rien entendu", "Nothing heard") };
                (lang.pick(french, english).to_string(), result.failed, 3.0)
            } else {
                plume.add_to_history(entry(&session.ctx, &result, HistoryEntry::RETRANSCRIPTION));
                if source == Source::File {
                    plume.emit("navigate", json!({ "page": "history" }));
                }
                if result.failed {
                    (lang.pick("Un passage n'a pas pu être transcrit, le reste est dans l'historique", "A passage could not be transcribed, the rest is in the history").to_string(), true, 6.0)
                } else if source == Source::Interrupted {
                    let shortcut = paste_last_shortcut();
                    (lang.pick(&format!("Dictée interrompue retrouvée : {shortcut} pour la coller"), &format!("Interrupted dictation recovered: {shortcut} to paste it")).to_string(), false, 8.0)
                } else {
                    plume_platform::copy_to_clipboard(&result.text);
                    let paste = if cfg!(target_os = "macos") { "Cmd+V" } else { "Ctrl+V" };
                    (lang.pick(&format!("Texte copié : {paste} pour coller"), &format!("Text copied: {paste} to paste")).to_string(), false, 5.0)
                }
            };
            plume.reading.fetch_sub(1, Ordering::Relaxed);
            plume.pill.flash(&plume, &message, is_error, seconds);
            if let Some(text) = text {
                plume.send(Msg::Written(text));
            }
        });
    }
}

/// The sound of any audio or video file. Nothing when it cannot be read.
fn read_audio(path: &Path) -> Vec<f32> {
    audio::load_wav_16k(path).unwrap_or_else(|_| {
        let wav = std::env::temp_dir().join(format!("plume-{}.wav", Uuid::new_v4()));
        let samples = plume_platform::convert_to_wav(path, &wav).then(|| audio::load_wav_16k(&wav).ok()).flatten();
        let _ = std::fs::remove_file(wav);
        samples.unwrap_or_default()
    })
}

/// Reads the keyboard and the mouse for the dictation key and the pill. Runs inside a hook of the system: nothing here
/// waits.
pub fn input_handler(plume: Arc<Plume>) -> InputHandler {
    let started = Instant::now();
    // `PLUME_TRACE_INPUT`: logs the kind of every event, never which key, where the dictation key does nothing.
    let trace = std::env::var_os("PLUME_TRACE_INPUT").is_some();
    Box::new(move |event| {
        let event = match event {
            InputEvent::MouseMove { .. } | InputEvent::MouseDown { .. } | InputEvent::MouseUp { .. } => return plume.pill.on_mouse(&plume, event),
            InputEvent::Hotkey { down, command } => Event::Hotkey { down, command },
            InputEvent::Modifier { command } => Event::Modifier { command },
            InputEvent::Key(key) => Event::Key { key, busy: *lock(&plume.activity) != Activity::Idle },
        };
        let output = lock(&plume.keys).handle(event, started.elapsed().as_secs_f64());
        if trace {
            log::info!("input: {event:?}, action: {:?}", output.action);
        }
        if let Some(action) = output.action {
            plume.send(Msg::Key(action, Instant::now()));
        }
        output.swallow
    })
}

fn services(plume: &Arc<Plume>) -> Services {
    Services { transcriber: plume.transcriber.clone(), llms: plume.clone(), is_ordinary: plume_platform::is_ordinary_word }
}

fn context(plume: &Plume, settings: Arc<Settings>, front: &FrontApp) -> DictationContext {
    DictationContext {
        style: style_for(front, &settings),
        settings,
        app_name: front.name.clone(),
        app_id: front.id.clone(),
        window_title: front.window_title.clone(),
        sid: Uuid::new_v4().simple().to_string()[..6].into(),
        interface: plume.lang(),
        is_talk: false,
    }
}

/// The style of the app in front; in a browser, the one its window title tells.
fn style_for(front: &FrontApp, settings: &Settings) -> Style {
    if let Some(rule) = settings.app_rules.iter().find(|rule| rule.bundle_id.eq_ignore_ascii_case(&front.id)) {
        return rule.style;
    }
    let title = front.window_title.to_lowercase();
    let in_browser = defaults::BROWSERS.iter().any(|browser| browser.eq_ignore_ascii_case(&front.id));
    defaults::TITLES.iter().find(|(word, _)| in_browser && title.contains(word)).map_or(Style::Neutral, |(_, style)| *style)
}

fn entry(ctx: &DictationContext, result: &DictationResult, engine: &str) -> HistoryEntry {
    HistoryEntry {
        id: Uuid::new_v4(),
        date: Utc::now(),
        app: ctx.app_name.clone(),
        raw: result.raw.clone(),
        text: result.text.clone(),
        seconds: result.seconds,
        latency: 0.0,
        engine: engine.into(),
        command: false,
        ia: result.ai.clone(),
        style: serde_json::to_value(ctx.style).ok().and_then(|style| style.as_str().map(str::to_string)),
        sid: Some(ctx.sid.clone()),
    }
}

fn paste_last_shortcut() -> &'static str {
    if cfg!(target_os = "macos") { "Ctrl+Cmd+V" } else { "Alt+Shift+V" }
}

fn keep_cancelled(plume: &Arc<Plume>, ctx: &DictationContext, result: &DictationResult) {
    if result.text.is_empty() {
        return;
    }
    plume.add_to_history(entry(ctx, result, HistoryEntry::CANCELLED));
    let shortcut = paste_last_shortcut();
    let text = format!("Dictée annulée, gardée dans l'historique : {shortcut} pour la coller");
    plume.pill.flash(plume, plume.lang().pick(&text, &format!("Dictation cancelled, kept in the history: {shortcut} to paste it")), false, 3.5);
}

/// Writes the last dictation again.
pub fn paste_last(plume: &Arc<Plume>, after: Duration) {
    let last = lock(&plume.history).last_dictation().map(|entry| entry.text.clone());
    if let Some(text) = last {
        insert_after(plume, text, after);
    }
}

/// Writes a text where the cursor is, once the app in front has the keyboard back.
pub fn insert_after(plume: &Arc<Plume>, text: String, delay: Duration) {
    let plume = plume.clone();
    std::thread::spawn(move || {
        sleep(delay);
        insert(&plume, &text);
    });
}

/// Writes the text where the cursor is, with a space before it when it follows a word.
fn insert(plume: &Arc<Plume>, text: &str) {
    let settings = plume.settings();
    let previous = if settings.smart_spacing { plume_platform::char_before_cursor() } else { None };
    let space = if previous.is_some_and(|previous| plume_platform::needs_space(previous, text)) { " " } else { "" };
    let plume = plume.clone();
    plume_platform::insert_text(&format!("{space}{text}"), settings.keep_clipboard, move |copied| {
        log::warn!("the text was not taken (in the clipboard: {copied})");
        let shortcut = paste_last_shortcut();
        let message = if copied {
            plume.lang().pick("Aucun champ où écrire : le texte est copié, Cmd+V pour le coller", "Nowhere to write: the text is copied, Cmd+V to paste it").to_string()
        } else {
            plume.lang().pick(&format!("Le texte n'a pas pu être collé : {shortcut} pour réessayer"), &format!("The text could not be pasted: {shortcut} to try again")).to_string()
        };
        plume.pill.flash(&plume, &message, true, 5.0);
    });
}

/// Waits for the text of a dictation, writes it, and tells what the person should know.
fn deliver(plume: &Arc<Plume>, Delivery { session, text, stopped, lost, unplugged }: &Delivery) {
    let mut result = session.result("");
    let (ctx, sid, settings, lang) = (&session.ctx, &session.ctx.sid, &session.ctx.settings, plume.lang());
    if result.text.is_empty() {
        let (message, is_error, seconds) = if result.failed {
            log::error!("dictation {sid} without a text: its audio is kept");
            (lang.pick("Transcription ratée, audio gardé : menu de Plume > Retranscrire", "Transcription failed, audio kept: Plume menu > Transcribe again"), true, 4.0)
        } else {
            (lang.pick("Rien entendu", "Nothing heard"), false, 1.4)
        };
        return plume.pill.flash(plume, message, is_error, seconds);
    }
    if text.given_up.load(Ordering::Relaxed) {
        return keep_cancelled(plume, ctx, &result);
    }
    let mut command_seconds = 0.0;
    if text.command {
        let asked = Instant::now();
        // An app that does not show its selection lets it be copied.
        let selection = plume_platform::selected_text().or_else(plume_platform::selected_text_by_copy).filter(|text| !text.is_empty());
        match cleanup::command(plume.as_ref(), &result.text, selection.as_deref(), settings, lang) {
            Ok(written) => result.text = written,
            Err(error) => {
                log::error!("dictation {sid}: command mode failed: {error}");
                return plume.pill.flash(plume, &error.to_string(), true, 3.5);
            }
        }
        command_seconds = asked.elapsed().as_secs_f64();
        if text.given_up.load(Ordering::Relaxed) {
            return keep_cancelled(plume, ctx, &result);
        }
    }
    insert(plume, &result.text);
    let waited = stopped.elapsed().as_secs_f64();
    log::info!("dictation {sid}: text inserted in {} ({} characters, waited {waited:.2}s)", ctx.app_id, result.text.chars().count());
    if settings.auto_learn && !text.command {
        crate::learner::watch(plume, &result.text);
    }
    if result.failed {
        let message = lang.pick("Un passage n'a pas pu être transcrit : menu de Plume > Retranscrire", "A passage could not be transcribed: Plume menu > Transcribe again");
        plume.pill.flash(plume, message, true, 5.0);
    } else if *unplugged {
        plume.pill.flash(plume, lang.pick("Le micro s'est arrêté : le texte s'arrête là", "The microphone stopped: the text ends there"), true, 5.0);
    } else if *lost > 1.0 {
        let message = format!("Le micro a sauté {lost:.0} s : relis le texte");
        plume.pill.flash(plume, lang.pick(&message, &format!("The microphone skipped {lost:.0} s: check the text")), true, 4.0);
    } else if result.ai_problem && settings.polish(ctx.style) {
        let message = lang.pick("IA écartée : texte collé tel que dicté (détail dans l'historique)", "AI set aside: text pasted as dictated (details in the history)");
        plume.pill.flash(plume, message, true, 3.0);
    }
    let engine = match (text.command, &result.ai) {
        (true, _) => settings.polish_engine,
        (false, Some(_)) => settings.engine_for(ctx.style),
        (false, None) => Engine::Off,
    };
    let entry = HistoryEntry { latency: waited, command: text.command, ..entry(ctx, &result, engine.name(lang)) };
    {
        let mut timings = lock(&plume.timings);
        let ai = result.ai_wait + command_seconds;
        timings.push_front(Timing { id: entry.id, date: entry.date, audio: result.seconds, transcription: result.transcription_wait, ai, total: waited });
        timings.truncate(20);
    }
    plume.add_to_history(entry);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_comes_from_the_app_then_from_the_browser_title() {
        let settings = Settings::default();
        let style = |id: &str, title: &str| style_for(&FrontApp { id: id.to_uppercase(), window_title: title.into(), ..Default::default() }, &settings);
        let mail = settings.app_rules.iter().find(|rule| rule.style == Style::Email).unwrap();
        let browser = defaults::BROWSERS[0];
        assert_eq!(style(&mail.bundle_id, "WhatsApp"), Style::Email);
        assert_eq!(style(browser, "Boîte de réception - Gmail"), Style::Email);
        assert_eq!(style(browser, "Recette de crêpes"), Style::Neutral);
        assert_eq!(style("com.example.unknown", "Gmail"), Style::Neutral);
    }
}
