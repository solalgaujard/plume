//! The dictation pill: a small window at the bottom of the screen, above every app, that never takes the keyboard and
//! lets the mouse through. The listener of the keyboard reads its clicks, tested here against the zones its page
//! declares: clicking it never moves the focus of the app the person writes in.

use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use plume_core::{lock, unicode};
use plume_platform::InputEvent;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder};

use crate::controller::Msg;
use crate::state::{plume, Plume};

pub const LABEL: &str = "pill";
/// In CSS pixels (`PILL_WINDOW` in the contract).
const WIDTH: f64 = 480.0;
const HEIGHT: f64 = 84.0;

/// What the pill shows.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Phase {
    #[default]
    Hidden,
    /// A thin line, for those who keep the pill visible.
    Idle,
    /// `since`: in milliseconds since 1970.
    Listening { hands_free: bool, command: bool, since: i64 },
    Processing { command: bool },
    Message { text: String, is_error: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PillAction {
    Start,
    Finish,
    Cancel,
    Dismiss,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct Rect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

/// A place of the pill that answers to a click.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct Zone {
    action: PillAction,
    rect: Rect,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
struct Pointer {
    hover: Option<PillAction>,
    pressed: Option<PillAction>,
}

#[derive(Default)]
struct Inner {
    /// What goes on, and the message shown over it for a moment.
    now: Phase,
    message: Option<Phase>,
    /// Counts the messages: the end of an old one does not hide a newer one.
    messages: u64,
    zones: Vec<Zone>,
    pointer: Pointer,
    /// Top-left corner of the window and size of a CSS pixel, in the unit of the mouse events.
    origin: (f64, f64),
    unit: f64,
}

pub struct Pill {
    inner: Mutex<Inner>,
    /// To the page, by a thread of its own: the mouse is read inside a hook of the system that must return at once.
    pointer: Sender<Pointer>,
}

/// Creates the window, never hidden afterwards: showing a window can take the focus from the app in front. With
/// nothing to say, its page is empty.
pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("pill.html".into()))
        .title("Plume")
        .inner_size(WIDTH, HEIGHT)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .resizable(false)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .skip_taskbar(true)
        .focused(false)
        .focusable(false)
        .build()?;
    window.set_ignore_cursor_events(true)?;
    crate::glass::prepare_pill(&window);
    place(app);
    Ok(())
}

/// Puts the pill at the bottom centre of the screen where the mouse is.
pub fn place(app: &AppHandle) {
    let Some(window) = app.get_webview_window(LABEL) else { return };
    let mouse = app.cursor_position().ok().and_then(|at| app.monitor_from_point(at.x, at.y).ok().flatten());
    let Some(monitor) = mouse.or_else(|| window.primary_monitor().ok().flatten()) else { return };
    let (scale, area) = (monitor.scale_factor(), monitor.work_area());
    // `PLUME_PILL_LIFT`: so many points higher, to try a second Plume above the first.
    let lift = std::env::var("PLUME_PILL_LIFT").ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or_default();
    let x = (area.position.x as f64 + (area.size.width as f64 - WIDTH * scale) / 2.0).round();
    let y = (area.position.y as f64 + area.size.height as f64 - (HEIGHT + lift) * scale).round();
    let _ = window.set_position(PhysicalPosition::new(x, y));
    let plume = plume(app);
    let mut inner = lock(&plume.pill.inner);
    // The mouse is in points on a Mac, in pixels on Windows.
    (inner.origin, inner.unit) = if cfg!(target_os = "macos") { ((x / scale, y / scale), 1.0) } else { ((x, y), scale) };
}

impl Plume {
    /// Tells the person something, on the pill.
    pub fn say(self: &Arc<Self>, fr: &str, en: &str) {
        self.pill.flash(self, self.lang().pick(fr, en), false);
    }

    /// Tells the person what went wrong.
    pub fn alert(self: &Arc<Self>, fr: &str, en: &str) {
        self.pill.flash(self, self.lang().pick(fr, en), true);
    }
}

impl Pill {
    pub fn new(app: AppHandle) -> Pill {
        let (pointer, moves) = mpsc::channel::<Pointer>();
        std::thread::spawn(move || {
            for pointer in moves {
                let _ = app.emit_to(LABEL, "pill_pointer", pointer);
            }
        });
        Pill { inner: Mutex::default(), pointer }
    }

    pub fn phase(&self) -> Phase {
        let inner = lock(&self.inner);
        inner.message.as_ref().unwrap_or(&inner.now).clone()
    }

    pub fn is_at_rest(&self) -> bool {
        matches!(self.phase(), Phase::Hidden | Phase::Idle)
    }

