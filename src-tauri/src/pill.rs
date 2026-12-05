//! The dictation pill: a small transparent window at the bottom of the screen, always on top, that never takes
//! the focus and lets the mouse through. Its clicks and hover are read by the keyboard and mouse listener and
//! tested here against the zones the pill declares, so that clicking it never steals the focus from the app
//! the user is writing in.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use plume_platform::InputEvent;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder};

use crate::controller::Msg;
use crate::state::{lock, Plume};

pub const LABEL: &str = "pill";
/// Size of the window, in CSS pixels (`PILL_WINDOW` in the contract).
const WIDTH: f64 = 480.0;
const HEIGHT: f64 = 84.0;

#[derive(Clone, Debug, PartialEq)]
struct Zone {
    action: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

struct Inner {
    phase: Value,
    zones: Vec<Zone>,
    /// Top-left corner of the window, in the unit of the mouse events.
    origin: (f64, f64),
    /// Mouse units per CSS pixel (1 on Mac, the scale factor on Windows).
    unit: f64,
    hover: Option<String>,
    pressed: Option<String>,
    last_level: Instant,
}

pub struct Pill {
    inner: Mutex<Inner>,
    /// Events for the page of the pill, sent by a thread of their own: the mouse is read inside the system's
    /// input hook, which must return at once (Windows unplugs a hook that is slow to answer).
    outbox: Mutex<Option<std::sync::mpsc::Sender<Value>>>,
    /// Counts the messages shown, so that an old timer does not hide a newer message.
    generation: AtomicU64,
}

impl Default for Pill {
    fn default() -> Self {
        Pill {
            inner: Mutex::new(Inner {
                phase: json!({ "kind": "hidden" }),
                zones: Vec::new(),
                origin: (0.0, 0.0),
                unit: 1.0,
                hover: None,
                pressed: None,
                last_level: Instant::now(),
            }),
            generation: AtomicU64::new(0),
            outbox: Mutex::new(None),
        }
    }
}

/// Creates the window, shown once and never hidden: showing a window later could take the focus away from the
/// app in front. When there is nothing to show, the page inside is simply empty.
pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("pill.html".into()))
        .title("Plume pill")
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
    let (outbox, pointer_events) = std::sync::mpsc::channel::<Value>();
    *lock(&crate::state::plume(app).pill.outbox) = Some(outbox);
    let handle = app.clone();
    std::thread::spawn(move || {
        for payload in pointer_events {
            let _ = handle.emit_to(LABEL, "pill_pointer", payload);
        }
    });
    place(app);
    Ok(())
}

/// Puts the pill at the bottom centre of the screen where the mouse is.
pub fn place(app: &AppHandle) {
    let Some(window) = app.get_webview_window(LABEL) else { return };
    let monitor = app
        .cursor_position()
        .ok()
        .and_then(|at| app.monitor_from_point(at.x, at.y).ok().flatten())
        .or_else(|| window.primary_monitor().ok().flatten());
    let Some(monitor) = monitor else { return };
    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let (width, height) = (WIDTH * scale, HEIGHT * scale);
    let x = area.position.x as f64 + (area.size.width as f64 - width) / 2.0;
    // `PLUME_PILL_LIFT` raises the pill by that many points: for trying a second copy of Plume above the first.
    let lift = std::env::var("PLUME_PILL_LIFT").ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0) * scale;
    let y = area.position.y as f64 + area.size.height as f64 - height - lift;
    let _ = window.set_position(PhysicalPosition::new(x.round(), y.round()));
    let plume = crate::state::plume(app);
    let mut inner = lock(&plume.pill.inner);
    if cfg!(target_os = "macos") {
        // Mouse events are in points on Mac.
        inner.origin = (x.round() / scale, y.round() / scale);
        inner.unit = 1.0;
    } else {
        inner.origin = (x.round(), y.round());
        inner.unit = scale;
    }
}

impl Pill {
    pub fn phase(&self) -> Value {
        lock(&self.inner).phase.clone()
    }

    pub fn is_message(&self) -> bool {
        lock(&self.inner).phase["kind"] == "message"
    }

    pub fn is_shown(&self) -> bool {
        let kind = lock(&self.inner).phase["kind"].clone();
        kind != "hidden" && kind != "idle"
    }

