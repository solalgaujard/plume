//! What Plume needs from the operating system, behind one small interface with an adapter per system:
//!
//! - `InputListener`: the dictation key, the few keys that matter during a dictation, and the mouse
//!   (the pill is click-through, so its clicks and hover are read here);
//! - `insert_text`: write text into the app that has the focus (clipboard, paste, clipboard restored);
//! - `front_app`, `focused_text`, `char_before_cursor`, `selected_text`: what the user is typing into;
//! - permissions, system volume.
//!
//! Everything here is specific to a system. What can be decided without the system (what a key press means,
//! whether a space is needed before the text) lives in `plume-core`.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as imp;

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use windows as imp;

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod unsupported;
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use unsupported as imp;

/// The key held to dictate. Which ones exist depends on the system (`Hotkey::available`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hotkey {
    /// Fn / Globe (Mac).
    Fn,
    /// Right Option (Mac).
    RightOption,
    /// Right Command (Mac).
    RightCommand,
    /// Right Control (Mac and Windows).
    RightControl,
    /// Ctrl + Windows held together (Windows).
    CtrlWin,
}

impl Hotkey {
    /// The value stored in the settings.
    pub fn key(self) -> &'static str {
        match self {
            Hotkey::Fn => "fn",
            Hotkey::RightOption => "rightOption",
            Hotkey::RightCommand => "rightCommand",
            Hotkey::RightControl => "rightControl",
            Hotkey::CtrlWin => "ctrlWin",
        }
    }

    pub fn from_key(key: &str) -> Option<Hotkey> {
        [Hotkey::Fn, Hotkey::RightOption, Hotkey::RightCommand, Hotkey::RightControl, Hotkey::CtrlWin]
            .into_iter()
            .find(|h| h.key() == key)
    }

    /// The dictation keys this system offers, the default first.
    pub fn available() -> &'static [Hotkey] {
        if cfg!(target_os = "macos") {
            &[Hotkey::Fn, Hotkey::RightOption, Hotkey::RightCommand, Hotkey::RightControl]
        } else {
            &[Hotkey::CtrlWin, Hotkey::RightControl]
        }
    }

    /// A key from the settings of another system falls back to this system's default.
    pub fn for_this_system(key: &str) -> Hotkey {
        Hotkey::from_key(key).filter(|h| Hotkey::available().contains(h)).unwrap_or(Hotkey::available()[0])
    }
}

/// The keys the dictation logic cares about; everything else is `Other`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Space,
    Escape,
    /// The "paste the last dictation again" shortcut (Ctrl+Cmd+V on Mac, Alt+Shift+V on Windows).
    PasteLast,
    Other,
}

/// What the listener reports. Positions are in screen coordinates from the top-left corner of the main
/// screen, in the unit of `pointer_scale` (points on Mac, physical pixels on Windows).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InputEvent {
    /// The dictation key went down or up. `command`: the command-mode modifier is held.
    Hotkey { down: bool, command: bool },
    /// Another modifier changed.
    Modifier { command: bool },
    /// An ordinary key went down.
    Key(Key),
    MouseDown { x: f64, y: f64 },
    MouseUp { x: f64, y: f64 },
    MouseMove { x: f64, y: f64 },
}

/// Called on the listener's thread for every event, before the event reaches any app. Returns true to swallow
/// the event (modifiers are never swallowed). It must return at once: every key press of the user goes through it.
pub type InputHandler = Box<dyn FnMut(InputEvent) -> bool + Send>;

#[derive(Debug)]
pub enum PlatformError {
    /// The system refuses to let this app listen to the keyboard (macOS: Accessibility not granted).
    NotPermitted,
    Unsupported,
    Other(String),
}

impl std::fmt::Display for PlatformError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PlatformError::NotPermitted => write!(f, "the system does not allow this app to listen to the keyboard"),
            PlatformError::Unsupported => write!(f, "not supported on this system"),
            PlatformError::Other(message) => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for PlatformError {}

/// Listens to the keyboard and the mouse system-wide until dropped.
pub struct InputListener(imp::InputListener);

impl InputListener {
    pub fn start(hotkey: Hotkey, handler: InputHandler) -> Result<InputListener, PlatformError> {
        imp::InputListener::start(hotkey, handler).map(InputListener)
    }

    /// Changes the dictation key without restarting the listener.
    pub fn set_hotkey(&self, hotkey: Hotkey) {
        self.0.set_hotkey(hotkey);
    }
}

/// The app in front and the title of its window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FrontApp {
    /// Bundle identifier on Mac (`com.microsoft.VSCode`), lower-case executable name on Windows (`code.exe`).
    pub id: String,
    pub name: String,
    pub window_title: String,
    pub pid: u32,
}

pub fn front_app() -> FrontApp {
    imp::front_app()
}

/// Writes `text` where the cursor is: clipboard, paste shortcut, then the previous clipboard comes back when
/// `keep_clipboard` is set. Returns once the paste shortcut has been sent.
pub fn insert_text(text: &str, keep_clipboard: bool) {
    imp::insert_text(text, keep_clipboard);
}

pub fn copy_to_clipboard(text: &str) {
    imp::copy_to_clipboard(text);
}

/// Whole text of the field that has the focus; `None` when the app does not expose it.
pub fn focused_text() -> Option<String> {
    imp::focused_text()
}

