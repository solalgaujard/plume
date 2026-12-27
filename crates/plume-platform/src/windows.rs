//! Windows adapter: low-level keyboard and mouse hooks for the dictation key and the pill, clipboard and
//! Ctrl+V for insertion, UI Automation to read the field in front.

use std::path::Path;
use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};
use std::sync::{mpsc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::core::{w, Interface, HSTRING, PWSTR};
use windows::Win32::Foundation::{CloseHandle, GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{eMultimedia, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::Media::MediaFoundation::{
    MFAudioFormat_PCM, MFCreateMediaType, MFCreateSourceReaderFromURL, MFMediaType_Audio, MFStartup, MFSTARTUP_LITE, MF_MT_AUDIO_BITS_PER_SAMPLE,
    MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_SOURCE_READERF_ENDOFSTREAM,
    MF_SOURCE_READER_ALL_STREAMS, MF_SOURCE_READER_FIRST_AUDIO_STREAM, MF_VERSION,
};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW, SetThreadPriority, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, THREAD_PRIORITY_TIME_CRITICAL,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTextPattern, IUIAutomationTextPattern2,
    IUIAutomationTextRange, IUIAutomationValuePattern, TextPatternRangeEndpoint_Start, TextUnit_Character, UIA_TextPatternId, UIA_ValuePatternId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetLastInputInfo, SendInput, INPUT, INPUT_0, LASTINPUTINFO, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
    VIRTUAL_KEY, VK_CONTROL, VK_ESCAPE, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU,
    VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetCursorPos, GetForegroundWindow, GetMessageW, GetWindowTextW,
    GetWindowThreadProcessId, KillTimer, PostThreadMessageW, SetTimer, SetWindowsHookExW, TranslateMessage,
    SendMessageTimeoutW, UnhookWindowsHookEx, HHOOK, SMTO_NORMAL, WM_NULL, WM_TIMER,
    KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use crate::{AppInfo, FrontApp, Hotkey, InputEvent, InputHandler, Key, Permission, PermissionKind, PlatformError};

/// Marks the key presses Plume sends itself, so that the hook ignores them ("DICT").
const MARKER: usize = 0x4449_4354;
const VK_V: u16 = 0x56;
const VK_C: u16 = 0x43;
/// An unassigned virtual key. Sent while the Windows key is down, it keeps the Start menu from opening when
/// the key is released (the same trick as AutoHotkey's menu mask key).
const VK_MASK: u16 = 0xE8;
const CF_UNICODETEXT: u32 = 13;
const CF_DIB: u32 = 8;
const CF_HDROP: u32 = 15;
const CF_DIBV5: u32 = 17;

// ---------------------------------------------------------------------------------------------------------------
// Keyboard and mouse hooks
// ---------------------------------------------------------------------------------------------------------------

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
static HOTKEY: AtomicU8 = AtomicU8::new(0);

fn encode(hotkey: Hotkey) -> u8 {
    match hotkey {
        Hotkey::RightControl => 1,
        _ => 0, // Ctrl+Win, and any key this system does not have
    }
}

fn current_hotkey() -> Hotkey {
    if HOTKEY.load(Ordering::Relaxed) == 1 {
        Hotkey::RightControl
    } else {
        Hotkey::CtrlWin
    }
}

pub struct InputListener {
    thread_id: AtomicU32,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl InputListener {
    pub fn start(hotkey: Hotkey, handler: InputHandler) -> Result<InputListener, PlatformError> {
        {
            let mut hooked = HOOKED.lock().unwrap_or_else(|p| p.into_inner());
            if hooked.is_some() {
                return Err(PlatformError::Other("the keyboard listener is already running".into()));
            }
            *hooked = Some(Hooked { handler, keys: Keys::default() });
        }
        HOTKEY.store(encode(hotkey), Ordering::Relaxed);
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
                *HOOKED.lock().unwrap_or_else(|p| p.into_inner()) = None;
                Err(PlatformError::Other(message))
            }
            Err(_) => {
                *HOOKED.lock().unwrap_or_else(|p| p.into_inner()) = None;
                Err(PlatformError::Other("the keyboard listener did not start".into()))
            }
        }
    }

    pub fn set_hotkey(&self, hotkey: Hotkey) {
        HOTKEY.store(encode(hotkey), Ordering::Relaxed);
        if let Some(hooked) = HOOKED.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
            hooked.keys.hotkey_down = false;
        }
    }
}

impl Drop for InputListener {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id.load(Ordering::Relaxed), WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(thread) = self.thread.lock().unwrap_or_else(|p| p.into_inner()).take() {
            let _ = thread.join();
        }
        *HOOKED.lock().unwrap_or_else(|p| p.into_inner()) = None;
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
            _ => ctrl && win,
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
                    let hotkey = current_hotkey();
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
fn send_keys(keys: &[(u16, bool)]) {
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
fn wait_for_modifiers_released() {
    let deadline = Instant::now() + Duration::from_millis(1500);
    while Instant::now() < deadline && [VK_LWIN, VK_RWIN, VK_MENU, VK_SHIFT].into_iter().any(is_down) {
        std::thread::sleep(Duration::from_millis(15));
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Clipboard and paste
// ---------------------------------------------------------------------------------------------------------------

/// The clipboard is shared and may be held by another app for a moment: a few tries.
fn with_clipboard<R>(work: impl FnOnce() -> R) -> Option<R> {
    for _ in 0..100 {
        if unsafe { OpenClipboard(None) }.is_ok() {
            let result = work();
            unsafe {
                let _ = CloseClipboard();
            }
            return Some(result);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    None
}

/// What the clipboard holds in a format, as bytes.
fn read_format(format: u32) -> Option<Vec<u8>> {
    unsafe {
        let global = HGLOBAL(GetClipboardData(format).ok()?.0);
        let pointer = GlobalLock(global) as *const u8;
        if pointer.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(pointer, GlobalSize(global)).to_vec();
        let _ = GlobalUnlock(global);
        Some(bytes)
    }
}

fn read_clipboard_text() -> Option<String> {
    let bytes = with_clipboard(|| read_format(CF_UNICODETEXT)).flatten()?;
    let units: Vec<u16> = bytes.as_chunks().0.iter().map(|pair| u16::from_le_bytes(*pair)).take_while(|unit| *unit != 0).collect();
    Some(String::from_utf16_lossy(&units))
}

/// The formats worth giving back: text, rich text, pictures, files.
fn kept_formats() -> [u32; 7] {
    unsafe {
        [
            CF_UNICODETEXT,
            CF_DIBV5,
            CF_DIB,
            CF_HDROP,
            RegisterClipboardFormatW(w!("HTML Format")),
            RegisterClipboardFormatW(w!("Rich Text Format")),
            RegisterClipboardFormatW(w!("PNG")),
        ]
    }
}

fn snapshot() -> Vec<(u32, Vec<u8>)> {
    with_clipboard(|| kept_formats().into_iter().filter_map(|format| Some((format, read_format(format)?))).collect()).unwrap_or_default()
}

/// Replaces the whole content of the clipboard.
fn write_formats(content: &[(u32, Vec<u8>)]) -> bool {
    with_clipboard(|| {
        let _ = unsafe { EmptyClipboard() };
        content.iter().all(|(format, bytes)| set_global(*format, bytes))
    })
    .unwrap_or(false)
}

fn set_global(format: u32, bytes: &[u8]) -> bool {
    unsafe {
        let Ok(global) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) else { return false };
        let pointer = GlobalLock(global) as *mut u8;
        if pointer.is_null() {
            let _ = GlobalFree(Some(global));
            return false;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer, bytes.len());
        let _ = GlobalUnlock(global);
        // On success the system owns the memory.
        if SetClipboardData(format, Some(HANDLE(global.0))).is_err() {
            let _ = GlobalFree(Some(global));
            return false;
        }
        true
    }
}

/// `passing`: kept out of the clipboard history (Win+V) and of the cloud.
fn write_clipboard_text(text: &str, passing: bool) -> bool {
    let mut content = vec![(CF_UNICODETEXT, text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect())];
    if passing {
        for name in [w!("ExcludeClipboardContentFromMonitorProcessing"), w!("CanIncludeInClipboardHistory"), w!("CanUploadToCloudClipboard")] {
            content.push((unsafe { RegisterClipboardFormatW(name) }, vec![0; 4]));
        }
    }
    write_formats(&content)
}

/// Sends a message to a window, and waits for its answer for a while.
fn send_message(window: HWND, message: u32, at_most: Duration) -> Option<usize> {
    let mut answer = 0;
    let answered = unsafe { SendMessageTimeoutW(window, message, WPARAM(0), LPARAM(0), SMTO_NORMAL, at_most.as_millis() as u32, Some(&mut answer)) };
    (answered.0 != 0).then_some(answer)
}

/// Presses Ctrl and a key, in the name of the person.
fn press_with_control(key: u16) {
    send_keys(&[(VK_CONTROL.0, true), (key, true), (key, false), (VK_CONTROL.0, false)]);
}

pub fn insert_text(text: &str, keep_clipboard: bool, not_taken: Box<dyn FnOnce(bool) + Send>) {
    const GIVEN_BACK_AFTER: Duration = Duration::from_millis(900);
    // A second text waits until the clipboard is back from the first.
    static INSERTING: Mutex<()> = Mutex::new(());
    let text = text.to_string();
    let (pressed, when_pressed) = mpsc::channel();
    std::thread::spawn(move || {
        let _alone = INSERTING.lock();
        wait_for_modifiers_released();
        let before = snapshot();
        if !write_clipboard_text(&text, true) {
            log::error!("the clipboard could not be written: nothing inserted");
            return not_taken(false);
        }
        let sequence = unsafe { GetClipboardSequenceNumber() };
        press_with_control(VK_V);
        let _ = pressed.send(());
        // An app that does not answer yet must find the text when it does.
        send_message(unsafe { GetForegroundWindow() }, WM_NULL, Duration::from_secs(5));
        std::thread::sleep(GIVEN_BACK_AFTER);
        // Unless something else was copied meanwhile.
        if keep_clipboard && unsafe { GetClipboardSequenceNumber() } == sequence {
            write_formats(&before);
        }
    });
    let _ = when_pressed.recv();
}

/// The keys of a shortcut follow the layout by themselves on Windows.
pub fn read_keyboard_layout() {}

pub fn copy_to_clipboard(text: &str) {
    write_clipboard_text(text, false);
}

pub fn selected_text_by_copy() -> Option<String> {
    wait_for_modifiers_released();
    let before = snapshot();
    let sequence = unsafe { GetClipboardSequenceNumber() };
    press_with_control(VK_C);
    let asked = Instant::now();
    while unsafe { GetClipboardSequenceNumber() } == sequence && asked.elapsed() < Duration::from_secs(1) {
        std::thread::sleep(Duration::from_millis(20));
    }
    if unsafe { GetClipboardSequenceNumber() } == sequence {
        return None;
    }
    let text = read_clipboard_text();
    write_formats(&before);
    text.filter(|text| !text.is_empty())
}

/// Media Foundation reads what Windows can play. The sound is written as it is: its rate and channels are converted later.
pub fn convert_to_wav(from: &Path, to: &Path) -> bool {
    decode(from).and_then(|(format, sound)| {
        let header = [b"RIFF".as_slice(), &(sound.len() as u32 + 36).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &format, b"data", &(sound.len() as u32).to_le_bytes()];
        std::fs::write(to, [header.concat(), sound].concat()).map_err(Into::into)
    })
    .inspect_err(|error| log::warn!("{} cannot be read: {error}", from.display()))
    .is_ok()
}

/// The sound of a file in 16-bit samples, with the 16 bytes that describe its format in a WAV file.
fn decode(file: &Path) -> windows::core::Result<([u8; 16], Vec<u8>)> {
    const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(file), None)?;
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        reader.SetStreamSelection(AUDIO, true)?;
        let samples = MFCreateMediaType()?;
        samples.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        samples.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
        samples.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        reader.SetCurrentMediaType(AUDIO, None, &samples)?;
        let kind = reader.GetCurrentMediaType(AUDIO)?;
        let (channels, rate) = (kind.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?, kind.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?);
        // Uncompressed (1), channels, rate, bytes per second, bytes per frame, 16 bits.
        let numbers = [1 | (channels << 16), rate, rate * channels * 2, (channels * 2) | (16 << 16)].map(u32::to_le_bytes);
        let mut format = [0; 16];
        format.copy_from_slice(numbers.as_flattened());

        let mut sound = Vec::new();
        loop {
            let (mut flags, mut sample) = (0, None);
            reader.ReadSample(AUDIO, 0, None, Some(&mut flags), None, Some(&mut sample))?;
            if let Some(sample) = sample {
                let buffer = sample.ConvertToContiguousBuffer()?;
                let (mut data, mut length) = (std::ptr::null_mut(), 0);
                buffer.Lock(&mut data, None, Some(&mut length))?;
                sound.extend_from_slice(std::slice::from_raw_parts(data, length as usize));
                buffer.Unlock()?;
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Ok((format, sound));
            }
        }
    }
}

pub fn cursor_position() -> (f64, f64) {
    let mut point = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut point);
    }
    (point.x as f64, point.y as f64)
}

// ---------------------------------------------------------------------------------------------------------------
// Front app
// ---------------------------------------------------------------------------------------------------------------

pub fn front_app() -> FrontApp {
    unsafe {
        let window: HWND = GetForegroundWindow();
        if window.0.is_null() {
            return FrontApp::default();
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(window, Some(&mut pid));
        let mut title = [0u16; 512];
        let length = GetWindowTextW(window, &mut title).max(0) as usize;
        let path = process_path(pid).unwrap_or_default();
        let file = path.rsplit(['\\', '/']).next().unwrap_or_default();
        FrontApp {
            id: file.to_lowercase(),
            name: display_name(file),
            window_title: String::from_utf16_lossy(&title[..length]),
            pid,
        }
    }
}

fn process_path(pid: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut size = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut size);
        let _ = CloseHandle(process);
        result.ok()?;
        Some(String::from_utf16_lossy(&buffer[..size as usize]))
    }
}

/// `WindowsTerminal.exe` reads better as "WindowsTerminal": the executable name without its extension.
fn display_name(file: &str) -> String {
    let stem = file.strip_suffix(".exe").or_else(|| file.strip_suffix(".EXE")).unwrap_or(file);
    let mut chars = stem.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// UI Automation: the field in front
// ---------------------------------------------------------------------------------------------------------------

thread_local! {
    /// One automation client per thread that asks (COM objects stay on their thread).
    static AUTOMATION: Option<IUIAutomation> = unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()
    };
}

fn focused_element() -> Option<IUIAutomationElement> {
    AUTOMATION.with(|automation| unsafe { automation.as_ref()?.GetFocusedElement().ok() })
}

fn text_pattern(element: &IUIAutomationElement) -> Option<IUIAutomationTextPattern> {
    unsafe { element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId).ok() }
}

