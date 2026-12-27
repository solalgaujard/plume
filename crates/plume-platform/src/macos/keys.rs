//! The keyboard and the mouse: an event tap hears the dictation key and the clicks on the pill, and Plume presses Cmd+V
//! itself.

use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicPtr, AtomicU16, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use accessibility_sys::AXIsProcessTrusted;
use core_foundation::base::{CFRelease, CFTypeRef, TCFType};
use core_foundation::runloop::{kCFRunLoopCommonModes, CFRunLoop};
use core_foundation::data::CFData;
use core_foundation::string::CFStringRef;
use core_graphics::event::{
    CGEvent, CGEventFlags, CGEventTap, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventType,
    CallbackResult, EventField,
};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};

use plume_core::lock;

use crate::{Hotkey, InputEvent, InputHandler, Key, PlatformError};

/// Marks the key presses Plume sends itself, so that the listener ignores them ("DICT").
const MARKER: i64 = 0x4449_4354;
const KEY_SPACE: i64 = 49;
const KEY_ESCAPE: i64 = 53;

const FLAG_CONTROL: u64 = 0x4_0000;
const FLAG_OPTION: u64 = 0x8_0000;
const FLAG_COMMAND: u64 = 0x10_0000;

/// Virtual key code, device-specific flag bit, and the flag that switches to command mode.
fn spec(hotkey: Hotkey) -> (i64, u64, u64) {
    match hotkey {
        Hotkey::RightOption => (61, 0x40, FLAG_CONTROL),
        Hotkey::RightCommand => (54, 0x10, FLAG_CONTROL),
        // Held with Control, the command modifier cannot be Control itself: Option takes over.
        Hotkey::RightControl => (62, 0x2000, FLAG_OPTION),
        // Fn, and any key this system does not have.
        Hotkey::Fn | Hotkey::CtrlWin => (63, 0x80_0000, FLAG_CONTROL),
    }
}

extern "C" {
    fn CGEventTapEnable(tap: *mut c_void, enable: bool);
    fn CGEventSourceFlagsState(source: i32) -> u64;
    fn CGEventSourceKeyState(source: i32, code: u16) -> bool;
}

fn is_held(hotkey: Hotkey) -> bool {
    const THIS_SESSION: i32 = 0;
    let (code, mask, _) = spec(hotkey);
    unsafe { CGEventSourceFlagsState(THIS_SESSION) & mask != 0 || CGEventSourceKeyState(THIS_SESSION, code as u16) }
}

struct LoopHandle(CFRunLoop);
// CFRunLoopStop may be called from any thread.
unsafe impl Send for LoopHandle {}

pub struct InputListener {
    hotkey: Arc<Mutex<Hotkey>>,
    run_loop: Option<LoopHandle>,
    thread: Option<JoinHandle<()>>,
}

impl InputListener {
    pub fn start(hotkey: Hotkey, handler: InputHandler) -> Result<InputListener, PlatformError> {
        if !unsafe { AXIsProcessTrusted() } {
            return Err(PlatformError::NotPermitted);
        }
        let current = Arc::new(Mutex::new(hotkey));
        let shared = current.clone();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<LoopHandle, PlatformError>>();
        let thread = std::thread::Builder::new()
            .name("plume-input".into())
            .spawn(move || {
                let handler = RefCell::new(handler);
                let port: Arc<AtomicPtr<c_void>> = Arc::new(AtomicPtr::new(std::ptr::null_mut()));
                let port_for_tap = port.clone();
                let tap = CGEventTap::new(
                    CGEventTapLocation::Session,
                    CGEventTapPlacement::HeadInsertEventTap,
                    CGEventTapOptions::Default,
                    vec![
                        CGEventType::FlagsChanged,
                        CGEventType::KeyDown,
                        CGEventType::LeftMouseDown,
                        CGEventType::LeftMouseUp,
                        CGEventType::MouseMoved,
                        CGEventType::LeftMouseDragged,
                    ],
                    move |_proxy, kind, event| {
                        if matches!(kind, CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput) {
                            // An answer was slow, a password is being typed, or the permission was taken back: then
                            // insisting would hold the keyboard of the whole system.
                            log::warn!("macOS stopped the keyboard listener");
                            let port = port_for_tap.load(Ordering::Relaxed);
                            if !port.is_null() && unsafe { AXIsProcessTrusted() } {
                                unsafe { CGEventTapEnable(port, true) };
                            }
                            // The key may have come up meanwhile.
                            if !is_held(*lock(&shared)) {
                                (handler.borrow_mut())(InputEvent::Hotkey { down: false, command: false });
                            }
                            return CallbackResult::Keep;
                        }
                        let Some((input, may_swallow)) = translate(kind, event, *lock(&shared)) else {
                            return CallbackResult::Keep;
                        };
                        let swallow = (handler.borrow_mut())(input);
                        if swallow && may_swallow {
                            CallbackResult::Drop
                        } else {
                            CallbackResult::Keep
                        }
                    },
                );
                let tap = match tap {
                    Ok(tap) => tap,
                    Err(()) => {
                        let _ = ready_tx.send(Err(PlatformError::NotPermitted));
                        return;
                    }
                };
                let Ok(source) = tap.mach_port().create_runloop_source(0) else {
                    let _ = ready_tx.send(Err(PlatformError::Other("no run loop source for the event tap".into())));
                    return;
                };
                port.store(tap.mach_port().as_concrete_TypeRef() as *mut c_void, Ordering::Relaxed);
                let run_loop = CFRunLoop::get_current();
                run_loop.add_source(&source, unsafe { kCFRunLoopCommonModes });
                tap.enable();
                let _ = ready_tx.send(Ok(LoopHandle(run_loop)));
                CFRunLoop::run_current();
                port.store(std::ptr::null_mut(), Ordering::Relaxed);
                drop(tap);
            })
            .map_err(|e| PlatformError::Other(e.to_string()))?;
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(run_loop)) => Ok(InputListener { hotkey: current, run_loop: Some(run_loop), thread: Some(thread) }),
            Ok(Err(error)) => Err(error),
            Err(_) => Err(PlatformError::Other("the keyboard listener did not start".into())),
        }
    }

    pub fn set_hotkey(&self, hotkey: Hotkey) {
        *lock(&self.hotkey) = hotkey;
    }
}

