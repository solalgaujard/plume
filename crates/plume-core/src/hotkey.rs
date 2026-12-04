//! The dictation key: its values per system, and the state machine that turns dated keyboard events into actions
//! (Swift `Hotkey` and `HotkeyMachine`). Key codes and masks of each system belong to the platform crate.

use crate::lang::{Lang, Os};
use crate::settings::string_enum;

string_enum! {
    /// Key held to dictate. macOS values are the Swift ones; `CtrlWin` (Ctrl+Windows, the Windows default) is new.
    /// `RightControl` exists on both systems.
    Hotkey { Fn = "fn", RightOption = "rightOption", RightCommand = "rightCommand", RightControl = "rightControl", CtrlWin = "ctrlWin" }
}

impl Hotkey {
    /// Default key of a system.
    pub fn default_for(os: Os) -> Hotkey {
        match os {
            Os::MacOS => Hotkey::Fn,
            Os::Windows => Hotkey::CtrlWin,
            Os::Linux => Hotkey::RightControl,
        }
    }

    /// Keys offered on a system, in menu order.
    pub fn available(os: Os) -> &'static [Hotkey] {
        match os {
            Os::MacOS => &[Hotkey::Fn, Hotkey::RightOption, Hotkey::RightCommand, Hotkey::RightControl],
            Os::Windows | Os::Linux => &[Hotkey::CtrlWin, Hotkey::RightControl],
        }
    }

    pub fn label(self, lang: Lang) -> &'static str {
        match self {
            Hotkey::Fn => "Fn (Globe)",
            Hotkey::RightOption => lang.pick("Option droite", "Right Option"),
            Hotkey::RightCommand => lang.pick("Commande droite", "Right Command"),
            Hotkey::RightControl => lang.pick("Contrôle droite", "Right Control"),
            Hotkey::CtrlWin => "Ctrl + Windows",
        }
    }

    pub fn short(self, lang: Lang) -> &'static str {
        match self {
            Hotkey::Fn => "Fn",
            Hotkey::RightOption => lang.pick("Option droite", "Right Option"),
            Hotkey::RightCommand => lang.pick("Cmd droite", "Right Cmd"),
            Hotkey::RightControl => lang.pick("Ctrl droite", "Right Ctrl"),
            Hotkey::CtrlWin => "Ctrl + Win",
        }
    }

    /// Name of the modifier that, held with the dictation key, switches to command mode: Ctrl on Mac (Option when
    /// the key is right Control), Shift on Windows.
    pub fn command_modifier_label(self, os: Os, lang: Lang) -> &'static str {
        match os {
            Os::MacOS if self == Hotkey::RightControl => "Option",
            Os::MacOS => "Ctrl",
            Os::Windows | Os::Linux => lang.pick("Maj", "Shift"),
        }
    }
}

/// What the machine asks the app to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Begin { command: bool, hands_free: bool },
    End,
    Cancel { silent: bool },
    LockHandsFree,
    SwitchToCommand,
    PasteLast,
}

/// An ordinary key, as the machine needs to know it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Space,
    Escape,
    PasteLast,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// The dictation key goes down or up (`command`: the command-mode modifier is held).
    Hotkey { down: bool, command: bool },
    /// Another modifier changed while the key is held.
    Modifier { command: bool },
    /// An ordinary key goes down (`session_active`: a dictation is running or being processed in the app).
    Key { key: Key, session_active: bool },
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Output {
    pub actions: Vec<Action>,
    /// The event must not reach the app in front.
    pub swallow: bool,
}

impl Output {
    pub fn new(actions: Vec<Action>, swallow: bool) -> Output {
        Output { actions, swallow }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    Idle,
    Holding { since: f64 },
    HandsFree,
}

/// The dictation key as a pure state machine: dated keyboard events in, actions out. It reads neither the clock nor
/// the keyboard. Hold: dictate, release: insert. Double tap, or key + Space: hands-free (one press to finish).
/// Key + command modifier: command mode. Escape: cancel; paste-last shortcut: paste the last dictation again.
#[derive(Debug, Clone, PartialEq)]
pub struct HotkeyMachine {
    state: State,
    key_is_down: bool,
    last_tap_up: f64,
    ignore_next_up: bool,
}

impl Default for HotkeyMachine {
    fn default() -> Self {
        HotkeyMachine::new()
    }
}

impl HotkeyMachine {
    /// Time during which another key makes the dictation key a plain modifier.
    pub const MODIFIER_WINDOW: f64 = 1.0;
    /// Below this, a press is a "tap": it dictates nothing, and two close taps start hands-free.
    pub const TAP_DURATION: f64 = 0.3;
    pub const DOUBLE_TAP_WINDOW: f64 = 0.4;