    fn set(&self, plume: &Plume, phase: Value) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        lock(&self.inner).phase = phase.clone();
        let _ = plume.app.emit_to(LABEL, "pill_phase", phase);
    }

    pub fn listening(&self, plume: &Plume, hands_free: bool, command: bool, since_ms: u64) {
        self.set(plume, json!({ "kind": "listening", "handsFree": hands_free, "command": command, "since": since_ms }));
    }

    pub fn processing(&self, plume: &Plume, command: bool) {
        self.set(plume, json!({ "kind": "processing", "command": command }));
    }

    /// Back to rest: the thin line when the user keeps the pill visible, nothing otherwise.
    pub fn rest(&self, plume: &Plume) {
        let kind = if plume.settings().idle_pill { "idle" } else { "hidden" };
        self.set(plume, json!({ "kind": kind }));
    }

    /// Shows a message for a moment, then goes back to rest.
    pub fn flash(&self, plume: &Arc<Plume>, text: &str, is_error: bool, seconds: f64) {
        self.set(plume, json!({ "kind": "message", "text": text, "isError": is_error }));
        let generation = self.generation.load(Ordering::Relaxed);
        let plume = plume.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs_f64(seconds));
            if plume.pill.generation.load(Ordering::Relaxed) == generation {
                plume.pill.rest(&plume);
            }
        });
    }

    /// Microphone level for the wave. The engine sends ten a second (`LevelMeter`); the limit here only guards
    /// against a source that would send more.
    pub fn push_level(&self, app: &AppHandle, level: f32) {
        {
            let mut inner = lock(&self.inner);
            if inner.last_level.elapsed() < Duration::from_millis(33) {
                return;
            }
            inner.last_level = Instant::now();
        }
        let _ = app.emit_to(LABEL, "pill_level", json!({ "level": level }));
    }

    pub fn set_zones(&self, zones: &Value) {
        let parsed: Vec<Zone> = zones
            .as_array()
            .map(|list| {
                list.iter()
                    .filter_map(|z| {
                        let rect = &z["rect"];
                        Some(Zone {
                            action: z["action"].as_str()?.to_string(),
                            x: rect["x"].as_f64()?,
                            y: rect["y"].as_f64()?,
                            width: rect["width"].as_f64()?,
                            height: rect["height"].as_f64()?,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        lock(&self.inner).zones = parsed;
    }

    /// The mouse, seen by the listener. Returns true when the pill takes the event (a press or a release on
    /// one of its zones), so that it does not reach the app underneath.
    pub fn on_mouse(&self, plume: &Plume, event: InputEvent) -> bool {
        let (x, y, kind) = match event {
            InputEvent::MouseMove { x, y } => (x, y, 0),
            InputEvent::MouseDown { x, y } => (x, y, 1),
            InputEvent::MouseUp { x, y } => (x, y, 2),
            _ => return false,
        };
        let mut inner = lock(&self.inner);
        if inner.zones.is_empty() && inner.pressed.is_none() && inner.hover.is_none() {
            return false;
        }
        let local = ((x - inner.origin.0) / inner.unit, (y - inner.origin.1) / inner.unit);
        let zone = zone_at(&inner.zones, local);
        let before = (inner.hover.clone(), inner.pressed.clone());
        let mut swallow = false;
        let mut action = None;
        match kind {
            0 => inner.hover = zone,
            1 => {
                inner.hover = zone.clone();
                if zone.is_some() {
                    inner.pressed = zone;
                    swallow = true;
                }
            }
            _ => {
                if let Some(pressed) = inner.pressed.take() {
                    swallow = true;
                    // Like a button: the action happens when released on the zone that was pressed.
                    if zone.as_deref() == Some(pressed.as_str()) {
                        action = Some(pressed);
                    }
                }
                inner.hover = zone;
            }
        }
        let after = (inner.hover.clone(), inner.pressed.clone());
        drop(inner);
        if before != after {
            if let Some(outbox) = lock(&self.outbox).as_ref() {
                let _ = outbox.send(json!({ "hover": after.0, "pressed": after.1 }));
            }
        }
        if let Some(action) = action {
            plume.send(Msg::Pill(action));
        }
        swallow
    }
}

/// The zone under a point (in CSS pixels of the pill window): the smallest one wins, so that a button inside
/// the body of the pill is hit before the body.
fn zone_at(zones: &[Zone], point: (f64, f64)) -> Option<String> {
    zones
        .iter()
        .filter(|z| point.0 >= z.x && point.0 < z.x + z.width && point.1 >= z.y && point.1 < z.y + z.height)
        .min_by(|a, b| (a.width * a.height).total_cmp(&(b.width * b.height)))
        .map(|z| z.action.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zone(action: &str, x: f64, y: f64, width: f64, height: f64) -> Zone {
        Zone { action: action.into(), x, y, width, height }
    }

    #[test]
    fn the_smallest_zone_wins() {
        let zones = [zone("start", 100.0, 40.0, 280.0, 40.0), zone("finish", 300.0, 46.0, 60.0, 28.0), zone("cancel", 360.0, 46.0, 20.0, 28.0)];
        assert_eq!(zone_at(&zones, (150.0, 60.0)).as_deref(), Some("start"));
        assert_eq!(zone_at(&zones, (310.0, 60.0)).as_deref(), Some("finish"));
        assert_eq!(zone_at(&zones, (365.0, 60.0)).as_deref(), Some("cancel"));
        assert_eq!(zone_at(&zones, (50.0, 60.0)), None);
        // The right and bottom edges are outside.
        assert_eq!(zone_at(&zones, (380.0, 60.0)), None);
    }

    #[test]
    fn zones_are_read_from_the_contract_shape() {
        let pill = Pill::default();
        pill.set_zones(&json!([
            { "action": "finish", "label": "Finir", "rect": { "x": 1, "y": 2, "width": 3, "height": 4 } },
            { "action": "broken" },
        ]));
        assert_eq!(lock(&pill.inner).zones, vec![zone("finish", 1.0, 2.0, 3.0, 4.0)]);
        pill.set_zones(&json!([]));
        assert!(lock(&pill.inner).zones.is_empty());
    }
}
