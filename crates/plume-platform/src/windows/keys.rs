//! The keyboard and the mouse: low-level hooks hear the dictation key and the clicks on the pill, and Plume presses
//! Ctrl+V itself.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{mpsc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetLastInputInfo, SendInput, INPUT, INPUT_0, LASTINPUTINFO, INPUT_KEYBOARD, KEYBDINPUT,
    KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_ESCAPE, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU,
    VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, KillTimer, PostThreadMessageW, SetTimer, SetWindowsHookExW,
    TranslateMessage, UnhookWindowsHookEx, HHOOK, WM_TIMER, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT, WH_KEYBOARD_LL,
    WH_MOUSE_LL, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use plume_core::lock;

use crate::{Hotkey, InputEvent, InputHandler, Key, PlatformError};

/// Marks the key presses Plume sends itself, so that the hook ignores them ("DICT").
const MARKER: usize = 0x4449_4354;
pub const VK_V: u16 = 0x56;
pub const VK_C: u16 = 0x43;
/// An unassigned virtual key. Sent while the Windows key is down, it keeps the Start menu from opening when
/// the key is released (the same trick as AutoHotkey's menu mask key).
const VK_MASK: u16 = 0xE8;

#[derive(Default)]
struct Keys {
    left_ctrl: bool,
    right_ctrl: bool,
    left_win: bool,
    right_win: bool,
    shift: bool,
    alt: bool,
    /// The dictation key (or combination) is currently held.
    hotkey_down: bool,
}

impl Keys {
    /// A key released on the locked screen (Win+L) or in a window of the administrator was not seen coming up. `current`:
    /// the key of the event, whose new state the system does not say yet.
    fn forget_released(&mut self, current: VIRTUAL_KEY) {
        let modifiers = [
            (&mut self.left_ctrl, VK_LCONTROL),
            (&mut self.right_ctrl, VK_RCONTROL),
            (&mut self.left_win, VK_LWIN),
            (&mut self.right_win, VK_RWIN),
            (&mut self.shift, VK_SHIFT),
            (&mut self.alt, VK_MENU),
        ];
        for (held, key) in modifiers {
            *held &= key == current || is_down(key);
        }
    }
}

struct Hooked {
    handler: InputHandler,
    keys: Keys,
}

/// Hook procedures receive no user data: the state of the one listener lives here.
static HOOKED: Mutex<Option<Hooked>> = Mutex::new(None);
static HOTKEY: Mutex<Hotkey> = Mutex::new(Hotkey::CtrlWin);

pub struct InputListener {
    thread_id: AtomicU32,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl InputListener {
    pub fn start(hotkey: Hotkey, handler: InputHandler) -> Result<InputListener, PlatformError> {
        {
            let mut hooked = lock(&HOOKED);
            if hooked.is_some() {
                return Err(PlatformError::Other("the keyboard listener is already running".into()));
            }
            *hooked = Some(Hooked { handler, keys: Keys::default() });
        }
        *lock(&HOTKEY) = hotkey;
        let (ready_tx, ready_rx) = mpsc::channel::<Result<u32, String>>();
        let thread = std::thread::Builder::new()
            .name("plume-input".into())
            .spawn(move || unsafe {
                // Low-level hooks are called on the thread that installed them, which must pump messages and
                // answer fast: Windows silently unplugs a hook whose thread is slow. The thread therefore runs
                // above the transcription threads, and checks every few seconds that it still hears the keyboard.
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
                let Some(mut hooks) = install_hooks() else {
                    let _ = ready_tx.send(Err("the keyboard hook could not be installed".into()));
                    return;
                };
                LAST_EVENT.store(GetTickCount(), Ordering::Relaxed);
                let timer = SetTimer(None, 0, 3000, None);
                let _ = ready_tx.send(Ok(GetCurrentThreadId()));
                let mut message = MSG::default();
                while GetMessageW(&mut message, None, 0, 0).as_bool() {
                    if message.message == WM_TIMER {
                        if hook_went_deaf() {
                            log::warn!("the keyboard hook stopped receiving events: installed again");
                            remove_hooks(hooks);
                            match install_hooks() {
                                Some(again) => hooks = again,
                                None => break,
                            }
                            LAST_EVENT.store(GetTickCount(), Ordering::Relaxed);
                        }
                        continue;
                    }
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
                let _ = KillTimer(None, timer);
                remove_hooks(hooks);
            })
            .map_err(|e| PlatformError::Other(e.to_string()))?;
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(thread_id)) => {
                Ok(InputListener { thread_id: AtomicU32::new(thread_id), thread: Mutex::new(Some(thread)) })
            }
            Ok(Err(message)) => {
                *lock(&HOOKED) = None;
                Err(PlatformError::Other(message))
            }
            Err(_) => {
                *lock(&HOOKED) = None;
                Err(PlatformError::Other("the keyboard listener did not start".into()))
            }
        }
    }

    pub fn set_hotkey(&self, hotkey: Hotkey) {
        *lock(&HOTKEY) = hotkey;
        if let Some(hooked) = lock(&HOOKED).as_mut() {
            hooked.keys.hotkey_down = false;
        }
    }
}

