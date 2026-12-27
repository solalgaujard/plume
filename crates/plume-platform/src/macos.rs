//! macOS adapter: event tap for the dictation key and the mouse, pasteboard and Cmd+V for insertion,
//! the accessibility API to read the field in front.

use std::cell::RefCell;
use std::ffi::c_void;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicPtr, AtomicU16, AtomicU8, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use accessibility_sys::{
    kAXErrorSuccess, kAXTrustedCheckOptionPrompt, kAXValueTypeCFRange, AXIsProcessTrusted, AXIsProcessTrustedWithOptions,
    AXUIElementCopyAttributeValue, AXUIElementCopyParameterizedAttributeValue, AXUIElementCreateApplication,
    AXUIElementCreateSystemWide, AXUIElementGetTypeID, AXUIElementRef, AXUIElementSetAttributeValue,
    AXUIElementSetMessagingTimeout, AXValueCreate, AXValueGetTypeID, AXValueGetValue, AXValueRef,
};
use core_foundation::base::{CFGetTypeID, CFRange, CFRelease, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::CFDictionary;
use core_foundation::runloop::{kCFRunLoopCommonModes, CFRunLoop};
use core_foundation::data::CFData;
use core_foundation::string::{CFString, CFStringRef};
use core_graphics::event::{
    CGEvent, CGEventFlags, CGEventTap, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventType,
    CallbackResult, EventField,
};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use dispatch2::run_on_main;
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{class, define_class, msg_send, AnyThread, DefinedClass};
use objc2_app_kit::{NSPasteboard, NSPasteboardItem, NSPasteboardItemDataProvider, NSPasteboardTypeString, NSWorkspace};
use objc2_foundation::{NSArray, NSData, NSString};

use crate::{AppInfo, FrontApp, Hotkey, InputEvent, InputHandler, Key, Permission, PermissionKind, PlatformError};

/// Marks the key presses Plume sends itself, so that the listener ignores them ("DICT").
const MARKER: i64 = 0x4449_4354;
/// Reading another app's interface must never block: every call is capped.
const AX_TIMEOUT: f32 = 0.25;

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

fn encode(hotkey: Hotkey) -> u8 {
    match hotkey {
        Hotkey::Fn | Hotkey::CtrlWin => 0,
        Hotkey::RightOption => 1,
        Hotkey::RightCommand => 2,
        Hotkey::RightControl => 3,
    }
}

fn decode(value: u8) -> Hotkey {
    match value {
        1 => Hotkey::RightOption,
        2 => Hotkey::RightCommand,
        3 => Hotkey::RightControl,
        _ => Hotkey::Fn,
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
    hotkey: Arc<AtomicU8>,
    run_loop: Option<LoopHandle>,
    thread: Option<JoinHandle<()>>,
}

impl InputListener {
    pub fn start(hotkey: Hotkey, handler: InputHandler) -> Result<InputListener, PlatformError> {
        if !unsafe { AXIsProcessTrusted() } {
            return Err(PlatformError::NotPermitted);
        }
        let current = Arc::new(AtomicU8::new(encode(hotkey)));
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
                            if !is_held(decode(shared.load(Ordering::Relaxed))) {
                                (handler.borrow_mut())(InputEvent::Hotkey { down: false, command: false });
                            }
                            return CallbackResult::Keep;
                        }
                        let Some((input, may_swallow)) = translate(kind, event, decode(shared.load(Ordering::Relaxed))) else {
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
        self.hotkey.store(encode(hotkey), Ordering::Relaxed);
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

// ---------------------------------------------------------------------------------------------------------------
// Front app
// ---------------------------------------------------------------------------------------------------------------

pub fn front_app() -> FrontApp {
    autoreleasepool(|_| {
        let Some(app) = NSWorkspace::sharedWorkspace().frontmostApplication() else {
            return FrontApp::default();
        };
        let pid = app.processIdentifier();
        FrontApp {
            id: app.bundleIdentifier().map(|s| s.to_string()).unwrap_or_default(),
            name: app.localizedName().map(|s| s.to_string()).unwrap_or_default(),
            window_title: window_title(pid).unwrap_or_default(),
            pid: pid.max(0) as u32,
        }
    })
}

fn window_title(pid: i32) -> Option<String> {
    let app = Element::application(pid)?;
    app.element("AXFocusedWindow")?.string("AXTitle")
}

// ---------------------------------------------------------------------------------------------------------------
// Accessibility: the field in front
// ---------------------------------------------------------------------------------------------------------------

/// An owned accessibility element.
struct Element(AXUIElementRef);

impl Drop for Element {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0 as CFTypeRef) };
    }
}

impl Element {
    fn wrap(raw: AXUIElementRef) -> Option<Element> {
        if raw.is_null() {
            return None;
        }
        unsafe { AXUIElementSetMessagingTimeout(raw, AX_TIMEOUT) };
        Some(Element(raw))
    }

    fn system() -> Option<Element> {
        Element::wrap(unsafe { AXUIElementCreateSystemWide() })
    }

    fn application(pid: i32) -> Option<Element> {
        Element::wrap(unsafe { AXUIElementCreateApplication(pid) })
    }

    /// The element that has the keyboard focus. Some apps (Electron) do not answer the question asked to the
    /// system, but answer when asked directly.
    fn focused() -> Option<Element> {
        if let Some(found) = Element::system().and_then(|s| s.element("AXFocusedUIElement")) {
            return Some(found);
        }
        let pid = autoreleasepool(|_| NSWorkspace::sharedWorkspace().frontmostApplication().map(|a| a.processIdentifier()))?;
        Element::application(pid)?.element("AXFocusedUIElement")
    }

    /// Raw attribute value, owned by the caller (to release).
    fn copy(&self, attribute: &str) -> Option<CFTypeRef> {
        let name = CFString::new(attribute);
        let mut value: CFTypeRef = std::ptr::null();
        let status = unsafe { AXUIElementCopyAttributeValue(self.0, name.as_concrete_TypeRef(), &mut value) };
        (status == kAXErrorSuccess && !value.is_null()).then_some(value)
    }

    fn element(&self, attribute: &str) -> Option<Element> {
        let value = self.copy(attribute)?;
        if unsafe { CFGetTypeID(value) } != unsafe { AXUIElementGetTypeID() } {
            unsafe { CFRelease(value) };
            return None;
        }
        Element::wrap(value as AXUIElementRef)
    }

    fn string(&self, attribute: &str) -> Option<String> {
        cf_string(self.copy(attribute)?)
    }

    /// The selected range (location, length), in UTF-16 units.
    fn selected_range(&self) -> Option<CFRange> {
        let value = self.copy("AXSelectedTextRange")?;
        let mut range = CFRange { location: 0, length: 0 };
        let ok = unsafe { CFGetTypeID(value) } == unsafe { AXValueGetTypeID() }
            && unsafe { AXValueGetValue(value as AXValueRef, kAXValueTypeCFRange, &mut range as *mut _ as *mut c_void) };
        unsafe { CFRelease(value) };
        ok.then_some(range)
    }

    fn string_for_range(&self, range: CFRange) -> Option<String> {
        let parameter = unsafe { AXValueCreate(kAXValueTypeCFRange, &range as *const _ as *const c_void) };
        if parameter.is_null() {
            return None;
        }
        let name = CFString::new("AXStringForRange");
        let mut value: CFTypeRef = std::ptr::null();
        let status = unsafe {
            AXUIElementCopyParameterizedAttributeValue(self.0, name.as_concrete_TypeRef(), parameter as CFTypeRef, &mut value)
        };
        unsafe { CFRelease(parameter as CFTypeRef) };
        if status != kAXErrorSuccess || value.is_null() {
            return None;
        }
        cf_string(value)
    }
}

/// Takes ownership of `value`; `None` when it is not a string.
fn cf_string(value: CFTypeRef) -> Option<String> {
    if unsafe { CFGetTypeID(value) } != CFString::type_id() {
        unsafe { CFRelease(value) };
        return None;
    }
    Some(unsafe { CFString::wrap_under_create_rule(value as _) }.to_string())
}

pub fn focused_text() -> Option<String> {
    Element::focused()?.string("AXValue")
}

pub fn char_before_cursor() -> Option<char> {
    let field = Element::focused()?;
    let range = field.selected_range()?;
    if range.location <= 0 {
        return None;
    }
    field.string_for_range(CFRange { location: range.location - 1, length: 1 })?.chars().last()
}

pub fn selected_text() -> Option<String> {
    let field = Element::focused()?;
    // An app that answers but has no such attribute is "does not answer": the caller falls back to copying.
    field.string("AXSelectedText")
}

pub fn describe_focus() -> String {
    match Element::focused() {
        None => "no focused element".into(),
        Some(field) => format!(
            "role={} value={:?} selection={:?}",
            field.string("AXRole").unwrap_or_default(),
            field.string("AXValue").map(|v| v.chars().count()),
            field.selected_range().map(|r| (r.location, r.length))
        ),
    }
}

pub fn set_accessibility_tree(pid: u32, on: bool) {
    let Some(app) = Element::application(pid as i32) else { return };
    let name = CFString::new("AXManualAccessibility");
    let value = if on { CFBoolean::true_value() } else { CFBoolean::false_value() };
    unsafe { AXUIElementSetAttributeValue(app.0, name.as_concrete_TypeRef(), value.as_CFTypeRef()) };
}

// ---------------------------------------------------------------------------------------------------------------
// Clipboard and paste
// ---------------------------------------------------------------------------------------------------------------

/// Every item of the pasteboard with every representation, as plain data (so it can cross threads).
type Snapshot = Vec<Vec<(String, Vec<u8>)>>;

fn snapshot(pasteboard: &NSPasteboard) -> Snapshot {
    let Some(items) = pasteboard.pasteboardItems() else { return Vec::new() };
    items
        .iter()
        .map(|item| {
            item.types()
                .iter()
                .filter_map(|kind| item.dataForType(&kind).map(|data| (kind.to_string(), data.to_vec())))
                .collect()
        })
        .collect()
}

fn restore(snapshot: &Snapshot, pasteboard: &NSPasteboard) {
    pasteboard.clearContents();
    if snapshot.is_empty() {
        return;
    }
    let items: Vec<_> = snapshot
        .iter()
        .map(|representations| {
            let item = NSPasteboardItem::new();
            for (kind, bytes) in representations {
                item.setData_forType(&NSData::with_bytes(bytes), &NSString::from_str(kind));
            }
            item
        })
        .collect();
    write_items(pasteboard, &items);
}

fn write_items(pasteboard: &NSPasteboard, items: &[Retained<NSPasteboardItem>]) {
    let items = NSArray::from_retained_slice(items);
    // The binding wants an array of NSPasteboardWriting, which NSPasteboardItem is.
    let _: bool = unsafe { msg_send![pasteboard, writeObjects: &*items] };
}

/// Says that this content passes through: clipboard managers skip it (nspasteboard.org).
const PASSING: [&str; 2] = ["org.nspasteboard.TransientType", "org.nspasteboard.AutoGeneratedType"];

fn write_text(pasteboard: &NSPasteboard, text: &str, passing: bool) {
    pasteboard.clearContents();
    pasteboard.setString_forType(&NSString::from_str(text), unsafe { NSPasteboardTypeString });
    for kind in PASSING.into_iter().filter(|_| passing) {
        pasteboard.setString_forType(&NSString::from_str(""), &NSString::from_str(kind));
    }
}

define_class!(
    /// A dictation left on the clipboard, given to the app that asks for it. It then says it was taken.
    #[unsafe(super(NSObject))]
    #[ivars = (String, Sender<()>)]
    struct Offer;

    unsafe impl NSObjectProtocol for Offer {}

    unsafe impl NSPasteboardItemDataProvider for Offer {
        #[unsafe(method(pasteboard:item:provideDataForType:))]
        fn provide(&self, _: Option<&NSPasteboard>, item: &NSPasteboardItem, kind: &NSString) {
            let (text, taken) = self.ivars();
            item.setString_forType(&NSString::from_str(text), kind);
            let _ = taken.send(());
        }
    }
);

// Its fields can be, and nothing else of it is used.
unsafe impl Send for Offer {}
unsafe impl Sync for Offer {}

impl Offer {
    fn on(pasteboard: &NSPasteboard, text: &str, taken: Sender<()>) -> Retained<Offer> {
        let offer = Offer::alloc().set_ivars((text.into(), taken));
        let offer: Retained<Offer> = unsafe { msg_send![super(offer), init] };
        let item = NSPasteboardItem::new();
        item.setDataProvider_forTypes(ProtocolObject::from_ref(&*offer), &NSArray::from_slice(&[unsafe { NSPasteboardTypeString }]));
        for kind in PASSING {
            item.setString_forType(&NSString::from_str(""), &NSString::from_str(kind));
        }
        pasteboard.clearContents();
        write_items(pasteboard, &[item]);
        offer
    }
}

/// The keys that type "v" and "c": they move with the layout of the keyboard (Dvorak, Bépo).
static KEY_V: AtomicU16 = AtomicU16::new(9);
static KEY_C: AtomicU16 = AtomicU16::new(8);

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
fn press_with_command(key: &AtomicU16) {
    let Ok(source) = CGEventSource::new(CGEventSourceStateID::HIDSystemState) else { return };
    for down in [true, false] {
        let Ok(event) = CGEvent::new_keyboard_event(source.clone(), key.load(Ordering::Relaxed), down) else { continue };
        event.set_flags(CGEventFlags::CGEventFlagCommand);
        event.set_integer_value_field(EventField::EVENT_SOURCE_USER_DATA, MARKER);
        event.post(CGEventTapLocation::HID);
    }
}

pub fn insert_text(text: &str, keep_clipboard: bool, not_taken: Box<dyn FnOnce(bool) + Send>) {
    const TAKEN_WITHIN: Duration = Duration::from_millis(2500);
    // Some apps read the clipboard twice.
    const GIVEN_BACK_AFTER: Duration = Duration::from_millis(900);
    // A second text waits until the clipboard is back from the first.
    static INSERTING: Mutex<()> = Mutex::new(());
    let text = text.to_string();
    let (pressed, when_pressed) = mpsc::channel();
    std::thread::spawn(move || {
        let _alone = INSERTING.lock();
        let (taken_tx, taken) = mpsc::channel();
        let (before, offer, count) = clipboard(|pasteboard| {
            let before = snapshot(pasteboard);
            let offer = Offer::on(pasteboard, &text, taken_tx);
            (before, offer, pasteboard.changeCount())
        });
        press_with_command(&KEY_V);
        let _ = pressed.send(());
        let started = Instant::now();
        let was_taken = taken.recv_timeout(TAKEN_WITHIN).is_ok();
        std::thread::sleep(GIVEN_BACK_AFTER.saturating_sub(started.elapsed()));
        let untouched = clipboard(|pasteboard| {
            let untouched = pasteboard.changeCount() == count;
            if untouched && was_taken && keep_clipboard {
                restore(&before, pasteboard);
            } else if untouched {
                write_text(pasteboard, &text, true);
            }
            untouched
        });
        drop(offer);
        if untouched && !was_taken {
            not_taken(true);
        }
    });
    let _ = when_pressed.recv();
}

/// The clipboard belongs to the main thread, which also answers the apps that take an `Offer`.
fn clipboard<R: Send>(work: impl FnOnce(&NSPasteboard) -> R + Send) -> R {
    run_on_main(|_| autoreleasepool(|_| work(&NSPasteboard::generalPasteboard())))
}

pub fn copy_to_clipboard(text: &str) {
    clipboard(|pasteboard| write_text(pasteboard, text, false));
}

pub fn selected_text_by_copy() -> Option<String> {
    let (before, count) = clipboard(|pasteboard| (snapshot(pasteboard), pasteboard.changeCount()));
    press_with_command(&KEY_C);
    let asked = Instant::now();
    while clipboard(|pasteboard| pasteboard.changeCount()) == count && asked.elapsed() < Duration::from_secs(1) {
        std::thread::sleep(Duration::from_millis(20));
    }
    clipboard(|pasteboard| {
        if pasteboard.changeCount() == count {
            return None;
        }
        let text = pasteboard.stringForType(unsafe { NSPasteboardTypeString }).map(|text| text.to_string());
        restore(&before, pasteboard);
        text.filter(|text| !text.is_empty())
    })
}

pub fn convert_to_wav(from: &Path, to: &Path) -> bool {
    let mut convert = Command::new("/usr/bin/afconvert");
    convert.args(["-f", "WAVE", "-d", "LEI16@16000", "-c", "1"]).args([from, to]);
    convert.output().is_ok_and(|output| output.status.success())
}

pub fn cursor_position() -> (f64, f64) {
    CGEventSource::new(CGEventSourceStateID::HIDSystemState)
        .and_then(CGEvent::new)
        .map(|event| {
            let at = event.location();
            (at.x, at.y)
        })
        .unwrap_or((0.0, 0.0))
}

// ---------------------------------------------------------------------------------------------------------------
// Permissions
// ---------------------------------------------------------------------------------------------------------------

#[link(name = "AVFoundation", kind = "framework")]
extern "C" {}

/// AVMediaTypeAudio.
const MEDIA_AUDIO: &str = "soun";

pub fn permission(kind: PermissionKind) -> Permission {
    match kind {
        PermissionKind::Accessibility => {
            if unsafe { AXIsProcessTrusted() } {
                Permission::Granted
            } else {
                Permission::Denied
            }
        }
        PermissionKind::Microphone => autoreleasepool(|_| {
            let media = NSString::from_str(MEDIA_AUDIO);
            let status: isize = unsafe { msg_send![class!(AVCaptureDevice), authorizationStatusForMediaType: &*media] };
            match status {
                3 => Permission::Granted,
                0 => Permission::Undetermined,
                _ => Permission::Denied,
            }
        }),
    }
}

pub fn request_permission(kind: PermissionKind) {
    match kind {
        PermissionKind::Accessibility => {
            let key = unsafe { CFString::wrap_under_get_rule(kAXTrustedCheckOptionPrompt) };
            let options = CFDictionary::from_CFType_pairs(&[(key.as_CFType(), CFBoolean::true_value().as_CFType())]);
            unsafe { AXIsProcessTrustedWithOptions(options.as_concrete_TypeRef()) };
        }
        PermissionKind::Microphone => {
            if permission(kind) == Permission::Denied {
                // macOS only asks once: after a refusal, the switch is in System Settings.
                open_permission_settings(kind);
                return;
            }
            autoreleasepool(|_| {
                let media = NSString::from_str(MEDIA_AUDIO);
                let done = block2::RcBlock::new(|_granted: objc2::runtime::Bool| {});
                let _: () = unsafe {
                    msg_send![class!(AVCaptureDevice), requestAccessForMediaType: &*media, completionHandler: &*done]
                };
            });
        }
    }
}

pub fn open_permission_settings(kind: PermissionKind) {
    let url = match kind {
        PermissionKind::Accessibility => "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
        PermissionKind::Microphone => "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone",
    };
    let _ = Command::new("/usr/bin/open").arg(url).spawn();
}

pub fn fn_key_does_nothing() -> Option<bool> {
    let output = Command::new("/usr/bin/defaults")
        .args(["read", "com.apple.HIToolbox", "AppleFnUsageType"])
        .output()
        .ok()?;
    Some(String::from_utf8_lossy(&output.stdout).trim() == "0")
}

// ---------------------------------------------------------------------------------------------------------------
// System volume
// ---------------------------------------------------------------------------------------------------------------

#[repr(C)]
struct PropertyAddress {
    selector: u32,
    scope: u32,
    element: u32,
}

#[link(name = "CoreAudio", kind = "framework")]
extern "C" {
    fn AudioObjectHasProperty(object: u32, address: *const PropertyAddress) -> u8;
    fn AudioObjectGetPropertyData(
        object: u32,
        address: *const PropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
        data: *mut c_void,
    ) -> i32;
    fn AudioObjectSetPropertyData(
        object: u32,
        address: *const PropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: u32,
        data: *const c_void,
    ) -> i32;
}

const fn four_cc(code: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*code)
}