fn first_selection(pattern: &IUIAutomationTextPattern) -> Option<IUIAutomationTextRange> {
    unsafe {
        let ranges = pattern.GetSelection().ok()?;
        if ranges.Length().ok()? < 1 {
            return None;
        }
        ranges.GetElement(0).ok()
    }
}

pub fn focused_text() -> Option<String> {
    let element = focused_element()?;
    unsafe {
        if let Some(pattern) = text_pattern(&element) {
            if let Ok(range) = pattern.DocumentRange() {
                // Capped: a whole document is not a field to learn from.
                if let Ok(text) = range.GetText(20_000) {
                    return Some(text.to_string());
                }
            }
        }
        let value = element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).ok()?;
        value.CurrentValue().ok().map(|text| text.to_string())
    }
}

/// The character just before a range that starts at the caret.
fn char_before(range: &IUIAutomationTextRange) -> Option<char> {
    unsafe {
        let before = range.Clone().ok()?;
        // Stretch the start one character back, then read up to the old start.
        let moved = before.MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, -1).ok()?;
        if moved == 0 {
            return None;
        }
        let selected = range.GetText(-1).map(|t| t.to_string()).unwrap_or_default();
        let text = before.GetText(-1).ok()?.to_string();
        text.strip_suffix(selected.as_str()).unwrap_or(&text).chars().last()
    }
}

