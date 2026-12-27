//! The glass of the system behind the interface, on a Mac: a panel behind the sidebar, a capsule that follows the pill.
//! The pages leave these areas transparent. Liquid Glass from macOS 26, the classic vibrancy before.

use plume_core::settings::Appearance;
use serde::Deserialize;
use tauri::{Theme, WebviewWindow};

/// The capsule of the pill, in CSS pixels from the top-left corner of its window.
#[derive(Clone, Copy, Debug, Deserialize)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub struct PillShape {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    radius: f64,
    /// 0 when hidden, 1 when shown.
    opacity: f64,
}

/// Applies the chosen theme to the window, its glass and the menus.
pub fn apply_theme(window: &WebviewWindow, appearance: Appearance) {
    let theme = match appearance {
        Appearance::System => None,
        Appearance::Light => Some(Theme::Light),
        Appearance::Dark => Some(Theme::Dark),
    };
    let _ = window.set_theme(theme);
    set_backdrop(window, theme.or(window.theme().ok()) == Some(Theme::Dark));
}

#[cfg(not(target_os = "macos"))]
pub fn set_backdrop(_window: &WebviewWindow, _dark: bool) {}
#[cfg(target_os = "macos")]
pub use mac::set_backdrop;

#[cfg(not(target_os = "macos"))]
pub fn prepare_main(_window: &WebviewWindow) {}
#[cfg(not(target_os = "macos"))]
pub fn prepare_pill(_window: &WebviewWindow) {}
#[cfg(not(target_os = "macos"))]
pub fn set_pill_shape(_app: &tauri::AppHandle, _shape: PillShape) {}

#[cfg(target_os = "macos")]
pub use mac::{prepare_main, prepare_pill, set_pill_shape};

#[cfg(target_os = "macos")]
mod mac {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use objc2::runtime::{AnyClass, AnyObject};
    use objc2::{class, msg_send};
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
    use tauri::{AppHandle, Manager, WebviewWindow};

    use super::PillShape;

    /// Sidebar panel of the main window, as the page draws it (see the contract): 8 pt from the left, 32 pt
    /// from the top, 208 pt wide, 8 pt from the bottom, corners of 12 pt.
    const SIDEBAR: (f64, f64, f64, f64, f64) = (8.0, 32.0, 208.0, 8.0, 12.0);
    /// NSWindowBelow.
    const BELOW: isize = -1;
    /// NSViewHeightSizable.
    const HEIGHT_SIZABLE: usize = 16;
    /// NSStatusWindowLevel.
    const STATUS_LEVEL: isize = 25;
    /// canJoinAllSpaces | stationary | ignoresCycle | fullScreenAuxiliary.
    const PILL_BEHAVIOR: usize = (1 << 0) | (1 << 4) | (1 << 6) | (1 << 8);

    /// The paper behind the glass of the main window.
    static BACKDROP: AtomicUsize = AtomicUsize::new(0);
    /// NSViewWidthSizable | NSViewHeightSizable.
    const FILL: usize = 2 | 16;
    /// The page colours of the interface (`--background` in `ui/src/styles/tokens.css`), light and dark.
    const PAPER: [(f64, f64, f64); 2] = [(254.0, 253.0, 251.0), (28.0, 27.0, 29.0)];

    /// Paints the paper of the window behind its glass. Glass takes its look from what is behind it: through a
    /// transparent window it would show the desktop and turn grey; on the paper of the window it reads as the
    /// light floating panel of a system sidebar.
    pub fn set_backdrop(window: &WebviewWindow, dark: bool) {
        let handle = window.clone();
        let _ = window.run_on_main_thread(move || unsafe {
            let view = BACKDROP.load(Ordering::Relaxed) as *mut AnyObject;
            if view.is_null() || handle.label() != "main" {
                return;
            }
            let (r, g, b) = PAPER[dark as usize];
            let color: *mut AnyObject = msg_send![class!(NSColor), colorWithSRGBRed: r / 255.0, green: g / 255.0, blue: b / 255.0, alpha: 1.0f64];
            let cg: *mut std::ffi::c_void = msg_send![color, CGColor];
            let layer: *mut AnyObject = msg_send![view, layer];
            let _: () = msg_send![layer, setBackgroundColor: cg];
        });
    }