const SYSTEM_OBJECT: u32 = 1;
const DEFAULT_OUTPUT: PropertyAddress =
    PropertyAddress { selector: four_cc(b"dOut"), scope: four_cc(b"glob"), element: 0 };
const MAIN_VOLUME: PropertyAddress = PropertyAddress { selector: four_cc(b"vmvc"), scope: four_cc(b"outp"), element: 0 };

/// The output device and the volume it had before ducking.
static DUCKED: Mutex<Option<(u32, f32)>> = Mutex::new(None);

fn default_output() -> Option<u32> {
    let mut device: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        AudioObjectGetPropertyData(SYSTEM_OBJECT, &DEFAULT_OUTPUT, 0, std::ptr::null(), &mut size, &mut device as *mut _ as *mut c_void)
    };
    (status == 0 && device != 0).then_some(device)
}

pub fn duck_volume() {
    let mut ducked = DUCKED.lock().unwrap_or_else(|p| p.into_inner());
    if ducked.is_some() {
        return;
    }
    let Some(device) = default_output() else { return };
    if unsafe { AudioObjectHasProperty(device, &MAIN_VOLUME) } == 0 {
        return;
    }
    let mut volume: f32 = 0.0;
    let mut size = std::mem::size_of::<f32>() as u32;
    let status = unsafe {
        AudioObjectGetPropertyData(device, &MAIN_VOLUME, 0, std::ptr::null(), &mut size, &mut volume as *mut _ as *mut c_void)
    };
    if status != 0 || volume <= 0.02 {
        return;
    }
    *ducked = Some((device, volume));
    let low = volume * 0.25;
    unsafe { AudioObjectSetPropertyData(device, &MAIN_VOLUME, 0, std::ptr::null(), size, &low as *const _ as *const c_void) };
}