/// Caret of a classic edit control (Notepad, many dialogs), which answers a window message when it has no
/// text pattern: the character before it, read from the value of the field.
fn char_before_in_edit_control(element: &IUIAutomationElement) -> Option<char> {
    use windows::Win32::UI::WindowsAndMessaging::{GetGUIThreadInfo, GUITHREADINFO};
    const EM_GETSEL: u32 = 0x00B0;
    unsafe {
        let window = GetForegroundWindow();
        let thread = GetWindowThreadProcessId(window, None);
        let mut info = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        GetGUIThreadInfo(thread, &mut info).ok()?;
        if info.hwndFocus.0.is_null() {
            return None;
        }
        // The answer packs the start of the selection in its low word (fields under 65 535 characters).
        let answer = send_message(info.hwndFocus, EM_GETSEL, Duration::from_millis(250))?;
        let start = answer & 0xFFFF;
        if start == 0 || start == 0xFFFF {
            return None;
        }
        let value = element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).ok()?.CurrentValue().ok()?.to_string();
        let units: Vec<u16> = value.encode_utf16().collect();
        char::decode_utf16(units.get(..start)?.iter().copied()).last()?.ok()
    }
}

pub fn char_before_cursor() -> Option<char> {
    let element = focused_element()?;
    if let Some(pattern) = text_pattern(&element) {
        // The caret itself where the app gives it, the start of the selection otherwise.
        let caret = unsafe {
            pattern.cast::<IUIAutomationTextPattern2>().ok().and_then(|p2| {
                let mut active = windows::core::BOOL(0);
                p2.GetCaretRange(&mut active).ok()
            })
        };
        if let Some(found) = caret.or_else(|| first_selection(&pattern)).and_then(|range| char_before(&range)) {
            return Some(found);
        }
    }
    char_before_in_edit_control(&element)
}