impl Drop for InputListener {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id.load(Ordering::Relaxed), WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(thread) = lock(&self.thread).take() {
            let _ = thread.join();
        }
        *lock(&HOOKED) = None;
    }
}

/// Tick of the last event either hook received.
static LAST_EVENT: AtomicU32 = AtomicU32::new(0);

unsafe fn install_hooks() -> Option<(HHOOK, HHOOK)> {
    let keyboard = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), None, 0).ok()?;
    match SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), None, 0) {
        Ok(mouse) => Some((keyboard, mouse)),
        Err(_) => {
            let _ = UnhookWindowsHookEx(keyboard);
            None
        }
    }
}

unsafe fn remove_hooks(hooks: (HHOOK, HHOOK)) {
    let _ = UnhookWindowsHookEx(hooks.0);
    let _ = UnhookWindowsHookEx(hooks.1);
}

/// The system saw keyboard or mouse input more than two seconds after the last event the hooks received:
/// Windows unplugged them (it does so, without a word, when a hook was slow to answer).
unsafe fn hook_went_deaf() -> bool {
    let mut last = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    if !GetLastInputInfo(&mut last).as_bool() {
        return false;
    }
    last.dwTime.wrapping_sub(LAST_EVENT.load(Ordering::Relaxed)) as i32 > 2000
}