/// The character just before the cursor; `None` at the start of a field or when the app does not say.
pub fn char_before_cursor() -> Option<char> {
    imp::char_before_cursor()
}

/// Selected text in the app in front: `None` when the app does not answer, `Some("")` when nothing is selected.
pub fn selected_text() -> Option<String> {
    imp::selected_text()
}

/// Selected text read through the clipboard (copy shortcut), for apps that do not expose their selection.
pub fn selected_text_by_copy() -> Option<String> {
    imp::selected_text_by_copy()
}

/// What the focused field answers to each question Plume asks it (kinds and lengths, never the text), for the
/// diagnostics of a system where reading fields fails. Empty where there is nothing more to say.
pub fn describe_focus() -> String {
    imp::describe_focus()
}

/// Electron apps on Mac only build their accessibility tree when asked: ask (or stop asking) for this app.
/// No effect elsewhere.
pub fn set_accessibility_tree(pid: u32, on: bool) {
    imp::set_accessibility_tree(pid, on);
}

/// Current position of the mouse, same coordinates as `InputEvent::MouseMove`.
pub fn cursor_position() -> (f64, f64) {
    imp::cursor_position()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Permission {
    Granted,
    Denied,
    /// Never asked yet.
    Undetermined,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionKind {
    Microphone,
    /// Listening to the dictation key and pasting (macOS "Accessibility"). Always granted on Windows.
    Accessibility,
}

pub fn permission(kind: PermissionKind) -> Permission {
    imp::permission(kind)
}

/// Shows the system prompt when the system has one; otherwise opens the right settings page.
pub fn request_permission(kind: PermissionKind) {
    imp::request_permission(kind);
}

pub fn open_permission_settings(kind: PermissionKind) {
    imp::open_permission_settings(kind);
}

/// Lowers the system output volume to a quarter until `restore_volume`.
pub fn duck_volume() {
    imp::duck_volume();
}

pub fn restore_volume() {
    imp::restore_volume();
}

/// macOS: the Fn key is set to do nothing when pressed alone (otherwise a short press opens the emoji picker).
/// `None` on systems where the question does not exist.
pub fn fn_key_does_nothing() -> Option<bool> {
    imp::fn_key_does_nothing()
}

/// An app of this machine, for the list of writing styles per app.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppInfo {
    /// Same identifier as `FrontApp::id`.
    pub id: String,
    pub name: String,
    /// The app's icon as a PNG data URL (32 points), when the system gives one.
    pub icon: Option<String>,
}

/// The installed app with this identifier, or `None` when it is not on this machine.
pub fn app_info(id: &str) -> Option<AppInfo> {
    imp::app_info(id)
}

/// The apps with a window that are running now.
pub fn running_apps() -> Vec<AppInfo> {
    imp::running_apps()
}

/// Whether an app with this identifier is running now. Cheap: no icons, no window list.
pub fn is_app_running(id: &str) -> bool {
    imp::is_app_running(id)
}

/// Bytes as base64 (for data URLs), without a dependency.
pub fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { ALPHABET[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { ALPHABET[n as usize & 63] as char } else { '=' });
    }
    out
}

/// BCP 47 locale of the user's session ("fr-FR"), for the language of the interface.
pub fn system_locale() -> String {
    imp::system_locale()
}

/// Name and version of the system, as shown in the diagnostics ("macOS 26.1", "Windows 11 (26100)").
pub fn os_version() -> String {
    imp::os_version()
}

/// Whether the system's spell checker knows this word in one of these languages ("fr", "en").
/// `None` when the system has no spell checker to ask: the caller decides without it.
pub fn spelling_known(word: &str, languages: &[&str]) -> Option<bool> {
    imp::spelling_known(word, languages)
}

/// Whether a space is needed between what is before the cursor and the text about to be written.
pub fn needs_space(previous: char, text: &str) -> bool {
    let Some(first) = text.chars().next() else { return false };
    if previous.is_whitespace() || "([{«\"'’/-@".contains(previous) {
        return false;
    }
    if ".,;:!?)]}»…".contains(first) || first == '\n' || first == '\r' {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_keys_round_trip() {
        for h in [Hotkey::Fn, Hotkey::RightOption, Hotkey::RightCommand, Hotkey::RightControl, Hotkey::CtrlWin] {
            assert_eq!(Hotkey::from_key(h.key()), Some(h));
        }
    }

    #[test]
    fn a_key_from_another_system_falls_back_to_the_default() {
        let default = Hotkey::available()[0];
        assert_eq!(Hotkey::for_this_system("nonsense"), default);
        assert_eq!(Hotkey::for_this_system("rightControl"), Hotkey::RightControl);
        #[cfg(target_os = "macos")]
        assert_eq!(Hotkey::for_this_system("ctrlWin"), Hotkey::Fn);
        #[cfg(target_os = "windows")]
        assert_eq!(Hotkey::for_this_system("fn"), Hotkey::CtrlWin);
    }

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64(&[0xff, 0xfe, 0xfd]), "//79");
    }

    #[test]
    fn space_before_the_text() {
        assert!(needs_space('a', "bonjour"));
        assert!(needs_space('.', "Bonjour"));
        assert!(!needs_space(' ', "bonjour"));
        assert!(!needs_space('(', "bonjour"));
        assert!(!needs_space('a', ", puis"));
        assert!(!needs_space('a', "\nligne"));
        assert!(!needs_space('a', ""));
        assert!(!needs_space('’', "est"));
    }
}