/// What the focused field answers to each question Plume asks it: for diagnostics, never the text itself.
pub fn describe_focus() -> String {
    let Some(element) = focused_element() else { return "no focused element".into() };
    unsafe {
        let class = element.CurrentClassName().map(|s| s.to_string()).unwrap_or_default();
        let framework = element.CurrentFrameworkId().map(|s| s.to_string()).unwrap_or_default();
        let control = element.CurrentControlType().map(|t| t.0).unwrap_or(0);
        let mut out = format!("class={class} framework={framework} controlType={control}");
        match element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) {
            Ok(value) => out += &format!(" value={:?}", value.CurrentValue().map(|v| v.to_string().chars().count()).map_err(|e| e.code().0)),
            Err(error) => out += &format!(" value=none({:#x})", error.code().0),
        }
        match element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) {
            Err(error) => out += &format!(" text=none({:#x})", error.code().0),
            Ok(pattern) => {
                out += &format!(" text=yes document={:?}", pattern.DocumentRange().and_then(|r| r.GetText(-1)).map(|t| t.to_string().chars().count()).map_err(|e| e.code().0));
                match pattern.GetSelection() {
                    Err(error) => out += &format!(" selection=error({:#x})", error.code().0),
                    Ok(ranges) => {
                        let length = ranges.Length().unwrap_or(-1);
                        out += &format!(" selections={length}");
                        if let Ok(range) = ranges.GetElement(0) {
                            out += &format!(" selected={:?}", range.GetText(-1).map(|t| t.to_string().chars().count()).map_err(|e| e.code().0));
                            if let Ok(copy) = range.Clone() {
                                out += &format!(" moveBack={:?}", copy.MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, -1).map_err(|e| e.code().0));
                            }
                        }
                    }
                }
                let caret = pattern.cast::<IUIAutomationTextPattern2>().map(|p2| {
                    let mut active = windows::core::BOOL(0);
                    p2.GetCaretRange(&mut active).is_ok()
                });
                out += &format!(" caretRange={caret:?}");
            }
        }
        out
    }
}