/// What one key event means. Pure: the hook feeds it and the tests too.
/// Returns the events for the dictation logic and whether the key may be swallowed (never a modifier).
fn on_key(keys: &mut Keys, hotkey: Hotkey, vk: u16, down: bool) -> (Vec<InputEvent>, bool) {
    let vk = VIRTUAL_KEY(vk);
    let mut modifier = true;
    match vk {
        VK_LCONTROL => keys.left_ctrl = down,
        VK_RCONTROL => keys.right_ctrl = down,
        VK_LWIN => keys.left_win = down,
        VK_RWIN => keys.right_win = down,
        VK_LSHIFT | VK_RSHIFT | VK_SHIFT => keys.shift = down,
        VK_LMENU | VK_RMENU | VK_MENU => keys.alt = down,
        _ => modifier = false,
    }
    let ctrl = keys.left_ctrl || keys.right_ctrl;
    let win = keys.left_win || keys.right_win;
    let command = keys.shift;
    if modifier {
        let held = match hotkey {
            Hotkey::RightControl => keys.right_ctrl,
            Hotkey::CtrlWin | Hotkey::Fn | Hotkey::RightOption | Hotkey::RightCommand => ctrl && win,
        };
        let mut events = Vec::new();
        if held != keys.hotkey_down {
            keys.hotkey_down = held;
            events.push(InputEvent::Hotkey { down: held, command });
        } else if matches!(vk, VK_LSHIFT | VK_RSHIFT | VK_SHIFT) {
            events.push(InputEvent::Modifier { command });
        }
        return (events, false);
    }
    if !down {
        return (Vec::new(), false);
    }
    let key = if vk == VK_SPACE {
        Key::Space
    } else if vk == VK_ESCAPE {
        Key::Escape
    } else if vk.0 == VK_V && keys.alt && keys.shift && !ctrl && !win {
        Key::PasteLast
    } else {
        Key::Other
    };
    (vec![InputEvent::Key(key)], true)
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    LAST_EVENT.store(GetTickCount(), Ordering::Relaxed);
    if code >= 0 {
        let info = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
        let message = wparam.0 as u32;
        let down = message == WM_KEYDOWN || message == WM_SYSKEYDOWN;
        let up = message == WM_KEYUP || message == WM_SYSKEYUP;
        if info.dwExtraInfo != MARKER && (down || up) {
            let mut swallow = false;
            let mut engaged = false;
            if let Ok(mut guard) = HOOKED.try_lock() {
                if let Some(hooked) = guard.as_mut() {
                    let hotkey = *lock(&HOTKEY);
                    hooked.keys.forget_released(VIRTUAL_KEY(info.vkCode as u16));
                    let (events, may_swallow) = on_key(&mut hooked.keys, hotkey, info.vkCode as u16, down);
                    for event in events {
                        if matches!(event, InputEvent::Hotkey { down: true, .. }) && hotkey == Hotkey::CtrlWin {
                            engaged = true;
                        }
                        if (hooked.handler)(event) && may_swallow {
                            swallow = true;
                        }
                    }
                }
            }
            if engaged {
                send_keys(&[(VK_MASK, true), (VK_MASK, false)]);
            }
            if swallow {
                return LRESULT(1);
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    LAST_EVENT.store(GetTickCount(), Ordering::Relaxed);
    if code >= 0 {
        let info = &*(lparam.0 as *const MSLLHOOKSTRUCT);
        let (x, y) = (info.pt.x as f64, info.pt.y as f64);
        let event = match wparam.0 as u32 {
            WM_LBUTTONDOWN => Some((InputEvent::MouseDown { x, y }, true)),
            WM_LBUTTONUP => Some((InputEvent::MouseUp { x, y }, true)),
            WM_MOUSEMOVE => Some((InputEvent::MouseMove { x, y }, false)),
            _ => None,
        };
        if let Some((event, may_swallow)) = event {
            let mut swallow = false;
            if let Ok(mut guard) = HOOKED.try_lock() {
                if let Some(hooked) = guard.as_mut() {
                    swallow = (hooked.handler)(event) && may_swallow;
                }
            }
            if swallow {
                return LRESULT(1);
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

/// Sends key presses marked as ours.
pub fn send_keys(keys: &[(u16, bool)]) {
    let inputs: Vec<INPUT> = keys
        .iter()
        .map(|(vk, down)| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(*vk),
                    wScan: 0,
                    dwFlags: if *down { KEYBD_EVENT_FLAGS(0) } else { KEYEVENTF_KEYUP },
                    time: 0,
                    dwExtraInfo: MARKER,
                },
            },
        })
        .collect();
    unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
}

fn is_down(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(vk.0 as i32) as u16 & 0x8000 != 0 }
}

/// A paste sent while the Windows, Alt or Shift key is still held becomes another shortcut (Win+Ctrl+V opens
/// the sound output picker): wait for the keys to come up, for a while.
pub fn wait_for_modifiers_released() {
    let deadline = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < deadline && [VK_LWIN, VK_RWIN, VK_MENU, VK_SHIFT].into_iter().any(is_down) {
        std::thread::sleep(Duration::from_millis(15));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(keys: &mut Keys, hotkey: Hotkey, vk: VIRTUAL_KEY, down: bool) -> (Vec<InputEvent>, bool) {
        on_key(keys, hotkey, vk.0, down)
    }

    #[test]
    fn ctrl_win_is_held_only_when_both_are_down() {
        let mut keys = Keys::default();
        assert_eq!(press(&mut keys, Hotkey::CtrlWin, VK_LCONTROL, true).0, vec![]);
        assert_eq!(
            press(&mut keys, Hotkey::CtrlWin, VK_LWIN, true).0,
            vec![InputEvent::Hotkey { down: true, command: false }]
        );
        // Key repeat of a held modifier changes nothing.
        assert_eq!(press(&mut keys, Hotkey::CtrlWin, VK_LWIN, true).0, vec![]);
        assert_eq!(
            press(&mut keys, Hotkey::CtrlWin, VK_LCONTROL, false).0,
            vec![InputEvent::Hotkey { down: false, command: false }]
        );
        assert_eq!(press(&mut keys, Hotkey::CtrlWin, VK_LWIN, false).0, vec![]);
    }

    #[test]
    fn shift_switches_to_command_mode() {
        let mut keys = Keys::default();
        press(&mut keys, Hotkey::CtrlWin, VK_LSHIFT, true);
        press(&mut keys, Hotkey::CtrlWin, VK_RCONTROL, true);
        assert_eq!(
            press(&mut keys, Hotkey::CtrlWin, VK_RWIN, true).0,
            vec![InputEvent::Hotkey { down: true, command: true }]
        );
        assert_eq!(press(&mut keys, Hotkey::CtrlWin, VK_LSHIFT, false).0, vec![InputEvent::Modifier { command: false }]);
    }

    #[test]
    fn right_control_alone() {
        let mut keys = Keys::default();
        assert_eq!(press(&mut keys, Hotkey::RightControl, VK_LCONTROL, true).0, vec![]);
        assert_eq!(
            press(&mut keys, Hotkey::RightControl, VK_RCONTROL, true).0,
            vec![InputEvent::Hotkey { down: true, command: false }]
        );
        assert_eq!(
            press(&mut keys, Hotkey::RightControl, VK_RCONTROL, false).0,
            vec![InputEvent::Hotkey { down: false, command: false }]
        );
    }

    #[test]
    fn ordinary_keys() {
        let mut keys = Keys::default();
        assert_eq!(press(&mut keys, Hotkey::CtrlWin, VK_SPACE, true), (vec![InputEvent::Key(Key::Space)], true));
        assert_eq!(press(&mut keys, Hotkey::CtrlWin, VK_ESCAPE, true), (vec![InputEvent::Key(Key::Escape)], true));
        assert_eq!(press(&mut keys, Hotkey::CtrlWin, VIRTUAL_KEY(VK_V), true).0, vec![InputEvent::Key(Key::Other)]);
        // Releasing an ordinary key is not an event.
        assert_eq!(press(&mut keys, Hotkey::CtrlWin, VK_SPACE, false), (vec![], false));
        // Alt+Shift+V: paste the last dictation again.
        press(&mut keys, Hotkey::CtrlWin, VK_LMENU, true);
        press(&mut keys, Hotkey::CtrlWin, VK_LSHIFT, true);
        assert_eq!(press(&mut keys, Hotkey::CtrlWin, VIRTUAL_KEY(VK_V), true).0, vec![InputEvent::Key(Key::PasteLast)]);
    }
}