    pub fn new() -> HotkeyMachine {
        HotkeyMachine { state: State::Idle, key_is_down: false, last_tap_up: f64::NEG_INFINITY, ignore_next_up: false }
    }

    pub fn handle(&mut self, event: Event, now: f64) -> Output {
        let mut out = Output::default();
        match event {
            Event::Hotkey { down, command } => {
                if down && !self.key_is_down {
                    self.key_is_down = true;
                    self.hotkey_down(command, now, &mut out);
                } else if !down && self.key_is_down {
                    self.key_is_down = false;
                    self.hotkey_up(now, &mut out);
                }
            }
            Event::Modifier { command } => {
                if matches!(self.state, State::Holding { .. }) && command {
                    out.actions.push(Action::SwitchToCommand);
                }
            }
            Event::Key { key, session_active } => match self.state {
                State::Idle => {
                    if key == Key::PasteLast {
                        out = Output::new(vec![Action::PasteLast], true);
                    } else if key == Key::Escape && session_active {
                        // Escape while processing.
                        out = Output::new(vec![Action::Cancel { silent: false }], true);
                    }
                }
                State::Holding { since } => {
                    if key == Key::Space {
                        // Space: hands-free.
                        self.state = State::HandsFree;
                        self.ignore_next_up = true;
                        out = Output::new(vec![Action::LockHandsFree], true);
                    } else if key == Key::Escape {
                        self.state = State::Idle;
                        self.ignore_next_up = true;
                        out = Output::new(vec![Action::Cancel { silent: false }], true);
                    } else if now - since < Self::MODIFIER_WINDOW {
                        // Another key in the first second: the dictation key is used as a modifier (Fn+arrow…), this
                        // is not a dictation. Later, it is a key hit by mistake while speaking: the dictation goes on.
                        self.state = State::Idle;
                        self.ignore_next_up = true;
                        out.actions.push(Action::Cancel { silent: true });
                    }
                }
                State::HandsFree => {
                    if key == Key::Escape {
                        self.state = State::Idle;
                        out = Output::new(vec![Action::Cancel { silent: false }], true);
                    }
                }
            },
        }
        out
    }

    fn hotkey_down(&mut self, command: bool, now: f64, out: &mut Output) {
        match self.state {
            State::Idle => {
                if now - self.last_tap_up < Self::DOUBLE_TAP_WINDOW {
                    self.state = State::HandsFree;
                    self.ignore_next_up = true;
                    self.last_tap_up = f64::NEG_INFINITY;
                    out.actions.push(Action::Begin { command, hands_free: true });
                } else {
                    self.state = State::Holding { since: now };
                    self.ignore_next_up = false;
                    out.actions.push(Action::Begin { command, hands_free: false });
                }
            }
            State::HandsFree => {
                self.state = State::Idle;
                self.ignore_next_up = true;
                out.actions.push(Action::End);
            }
            State::Holding { .. } => {}
        }
    }

    fn hotkey_up(&mut self, now: f64, out: &mut Output) {
        if self.ignore_next_up {
            self.ignore_next_up = false;
            return;
        }
        let State::Holding { since } = self.state else { return };
        self.state = State::Idle;
        if now - since < Self::TAP_DURATION {
            self.last_tap_up = now;
            out.actions.push(Action::Cancel { silent: true });
        } else {
            out.actions.push(Action::End);
        }
    }

    /// Hands-free dictation started otherwise than by the key (click on the pill): a press of the key will end it.
    pub fn enter_hands_free(&mut self) {
        self.state = State::HandsFree;
        self.ignore_next_up = false;
    }

    /// Reset when the app ends a dictation by itself (maximum duration, error, click on the pill).
    pub fn reset(&mut self) {
        self.state = State::Idle;
        self.ignore_next_up = self.key_is_down;
    }

    /// The dictation key was changed in the settings.
    pub fn forget(&mut self) {
        *self = HotkeyMachine::new();
    }
}