pub fn restore_volume() {
    let Some((device, volume)) = DUCKED.lock().unwrap_or_else(|p| p.into_inner()).take() else { return };
    unsafe {
        AudioObjectSetPropertyData(
            device,
            &MAIN_VOLUME,
            0,
            std::ptr::null(),
            std::mem::size_of::<f32>() as u32,
            &volume as *const _ as *const c_void,
        )
    };
}

// ---------------------------------------------------------------------------------------------------------------
// System facts
// ---------------------------------------------------------------------------------------------------------------

fn command_output(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

pub fn system_locale() -> String {
    // "fr_FR", sometimes with a suffix ("fr_FR@rg=eezzzz").
    command_output("/usr/bin/defaults", &["read", "-g", "AppleLocale"])
        .map(|l| l.split('@').next().unwrap_or("en-US").replace('_', "-"))
        .unwrap_or_else(|| "en-US".into())
}

pub fn os_version() -> String {
    format!("macOS {}", command_output("/usr/bin/sw_vers", &["-productVersion"]).unwrap_or_default())
}

pub fn spelling_known(word: &str, languages: &[&str]) -> Option<bool> {
    autoreleasepool(|_| {
        let checker: *mut objc2::runtime::AnyObject = unsafe { msg_send![class!(NSSpellChecker), sharedSpellChecker] };
        if checker.is_null() {
            return None;
        }
        let text = NSString::from_str(word);
        for language in languages {
            let language = NSString::from_str(language);
            let null: *mut isize = std::ptr::null_mut();
            let range: objc2_foundation::NSRange = unsafe {
                msg_send![
                    checker,
                    checkSpellingOfString: &*text,
                    startingAt: 0isize,
                    language: &*language,
                    wrap: false,
                    inSpellDocumentWithTag: 0isize,
                    wordCount: null
                ]
            };
            // NSNotFound: no misspelling in the string.
            if range.location == isize::MAX as usize {
                return Some(true);
            }
        }
        Some(false)
    })
}

// ---------------------------------------------------------------------------------------------------------------
// Apps of this machine
// ---------------------------------------------------------------------------------------------------------------

/// An NSImage as a PNG data URL of 32 points (64 pixels).
unsafe fn icon_data_url(image: *mut objc2::runtime::AnyObject) -> Option<String> {
    use objc2_foundation::{NSPoint, NSRect, NSSize};
    if image.is_null() {
        return None;
    }
    let side = 32.0;
    let null_planes: *mut *mut u8 = std::ptr::null_mut();
    let rep: *mut objc2::runtime::AnyObject = msg_send![class!(NSBitmapImageRep), alloc];
    let rep: *mut objc2::runtime::AnyObject = msg_send![
        rep,
        initWithBitmapDataPlanes: null_planes,
        pixelsWide: 64isize,
        pixelsHigh: 64isize,
        bitsPerSample: 8isize,
        samplesPerPixel: 4isize,
        hasAlpha: true,
        isPlanar: false,
        colorSpaceName: &*NSString::from_str("NSCalibratedRGBColorSpace"),
        bytesPerRow: 0isize,
        bitsPerPixel: 0isize
    ];
    if rep.is_null() {
        return None;
    }
    let _: () = msg_send![rep, setSize: NSSize::new(side, side)];
    let context: *mut objc2::runtime::AnyObject = msg_send![class!(NSGraphicsContext), graphicsContextWithBitmapImageRep: rep];
    let _: () = msg_send![class!(NSGraphicsContext), saveGraphicsState];
    let _: () = msg_send![class!(NSGraphicsContext), setCurrentContext: context];
    let target = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(side, side));
    let whole = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0));
    // NSCompositingOperationSourceOver = 2.
    let _: () = msg_send![image, drawInRect: target, fromRect: whole, operation: 2usize, fraction: 1.0f64];
    let _: () = msg_send![class!(NSGraphicsContext), restoreGraphicsState];
    let properties: *mut objc2::runtime::AnyObject = msg_send![class!(NSDictionary), dictionary];
    // NSBitmapImageFileTypePNG = 4.
    let png: *mut NSData = msg_send![rep, representationUsingType: 4usize, properties: properties];
    let _: () = msg_send![rep, release];
    if png.is_null() {
        return None;
    }
    Some(format!("data:image/png;base64,{}", crate::base64(&(*png).to_vec())))
}

