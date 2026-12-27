//! The text of the app in front: read through UI Automation, written through the clipboard.

use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};

use super::keys::{send_keys, wait_for_modifiers_released, VK_C, VK_V};
use windows::core::{w, Interface};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTextPattern, IUIAutomationTextPattern2,
    IUIAutomationTextRange, IUIAutomationValuePattern, TextPatternRangeEndpoint_Start, TextUnit_Character,
    UIA_TextPatternId, UIA_ValuePatternId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_CONTROL;
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId, SendMessageTimeoutW, SMTO_NORMAL, WM_NULL,
};

const CF_UNICODETEXT: u32 = 13;
const CF_DIB: u32 = 8;
const CF_HDROP: u32 = 15;
const CF_DIBV5: u32 = 17;

// ---------------------------------------------------------------------------------------------------------------
// Clipboard and paste
// ---------------------------------------------------------------------------------------------------------------

/// The clipboard is shared and may be held by another app for a moment: it is asked for two seconds.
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

// ---------------------------------------------------------------------------------------------------------------
// The field in front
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