impl Drop for InputListener {
    fn drop(&mut self) {
        if let Some(run_loop) = self.run_loop.take() {
            run_loop.0.stop();
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The event as the dictation logic sees it, and whether swallowing it is allowed (never a modifier).
fn translate(kind: CGEventType, event: &CGEvent, hotkey: Hotkey) -> Option<(InputEvent, bool)> {
    match kind {
        CGEventType::LeftMouseDown | CGEventType::LeftMouseUp | CGEventType::MouseMoved | CGEventType::LeftMouseDragged => {
            let at = event.location();
            let (x, y) = (at.x, at.y);
            Some(match kind {
                CGEventType::LeftMouseDown => (InputEvent::MouseDown { x, y }, true),
                CGEventType::LeftMouseUp => (InputEvent::MouseUp { x, y }, true),
                _ => (InputEvent::MouseMove { x, y }, false),
            })
        }
        CGEventType::FlagsChanged | CGEventType::KeyDown => {
            if event.get_integer_value_field(EventField::EVENT_SOURCE_USER_DATA) == MARKER {
                return None;
            }
            let flags = event.get_flags().bits();
            let code = event.get_integer_value_field(EventField::KEYBOARD_EVENT_KEYCODE);
            let (key_code, device_mask, command_mask) = spec(hotkey);
            let command = flags & command_mask != 0;
            if matches!(kind, CGEventType::FlagsChanged) {
                let input = if code == key_code {
                    InputEvent::Hotkey { down: flags & device_mask != 0, command }
                } else {
                    InputEvent::Modifier { command }
                };
                Some((input, false))
            } else {
                let key = match code {
                    KEY_SPACE => Key::Space,
                    KEY_ESCAPE => Key::Escape,
                    code if code == i64::from(KEY_V.load(Ordering::Relaxed)) && flags & (FLAG_COMMAND | FLAG_CONTROL | FLAG_OPTION) == FLAG_COMMAND | FLAG_CONTROL => Key::PasteLast,
                    _ => Key::Other,
                };
                Some((InputEvent::Key(key), true))
            }
        }
        _ => None,
    }
}

/// The keys that type "v" and "c": they move with the layout of the keyboard (Dvorak, Bépo).
pub static KEY_V: AtomicU16 = AtomicU16::new(9);
pub static KEY_C: AtomicU16 = AtomicU16::new(8);

#[link(name = "Carbon", kind = "framework")]
extern "C" {
    static kTISPropertyUnicodeKeyLayoutData: CFStringRef;
    fn TISCopyCurrentKeyboardLayoutInputSource() -> CFTypeRef;
    fn TISGetInputSourceProperty(source: CFTypeRef, key: CFStringRef) -> CFTypeRef;
    fn LMGetKbdType() -> u8;
    fn UCKeyTranslate(layout: *const u8, code: u16, action: u16, modifiers: u32, keyboard: u32, options: u32, dead: *mut u32, max: usize, length: *mut usize, text: *mut u16) -> i32;
}

/// Only on the main thread, says macOS.
pub fn read_keyboard_layout() {
    unsafe {
        let source = TISCopyCurrentKeyboardLayoutInputSource();
        if source.is_null() {
            return;
        }
        let data = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
        if !data.is_null() {
            let layout = CFData::wrap_under_get_rule(data as _);
            // What a key types with Command held, dead keys left out.
            let typed = |code: u16| {
                let (mut dead, mut length, mut text) = (0u32, 0usize, [0u16; 4]);
                let status = UCKeyTranslate(layout.bytes().as_ptr(), code, 0, 1, LMGetKbdType().into(), 1, &mut dead, text.len(), &mut length, text.as_mut_ptr());
                (status == 0 && length == 1).then_some(text[0])
            };
            for (letter, key) in [(b'v', &KEY_V), (b'c', &KEY_C)] {
                if let Some(code) = (0..50).find(|code| typed(*code) == Some(letter.into())) {
                    key.store(code, Ordering::Relaxed);
                }
            }
        }
        CFRelease(source);
    }
}

/// Presses Command and a key, in the name of the person.
pub fn press_with_command(key: &AtomicU16) {
    let Ok(source) = CGEventSource::new(CGEventSourceStateID::HIDSystemState) else { return };
    for down in [true, false] {
        let Ok(event) = CGEvent::new_keyboard_event(source.clone(), key.load(Ordering::Relaxed), down) else { continue };
        event.set_flags(CGEventFlags::CGEventFlagCommand);
        event.set_integer_value_field(EventField::EVENT_SOURCE_USER_DATA, MARKER);
        event.post(CGEventTapLocation::HID);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_events_are_read_from_flags() {
        // Fn: key code 63, flag 0x800000; Control held with it means command mode.
        let (code, mask, command) = spec(Hotkey::Fn);
        assert_eq!((code, mask, command), (63, 0x80_0000, FLAG_CONTROL));
        // Right Control cannot use Control as its command modifier.
        assert_eq!(spec(Hotkey::RightControl).2, FLAG_OPTION);
    }
}