    /// The glass view of the pill and the ink layer under it (only touched on the main thread; kept as
    /// addresses between calls).
    static PILL_GLASS: AtomicUsize = AtomicUsize::new(0);
    static PILL_INK: AtomicUsize = AtomicUsize::new(0);
    /// The system glass takes the look of what is behind it: alone, it turns light on a white page and the
    /// light writing of the pill disappears. A light layer of ink under it keeps it dark everywhere while
    /// still letting the background show: enough to read the words on a white page.
    const INK_OPACITY: f64 = 0.68;

    /// A plain view filled with the ink of the brand (#161517).
    unsafe fn make_ink() -> *mut AnyObject {
        let view: *mut AnyObject = msg_send![class!(NSView), alloc];
        let view: *mut AnyObject = msg_send![view, initWithFrame: NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0))];
        let _: () = msg_send![view, setWantsLayer: true];
        let color: *mut AnyObject =
            msg_send![class!(NSColor), colorWithSRGBRed: 22.0f64 / 255.0, green: 21.0f64 / 255.0, blue: 23.0f64 / 255.0, alpha: INK_OPACITY];
        let cg: *mut std::ffi::c_void = msg_send![color, CGColor];
        let layer: *mut AnyObject = msg_send![view, layer];
        let _: () = msg_send![layer, setBackgroundColor: cg];
        let _: () = msg_send![layer, setMasksToBounds: true];
        view
    }

    /// A glass view: Liquid Glass when the system has it, vibrancy otherwise.
    unsafe fn make_glass(frame: NSRect, radius: f64, dark_hud: bool) -> *mut AnyObject {
        if let Some(glass) = AnyClass::get(c"NSGlassEffectView") {
            let view: *mut AnyObject = msg_send![glass, alloc];
            let view: *mut AnyObject = msg_send![view, initWithFrame: frame];
            let _: () = msg_send![view, setCornerRadius: radius];
            return view;
        }
        let view: *mut AnyObject = msg_send![class!(NSVisualEffectView), alloc];
        let view: *mut AnyObject = msg_send![view, initWithFrame: frame];
        // Materials: sidebar = 7, HUD window = 13. Blending behind the window, always active.
        let material: isize = if dark_hud { 13 } else { 7 };
        let _: () = msg_send![view, setMaterial: material];
        let _: () = msg_send![view, setBlendingMode: 0isize];
        let _: () = msg_send![view, setState: 1isize];
        let _: () = msg_send![view, setWantsLayer: true];
        set_radius(view, radius);
        view
    }

    unsafe fn set_radius(view: *mut AnyObject, radius: f64) {
        let responds: bool = msg_send![view, respondsToSelector: objc2::sel!(setCornerRadius:)];
        if responds {
            let _: () = msg_send![view, setCornerRadius: radius];
            return;
        }
        let layer: *mut AnyObject = msg_send![view, layer];
        if !layer.is_null() {
            let _: () = msg_send![layer, setCornerRadius: radius];
            let _: () = msg_send![layer, setMasksToBounds: true];
        }
    }

    unsafe fn content_size(window: *mut AnyObject) -> (NSSize, *mut AnyObject) {
        let content: *mut AnyObject = msg_send![window, contentView];
        let bounds: NSRect = msg_send![content, bounds];
        (bounds.size, content)
    }

    /// Puts the glass panel behind the sidebar. Its height follows the window.
    pub fn prepare_main(window: &WebviewWindow) {
        let handle = window.clone();
        let _ = window.run_on_main_thread(move || unsafe {
            let Ok(ns_window) = handle.ns_window() else { return };
            let (size, content) = content_size(ns_window as *mut AnyObject);
            let (x, top, width, bottom, radius) = SIDEBAR;
            // AppKit counts from the bottom-left corner.
            let frame = NSRect::new(NSPoint::new(x, bottom), NSSize::new(width, (size.height - top - bottom).max(0.0)));
            let glass = make_glass(frame, radius, false);
            let _: () = msg_send![glass, setAutoresizingMask: HEIGHT_SIZABLE];
            let paper: *mut AnyObject = msg_send![class!(NSView), alloc];
            let paper: *mut AnyObject = msg_send![paper, initWithFrame: NSRect::new(NSPoint::new(0.0, 0.0), size)];
            let _: () = msg_send![paper, setWantsLayer: true];
            let _: () = msg_send![paper, setAutoresizingMask: FILL];
            let nil: *mut AnyObject = std::ptr::null_mut();
            // From back to front: the paper, the glass, then the web view.
            let _: () = msg_send![content, addSubview: glass, positioned: BELOW, relativeTo: nil];
            let _: () = msg_send![content, addSubview: paper, positioned: BELOW, relativeTo: nil];
            BACKDROP.store(paper as usize, Ordering::Relaxed);
        });
    }

    /// Over an app in full screen, macOS only shows the panels of the others, never their windows. A panel adds nothing to
    /// a window in memory: one can become the other.
    unsafe fn make_panel(window: *mut AnyObject) {
        const NONACTIVATING_PANEL: usize = 1 << 7;
        AnyObject::set_class(&*window, class!(NSPanel));
        let mask: usize = msg_send![window, styleMask];
        let _: () = msg_send![window, setStyleMask: mask | NONACTIVATING_PANEL];
        let _: () = msg_send![window, setFloatingPanel: true];
        let _: () = msg_send![window, setHidesOnDeactivate: false];
        // Plume hides to give the keyboard back to an app: the pill stays.
        let _: () = msg_send![window, setCanHide: false];
        let _: () = msg_send![window, setBecomesKeyOnlyIfNeeded: true];
    }

    /// The pill floats above everything, on every space, and is always dark whatever the theme.
    pub fn prepare_pill(window: &WebviewWindow) {
        let handle = window.clone();
        let _ = window.run_on_main_thread(move || unsafe {
            let Ok(ns_window) = handle.ns_window() else { return };
            let ns_window = ns_window as *mut AnyObject;
            make_panel(ns_window);
            let _: () = msg_send![ns_window, setLevel: STATUS_LEVEL];
            let _: () = msg_send![ns_window, setCollectionBehavior: PILL_BEHAVIOR];
            let _: () = msg_send![ns_window, setHasShadow: false];
            let dark: *mut AnyObject = msg_send![class!(NSAppearance), appearanceNamed: &*NSString::from_str("NSAppearanceNameDarkAqua")];
            let _: () = msg_send![ns_window, setAppearance: dark];
            let (_, content) = content_size(ns_window);
            let glass = make_glass(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0)), 0.0, true);
            let _: () = msg_send![glass, setAppearance: dark];
            let _: () = msg_send![glass, setHidden: true];
            let ink = make_ink();
            let _: () = msg_send![ink, setHidden: true];
            let nil: *mut AnyObject = std::ptr::null_mut();
            // From back to front: the ink, the glass, then the web view with the content of the pill.
            let _: () = msg_send![content, addSubview: glass, positioned: BELOW, relativeTo: nil];
            let _: () = msg_send![content, addSubview: ink, positioned: BELOW, relativeTo: nil];
            PILL_GLASS.store(glass as usize, Ordering::Relaxed);
            PILL_INK.store(ink as usize, Ordering::Relaxed);
        });
    }

    /// Moves the glass to the shape the page of the pill reports.
    pub fn set_pill_shape(app: &AppHandle, PillShape { x, y, width, height, radius, opacity }: PillShape) {
        let Some(window) = app.get_webview_window(crate::pill::LABEL) else { return };
        let handle = window.clone();
        let _ = window.run_on_main_thread(move || unsafe {
            let glass = PILL_GLASS.load(Ordering::Relaxed) as *mut AnyObject;
            let ink = PILL_INK.load(Ordering::Relaxed) as *mut AnyObject;
            let Ok(ns_window) = handle.ns_window() else { return };
            if glass.is_null() || ink.is_null() {
                return;
            }
            let (size, _) = content_size(ns_window as *mut AnyObject);
            let hidden = opacity <= 0.01 || width < 1.0 || height < 1.0;
            let frame = NSRect::new(NSPoint::new(x, size.height - y - height), NSSize::new(width, height));
            let radius = radius.min(height / 2.0);
            for view in [ink, glass] {
                let _: () = msg_send![view, setHidden: hidden];
                if !hidden {
                    let _: () = msg_send![view, setFrame: frame];
                    let _: () = msg_send![view, setAlphaValue: opacity.clamp(0.0, 1.0)];
                }
            }
            if !hidden {
                set_radius(glass, radius);
                let layer: *mut AnyObject = msg_send![ink, layer];
                let _: () = msg_send![layer, setCornerRadius: radius];
            }
        });
    }
}
