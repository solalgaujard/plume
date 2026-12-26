//! The dictation key: which ones a system offers, and what pressing them means.

use serde::{Deserialize, Serialize};

/// The key held to dictate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Hotkey {
    /// Fn, or Globe (Mac).
    Fn,
    RightOption,
    RightCommand,
    /// On both systems.
    RightControl,
    /// Ctrl and Windows held together (Windows).
    CtrlWin,
}

impl Hotkey {
    /// The keys of this system, its default first.
    pub fn available() -> &'static [Hotkey] {
        if cfg!(target_os = "windows") {
            &[Hotkey::CtrlWin, Hotkey::RightControl]
        } else {
            &[Hotkey::Fn, Hotkey::RightOption, Hotkey::RightCommand, Hotkey::RightControl]
        }
    }

    /// This key, or the default one when it comes from the settings of another system.
    pub fn on_this_system(self) -> Hotkey {
        if Hotkey::available().contains(&self) { self } else { Hotkey::available()[0] }
    }
}

/// What the machine asks the app to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Begin { command: bool, hands_free: bool },
    End,
    Cancel { silent: bool },
    LockHandsFree,
    SwitchToCommand,
    PasteLast,
}

/// An ordinary key, as far as a dictation is concerned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Space,
    Escape,
    PasteLast,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The dictation key goes down or up. `command`: the modifier of the command mode is held.
    Hotkey { down: bool, command: bool },
    /// Another modifier changed.
    Modifier { command: bool },
    /// An ordinary key goes down. `busy`: a dictation is running, or being written.
    Key { key: Key, busy: bool },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Output {
    pub action: Option<Action>,
    /// The event must not reach the app in front.
    pub swallow: bool,
}

impl Output {
    fn act(action: Action) -> Output {
        Output { action: Some(action), swallow: false }
    }

    fn take(action: Action) -> Output {
        Output { action: Some(action), swallow: true }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    Idle,
    Holding { since: f64 },
    HandsFree,
}

/// Turns dated keyboard events into actions. Hold: dictate, release: insert. Two taps, or the key and Space:
/// hands-free, and one press to finish. The key and a modifier: command mode. Escape: cancel.
#[derive(Clone, Debug)]
pub struct HotkeyMachine {
    state: State,
    key_is_down: bool,
    last_tap: f64,
    ignore_next_up: bool,
}

impl Default for HotkeyMachine {
    fn default() -> HotkeyMachine {
        HotkeyMachine { state: State::Idle, key_is_down: false, last_tap: f64::NEG_INFINITY, ignore_next_up: false }
    }
}

impl HotkeyMachine {
    /// Another key pressed this soon: the dictation key was used as a modifier (Fn and an arrow).
    const MODIFIER_WINDOW: f64 = 1.0;
    /// A press shorter than this dictates nothing. Two of them this close start hands-free.
    const TAP: f64 = 0.3;
    const DOUBLE_TAP: f64 = 0.4;

    pub fn handle(&mut self, event: Event, now: f64) -> Output {
        match event {
            Event::Hotkey { down: true, command } if !self.key_is_down => {
                self.key_is_down = true;
                self.pressed(command, now)
            }
            Event::Hotkey { down: false, .. } if self.key_is_down => {
                self.key_is_down = false;
                self.released(now)
            }
            Event::Modifier { command: true } if matches!(self.state, State::Holding { .. }) => Output::act(Action::SwitchToCommand),
            Event::Key { key, busy } => self.typed(key, busy, now),
            _ => Output::default(),
        }
    }

    fn pressed(&mut self, command: bool, now: f64) -> Output {
        match self.state {
            State::Idle => {
                let hands_free = now - self.last_tap < Self::DOUBLE_TAP;
                self.last_tap = f64::NEG_INFINITY;
                self.ignore_next_up = hands_free;
                self.state = if hands_free { State::HandsFree } else { State::Holding { since: now } };
                Output::act(Action::Begin { command, hands_free })
            }
            State::HandsFree => {
                self.leave();
                Output::act(Action::End)
            }
            State::Holding { .. } => Output::default(),
        }
    }

    fn released(&mut self, now: f64) -> Output {
        if std::mem::take(&mut self.ignore_next_up) {
            return Output::default();
        }
        let State::Holding { since } = self.state else { return Output::default() };
        self.state = State::Idle;
        if now - since >= Self::TAP {
            return Output::act(Action::End);
        }
        self.last_tap = now;
        Output::act(Action::Cancel { silent: true })
    }

    fn typed(&mut self, key: Key, busy: bool, now: f64) -> Output {
        match (self.state, key) {
            (State::Idle, Key::PasteLast) => Output::take(Action::PasteLast),
            (State::Idle, Key::Escape) if busy => Output::take(Action::Cancel { silent: false }),
            (State::Holding { .. }, Key::Space) => {
                self.state = State::HandsFree;
                self.ignore_next_up = true;
                Output::take(Action::LockHandsFree)
            }
            (State::Holding { .. } | State::HandsFree, Key::Escape) => {
                self.leave();
                Output::take(Action::Cancel { silent: false })
            }
            // Later than that, it is a key hit by mistake while speaking.
            (State::Holding { since }, _) if now - since < Self::MODIFIER_WINDOW => {
                self.leave();
                Output::act(Action::Cancel { silent: true })
            }
            _ => Output::default(),
        }
    }

