//! macOS adapter: `keys` hears and presses keys, `text` reads and writes in the app in front, and the rest is here.

mod keys;
mod text;

use std::ffi::c_void;
use std::path::Path;
use std::process::Command;
use std::sync::Mutex;

use accessibility_sys::{kAXTrustedCheckOptionPrompt, AXIsProcessTrusted, AXIsProcessTrustedWithOptions};
use core_foundation::base::TCFType;
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::CFDictionary;
use core_foundation::string::CFString;
use objc2::rc::autoreleasepool;
use objc2::{class, msg_send};
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSData, NSString};

use plume_core::lock;

use crate::{AppInfo, FrontApp, Permission, PermissionKind};

use text::window_title;

pub use keys::{read_keyboard_layout, InputListener};
pub use text::{char_before_cursor, copy_to_clipboard, describe_focus, focused_text, insert_text, selected_text, selected_text_by_copy, set_accessibility_tree};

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
    let mut ducked = lock(&DUCKED);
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
    let Some((device, volume)) = lock(&DUCKED).take() else { return };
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

// ---------------------------------------------------------------------------------------------------------------
// Sound of a file
// ---------------------------------------------------------------------------------------------------------------

pub fn convert_to_wav(from: &Path, to: &Path) -> bool {
    let mut convert = Command::new("/usr/bin/afconvert");
    convert.args(["-f", "WAVE", "-d", "LEI16@16000", "-c", "1"]).args([from, to]);
    convert.output().is_ok_and(|output| output.status.success())
}