pub fn selected_text() -> Option<String> {
    let element = focused_element()?;
    let pattern = text_pattern(&element)?;
    match first_selection(&pattern) {
        Some(range) => unsafe { range.GetText(-1).ok().map(|text| text.to_string()) },
        None => Some(String::new()),
    }
}

pub fn set_accessibility_tree(_pid: u32, _on: bool) {
    // Chromium switches its accessibility tree on by itself when a UI Automation client asks.
}

// ---------------------------------------------------------------------------------------------------------------
// Permissions
// ---------------------------------------------------------------------------------------------------------------

pub fn permission(_kind: PermissionKind) -> Permission {
    // Windows has no per-app prompt for desktop apps; a microphone blocked in the privacy settings shows
    // up as a recording error.
    Permission::Granted
}

pub fn request_permission(kind: PermissionKind) {
    open_permission_settings(kind);
}

pub fn open_permission_settings(kind: PermissionKind) {
    if kind == PermissionKind::Microphone {
        let _ = hidden("cmd").args(["/C", "start", "", "ms-settings:privacy-microphone"]).spawn();
    }
}

/// A command that runs without a window. Plume has no console: a console program started the plain way gets a
/// console window of its own, which flashes on the screen and takes the keyboard focus from the app the person
/// is writing in. Every command of this file goes through here (a test below reads the file to make sure).
fn hidden(program: &str) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = std::process::Command::new(program);
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