    /// Shows what goes on. A message stays over it, unless there is a dictation to show.
    pub fn show(&self, plume: &Plume, phase: Phase) {
        let mut inner = lock(&self.inner);
        if inner.now == phase {
            return;
        }
        if !matches!(phase, Phase::Hidden | Phase::Idle) {
            inner.message = None;
        }
        inner.now = phase;
        drop(inner);
        self.send(plume);
    }

    /// Shows a message, for the time it takes to notice it and to read it. While the person speaks, only an error covers
    /// the wave.
    pub fn flash(&self, plume: &Arc<Plume>, text: &str, is_error: bool) {
        let read = Duration::from_millis(1_200 + 60 * unicode::count(text) as u64);
        let mut inner = lock(&self.inner);
        if !is_error && matches!(inner.now, Phase::Listening { .. }) {
            return;
        }
        inner.message = Some(Phase::Message { text: text.into(), is_error });
        inner.messages += 1;
        let number = inner.messages;
        drop(inner);
        self.send(plume);
        let plume = plume.clone();
        std::thread::spawn(move || {
            std::thread::sleep(read);
            if lock(&plume.pill.inner).messages == number {
                plume.pill.dismiss(&plume);
            }
        });
    }

    pub fn dismiss(&self, plume: &Plume) {
        if lock(&self.inner).message.take().is_some() {
            self.send(plume);
        }
    }

    fn send(&self, plume: &Plume) {
        let _ = plume.app.emit_to(LABEL, "pill_phase", self.phase());
    }

    /// Loudness of the voice, for the wave.
    pub fn push_level(&self, plume: &Plume, level: f32) {
        let _ = plume.app.emit_to(LABEL, "pill_level", json!({ "level": level }));
    }

    pub fn set_zones(&self, zones: Vec<Zone>) {
        lock(&self.inner).zones = zones;
    }

    /// The mouse moved or clicked somewhere. Returns whether the pill takes the event, which then does not reach the
    /// app underneath. Like a button, a zone acts when the mouse is released on the zone it pressed.
    pub fn on_mouse(&self, plume: &Plume, event: InputEvent) -> bool {
        let (InputEvent::MouseMove { x, y } | InputEvent::MouseDown { x, y } | InputEvent::MouseUp { x, y }) = event else { return false };
        let mut inner = lock(&self.inner);
        let hover = zone_at(&inner.zones, ((x - inner.origin.0) / inner.unit, (y - inner.origin.1) / inner.unit));
        let before = inner.pointer;
        let (pressed, taken) = match event {
            InputEvent::MouseDown { .. } => (hover, hover.is_some()),
            InputEvent::MouseUp { .. } => (None, before.pressed.is_some()),
            _ => (before.pressed, false),
        };
        inner.pointer = Pointer { hover, pressed };
        if inner.pointer != before {
            let _ = self.pointer.send(inner.pointer);
        }
        drop(inner);
        if let (InputEvent::MouseUp { .. }, Some(action), true) = (event, before.pressed, before.pressed == hover) {
            plume.send(Msg::Pill(action));
        }
        taken
    }
}

/// The zone under a point of the window. The smallest one wins: a button is on the body of the pill.
fn zone_at(zones: &[Zone], (x, y): (f64, f64)) -> Option<PillAction> {
    zones
        .iter()
        .filter(|Zone { rect: r, .. }| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height)
        .min_by(|a, b| (a.rect.width * a.rect.height).total_cmp(&(b.rect.width * b.rect.height)))
        .map(|zone| zone.action)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_smallest_zone_wins() {
        let zones: Vec<Zone> = serde_json::from_value(json!([
            { "action": "start", "label": "Dicter", "rect": { "x": 100, "y": 40, "width": 280, "height": 40 } },
            { "action": "finish", "label": "Finir", "rect": { "x": 300, "y": 46, "width": 60, "height": 28 } },
        ]))
        .unwrap();
        assert_eq!(zone_at(&zones, (150.0, 60.0)), Some(PillAction::Start));
        assert_eq!(zone_at(&zones, (310.0, 60.0)), Some(PillAction::Finish));
        assert_eq!(zone_at(&zones, (380.0, 60.0)), None, "the right edge is outside");
        assert_eq!(zone_at(&zones, (50.0, 60.0)), None);
    }

    #[test]
    fn the_page_reads_the_phases_of_the_contract() {
        let phase = Phase::Listening { hands_free: true, command: false, since: 5 };
        assert_eq!(json!(phase), json!({ "kind": "listening", "handsFree": true, "command": false, "since": 5 }));
        assert_eq!(json!(Phase::Message { text: "a".into(), is_error: true }), json!({ "kind": "message", "text": "a", "isError": true }));
        assert_eq!(json!(Phase::Hidden), json!({ "kind": "hidden" }));
    }
}