    /// Back to rest. If the key is held, its release means nothing.
    fn leave(&mut self) {
        self.state = State::Idle;
        self.ignore_next_up = self.key_is_down;
    }

    /// A dictation started by a click: a press of the key will end it.
    pub fn enter_hands_free(&mut self) {
        self.state = State::HandsFree;
        self.ignore_next_up = false;
    }

    /// The app ended the dictation by itself.
    pub fn reset(&mut self) {
        self.leave();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOWN: Event = Event::Hotkey { down: true, command: false };
    const UP: Event = Event::Hotkey { down: false, command: false };

    fn key(key: Key) -> Event {
        Event::Key { key, busy: true }
    }

    fn begin(command: bool, hands_free: bool) -> Output {
        Output::act(Action::Begin { command, hands_free })
    }

    /// Plays events and checks what each one gives.
    fn play(machine: &mut HotkeyMachine, script: &[(f64, Event, Output)]) {
        for (at, event, expected) in script {
            assert_eq!(machine.handle(*event, *at), *expected, "{event:?} at {at}");
        }
    }

    #[test]
    fn hold_to_dictate_and_release_to_insert() {
        play(&mut HotkeyMachine::default(), &[(10.0, DOWN, begin(false, false)), (10.1, DOWN, Output::default()), (12.0, UP, Output::act(Action::End))]);
    }

    #[test]
    fn two_taps_dictate_hands_free_until_the_next_press() {
        play(
            &mut HotkeyMachine::default(),
            &[
                (0.0, DOWN, begin(false, false)),
                (0.2, UP, Output::act(Action::Cancel { silent: true })),
                (0.5, DOWN, begin(false, true)),
                (0.6, UP, Output::default()),
                (30.0, key(Key::Other), Output::default()),
                (60.0, DOWN, Output::act(Action::End)),
                (60.2, UP, Output::default()),
                (61.0, DOWN, begin(false, false)),
            ],
        );
        let slow = &[(0.0, DOWN, begin(false, false)), (0.2, UP, Output::act(Action::Cancel { silent: true })), (1.0, DOWN, begin(false, false))];
        play(&mut HotkeyMachine::default(), slow);
    }

    #[test]
    fn a_modifier_means_command_mode() {
        play(&mut HotkeyMachine::default(), &[(0.0, Event::Hotkey { down: true, command: true }, begin(true, false))]);
        play(&mut HotkeyMachine::default(), &[(0.0, DOWN, begin(false, false)), (0.5, Event::Modifier { command: true }, Output::act(Action::SwitchToCommand))]);
        play(&mut HotkeyMachine::default(), &[(0.0, Event::Modifier { command: true }, Output::default())]);
    }

    #[test]
    fn the_dictation_key_still_works_as_a_modifier() {
        let arrow = &[(0.0, DOWN, begin(false, false)), (0.4, key(Key::Other), Output::act(Action::Cancel { silent: true })), (0.6, UP, Output::default())];
        play(&mut HotkeyMachine::default(), arrow);
        // After a second of speech, a key hit by mistake changes nothing.
        let brushed = &[(0.0, DOWN, begin(false, false)), (1.5, key(Key::Other), Output::default()), (240.0, UP, Output::act(Action::End))];
        play(&mut HotkeyMachine::default(), brushed);
    }

    #[test]
    fn space_locks_and_escape_cancels() {
        play(
            &mut HotkeyMachine::default(),
            &[
                (0.0, DOWN, begin(false, false)),
                (0.5, key(Key::Space), Output::take(Action::LockHandsFree)),
                (1.0, UP, Output::default()),
                (5.0, key(Key::Escape), Output::take(Action::Cancel { silent: false })),
                (6.0, DOWN, begin(false, false)),
                (8.0, key(Key::Escape), Output::take(Action::Cancel { silent: false })),
                (8.5, UP, Output::default()),
            ],
        );
    }

    #[test]
    fn at_rest_only_the_keys_of_plume_are_taken() {
        let mut machine = HotkeyMachine::default();
        let at_rest = |key: Key| Event::Key { key, busy: false };
        play(
            &mut machine,
            &[
                (0.0, key(Key::Escape), Output::take(Action::Cancel { silent: false })),
                (0.0, at_rest(Key::Escape), Output::default()),
                (0.0, at_rest(Key::PasteLast), Output::take(Action::PasteLast)),
                (0.0, at_rest(Key::Other), Output::default()),
            ],
        );
    }

    #[test]
    fn the_app_can_start_and_stop_a_dictation_itself() {
        let mut machine = HotkeyMachine::default();
        machine.enter_hands_free();
        play(&mut machine, &[(5.0, DOWN, Output::act(Action::End)), (5.1, UP, Output::default()), (7.0, DOWN, begin(false, false))]);
        machine.reset();
        play(&mut machine, &[(1300.0, UP, Output::default()), (1310.0, DOWN, begin(false, false))]);
    }
}