pub fn app_info(id: &str) -> Option<AppInfo> {
    autoreleasepool(|_| unsafe {
        let workspace = NSWorkspace::sharedWorkspace();
        let url: *mut objc2::runtime::AnyObject =
            msg_send![&*workspace, URLForApplicationWithBundleIdentifier: &*NSString::from_str(id)];
        if url.is_null() {
            return None;
        }
        let path: *mut NSString = msg_send![url, path];
        if path.is_null() {
            return None;
        }
        let image: *mut objc2::runtime::AnyObject = msg_send![&*workspace, iconForFile: path];
        let path = (*path).to_string();
        let name = std::path::Path::new(&path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        Some(AppInfo { id: id.to_string(), name, icon: icon_data_url(image) })
    })
}

pub fn running_apps() -> Vec<AppInfo> {
    autoreleasepool(|_| unsafe {
        let workspace = NSWorkspace::sharedWorkspace();
        let mut apps = Vec::new();
        for app in workspace.runningApplications().iter() {
            // NSApplicationActivationPolicyRegular = 0: apps with a Dock icon.
            let policy: isize = msg_send![&*app, activationPolicy];
            let (Some(id), 0) = (app.bundleIdentifier(), policy) else { continue };
            let image: *mut objc2::runtime::AnyObject = msg_send![&*app, icon];
            apps.push(AppInfo {
                id: id.to_string(),
                name: app.localizedName().map(|n| n.to_string()).unwrap_or_default(),
                icon: icon_data_url(image),
            });
        }
        apps
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs a test on a clipboard of its own, never the person's. One at a time: AppKit is not made for several threads.
    fn on_scratch(test: impl FnOnce(&NSPasteboard)) {
        static ALONE: Mutex<()> = Mutex::new(());
        let _alone = ALONE.lock();
        autoreleasepool(|_| {
            let pasteboard = NSPasteboard::pasteboardWithUniqueName();
            test(&pasteboard);
            let _: () = unsafe { msg_send![&*pasteboard, releaseGlobally] };
        });
    }

    fn text_of(pasteboard: &NSPasteboard) -> Option<String> {
        pasteboard.stringForType(unsafe { NSPasteboardTypeString }).map(|text| text.to_string())
    }

    #[test]
    fn a_dictation_is_offered_as_passing_and_says_when_it_is_taken() {
        on_scratch(|pasteboard| {
            let (taken_tx, taken) = mpsc::channel();
            let _offer = Offer::on(pasteboard, "Bonjour Camille,\nà demain.", taken_tx);
            let kinds: Vec<String> = pasteboard.types().unwrap().iter().map(|kind| kind.to_string()).collect();
            assert!(PASSING.iter().all(|kind| kinds.iter().any(|k| k == kind)), "{kinds:?}");
            assert!(taken.try_recv().is_err(), "looking at the kinds of content takes nothing");
            assert_eq!(text_of(pasteboard).as_deref(), Some("Bonjour Camille,\nà demain."));
            assert!(taken.try_recv().is_ok());
        });
    }

    #[test]
    fn the_previous_clipboard_comes_back_with_every_representation() {
        on_scratch(|pasteboard| {
            let private = NSString::from_str("com.example.private");
            pasteboard.clearContents();
            pasteboard.setString_forType(&NSString::from_str("ce que j'avais copié"), unsafe { NSPasteboardTypeString });
            pasteboard.setData_forType(Some(&NSData::with_bytes(&[1, 2, 3, 4])), &private);
            let before = snapshot(pasteboard);
            write_text(pasteboard, "dictée", true);
            restore(&before, pasteboard);
            assert_eq!(text_of(pasteboard).as_deref(), Some("ce que j'avais copié"));
            assert_eq!(pasteboard.dataForType(&private).map(|data| data.to_vec()), Some(vec![1, 2, 3, 4]));
            assert_eq!(snapshot(pasteboard), before);
        });
    }

    #[test]
    fn an_empty_clipboard_stays_empty() {
        on_scratch(|pasteboard| {
            pasteboard.clearContents();
            let before = snapshot(pasteboard);
            write_text(pasteboard, "dictée", true);
            restore(&before, pasteboard);
            assert_eq!(text_of(pasteboard), None);
        });
    }

    #[test]
    fn hotkey_events_are_read_from_flags() {
        // Fn: key code 63, flag 0x800000; Control held with it means command mode.
        let (code, mask, command) = spec(Hotkey::Fn);
        assert_eq!((code, mask, command), (63, 0x80_0000, FLAG_CONTROL));
        // Right Control cannot use Control as its command modifier.
        assert_eq!(spec(Hotkey::RightControl).2, FLAG_OPTION);
        for hotkey in [Hotkey::Fn, Hotkey::RightOption, Hotkey::RightCommand, Hotkey::RightControl] {
            assert_eq!(decode(encode(hotkey)), hotkey);
        }
    }
}
