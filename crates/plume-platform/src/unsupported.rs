//! Systems Plume does not run on yet (Linux): everything answers "not available", so the crate still builds.

use crate::{AppInfo, FrontApp, Hotkey, InputHandler, Permission, PermissionKind, PlatformError};

pub struct InputListener;

impl InputListener {
    pub fn start(_hotkey: Hotkey, _handler: InputHandler) -> Result<InputListener, PlatformError> {
        Err(PlatformError::Unsupported)
    }

    pub fn set_hotkey(&self, _hotkey: Hotkey) {}
}

pub fn front_app() -> FrontApp {
    FrontApp::default()
}
pub fn insert_text(_text: &str, _keep_clipboard: bool, _not_taken: Box<dyn FnOnce(bool) + Send>) {}
pub fn read_keyboard_layout() {}
pub fn copy_to_clipboard(_text: &str) {}
pub fn focused_text() -> Option<String> {
    None
}
pub fn char_before_cursor() -> Option<char> {
    None
}
pub fn selected_text() -> Option<String> {
    None
}
pub fn selected_text_by_copy() -> Option<String> {
    None
}
pub fn set_accessibility_tree(_pid: u32, _on: bool) {}
pub fn convert_to_wav(_from: &std::path::Path, _to: &std::path::Path) -> bool {
    false
}
pub fn cursor_position() -> (f64, f64) {
    (0.0, 0.0)
}
pub fn permission(_kind: PermissionKind) -> Permission {
    Permission::Denied
}
pub fn request_permission(_kind: PermissionKind) {}
pub fn open_permission_settings(_kind: PermissionKind) {}
pub fn duck_volume() {}
pub fn restore_volume() {}
pub fn fn_key_does_nothing() -> Option<bool> {
    None
}
pub fn system_locale() -> String {
    std::env::var("LANG").unwrap_or_default().split('.').next().unwrap_or("en").replace('_', "-")
}
pub fn os_version() -> String {
    std::env::consts::OS.to_string()
}
pub fn spelling_known(_word: &str, _languages: &[&str]) -> Option<bool> {
    None
}
pub fn app_info(_id: &str) -> Option<AppInfo> {
    None
}
pub fn running_apps() -> Vec<AppInfo> {
    Vec::new()
}
pub fn describe_focus() -> String {
    String::new()
}