pub fn fn_key_does_nothing() -> Option<bool> {
    None
}

// ---------------------------------------------------------------------------------------------------------------
// System volume
// ---------------------------------------------------------------------------------------------------------------

static DUCKED: Mutex<Option<f32>> = Mutex::new(None);

fn endpoint_volume() -> Option<IAudioEndpointVolume> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
        device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok()
    }
}

pub fn duck_volume() {
    let mut ducked = DUCKED.lock().unwrap_or_else(|p| p.into_inner());
    if ducked.is_some() {
        return;
    }
    let Some(endpoint) = endpoint_volume() else { return };
    unsafe {
        let Ok(volume) = endpoint.GetMasterVolumeLevelScalar() else { return };
        if volume <= 0.02 {
            return;
        }
        *ducked = Some(volume);
        let _ = endpoint.SetMasterVolumeLevelScalar(volume * 0.25, std::ptr::null());
    }
}

pub fn restore_volume() {
    let Some(volume) = DUCKED.lock().unwrap_or_else(|p| p.into_inner()).take() else { return };
    if let Some(endpoint) = endpoint_volume() {
        unsafe {
            let _ = endpoint.SetMasterVolumeLevelScalar(volume, std::ptr::null());
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// System facts
// ---------------------------------------------------------------------------------------------------------------

pub fn system_locale() -> String {
    let mut buffer = [0u16; 85]; // LOCALE_NAME_MAX_LENGTH
    let length = unsafe { windows::Win32::Globalization::GetUserDefaultLocaleName(&mut buffer) };
    if length > 1 {
        String::from_utf16_lossy(&buffer[..length as usize - 1])
    } else {
        "en-US".into()
    }
}

pub fn os_version() -> String {
    // Asked once: the answer does not change, and the app asks every time it describes the system.
    static VERSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    VERSION
        .get_or_init(|| {
            // `ver` prints "Microsoft Windows [Version 10.0.26100.2314]"; Windows 11 starts at build 22000.
            let output = hidden("cmd").args(["/C", "ver"]).output().ok();
            let text = output.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
            let build = text.rsplit('.').nth(1).and_then(|b| b.parse::<u32>().ok());
            match build {
                Some(build) if build >= 22_000 => format!("Windows 11 ({build})"),
                Some(build) => format!("Windows 10 ({build})"),
                None => "Windows".into(),
            }
        })
        .clone()
}

pub fn spelling_known(word: &str, languages: &[&str]) -> Option<bool> {
    use windows::Win32::Globalization::{ISpellCheckerFactory, SpellCheckerFactory};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let factory: ISpellCheckerFactory = CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let text = HSTRING::from(word);
        let mut asked = false;
        for language in languages {
            // The checker wants a full tag; the two languages Plume asks about map to their main variant.
            let tag = HSTRING::from(match *language {
                "fr" => "fr-FR",
                "en" => "en-US",
                other => other,
            });
            if !factory.IsSupported(&tag).map(|b| b.as_bool()).unwrap_or(false) {
                continue;
            }
            let Ok(checker) = factory.CreateSpellChecker(&tag) else { continue };
            let Ok(errors) = checker.Check(&text) else { continue };
            asked = true;
            // S_FALSE (no next error) comes back as Ok(None)-like: an Err or an empty slot both mean "no error".
            let mut next = None;
            let status = errors.Next(&mut next);
            if status.0 != 0 || next.is_none() {
                return Some(true);
            }
        }
        asked.then_some(false)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Apps of this machine
// ---------------------------------------------------------------------------------------------------------------

/// Windows has no cheap way to say whether an executable name is installed: every rule is shown as present.
pub fn app_info(id: &str) -> Option<AppInfo> {
    Some(AppInfo { id: id.to_string(), name: display_name(id), icon: None })
}

unsafe extern "system" fn collect_window(window: HWND, lparam: LPARAM) -> windows::core::BOOL {
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowTextLengthW, IsWindowVisible};
    let apps = &mut *(lparam.0 as *mut Vec<AppInfo>);
    if IsWindowVisible(window).as_bool() && GetWindowTextLengthW(window) > 0 {
        let mut pid = 0u32;
        GetWindowThreadProcessId(window, Some(&mut pid));
        if let Some(path) = process_path(pid) {
            let file = path.rsplit(['\\', '/']).next().unwrap_or_default();
            let id = file.to_lowercase();
            if !id.is_empty() && !apps.iter().any(|a| a.id == id) {
                apps.push(AppInfo { name: display_name(file), id, icon: None });
            }
        }
    }
    true.into()
}

/// The apps that have a visible window with a title.
pub fn running_apps() -> Vec<AppInfo> {
    let mut apps: Vec<AppInfo> = Vec::new();
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::EnumWindows(Some(collect_window), LPARAM(&mut apps as *mut _ as isize));
    }
    apps
}

#[cfg(test)]
mod tests {
    /// A console program started without `hidden` opens a console window in front of the person's app.
    #[test]
    fn every_command_runs_without_a_window() {
        let source = include_str!("windows.rs");
        let plain = ["Command", "::new("].concat();
        let uses: Vec<usize> = source.match_indices(&plain).map(|(i, _)| i).collect();
        assert_eq!(uses.len(), 1, "a command is started outside `hidden`");
        let helper = source.find("fn hidden(").expect("the `hidden` helper");
        assert!(uses[0] > helper && uses[0] - helper < 400, "the only plain command must be the one inside `hidden`");
    }

    #[test]
    fn the_version_of_windows_is_read() {
        let version = super::os_version();
        assert!(version.starts_with("Windows 1"), "{version}");
    }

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

    /// On the clipboard of the machine: these tests run on the machines of the continuous integration.
    #[test]
    fn the_previous_clipboard_comes_back_pictures_included() {
        let text: Vec<u8> = "copié avant\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        // A picture of one pixel: a header of 40 bytes, then a colour.
        let picture = [[40, 1, 1, 1 | 24 << 16, 0, 0, 0, 0, 0, 0].map(u32::to_le_bytes).concat(), vec![1, 2, 3, 0]].concat();
        assert!(write_formats(&[(CF_UNICODETEXT, text), (CF_DIB, picture.clone())]));
        let before = snapshot();
        assert!(write_clipboard_text("dictée", true));
        assert_eq!(read_clipboard_text().as_deref(), Some("dictée"));
        assert!(write_formats(&before));
        assert_eq!(read_clipboard_text().as_deref(), Some("copié avant"));
        assert!(snapshot().iter().any(|(format, bytes)| *format == CF_DIB && bytes.starts_with(&picture)));
    }

    #[test]
    fn executable_names() {
        assert_eq!(display_name("code.exe"), "Code");
        assert_eq!(display_name("WindowsTerminal.exe"), "WindowsTerminal");
        assert_eq!(display_name(""), "");
    }
}
