//! The text of the app in front: read through the accessibility API, written through the clipboard.

use std::ffi::c_void;
use std::sync::mpsc::{self, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::keys::{press_with_command, KEY_C, KEY_V};
use accessibility_sys::{
    kAXErrorSuccess, kAXValueTypeCFRange, AXUIElementCopyAttributeValue, AXUIElementCopyParameterizedAttributeValue,
    AXUIElementCreateApplication, AXUIElementCreateSystemWide, AXUIElementGetTypeID, AXUIElementRef,
    AXUIElementSetAttributeValue, AXUIElementSetMessagingTimeout, AXValueCreate, AXValueGetTypeID, AXValueGetValue,
    AXValueRef,
};
use core_foundation::base::{CFGetTypeID, CFRange, CFRelease, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::string::CFString;
use dispatch2::run_on_main;
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, AnyThread, DefinedClass};
use objc2_app_kit::{NSPasteboard, NSPasteboardItem, NSPasteboardItemDataProvider, NSPasteboardTypeString, NSWorkspace};
use objc2_foundation::{NSArray, NSData, NSString};

/// Reading another app's interface must never block: every call is capped.
const AX_TIMEOUT: f32 = 0.25;

// ---------------------------------------------------------------------------------------------------------------
// The field in front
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

pub fn window_title(pid: i32) -> Option<String> {
    let app = Element::application(pid)?;
    app.element("AXFocusedWindow")?.string("AXTitle")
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
}
