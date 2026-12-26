//! Looks at what the platform layer sees on this machine, without changing anything:
//!   cargo run -p plume-platform --example probe -- [seconds to listen] [app identifier to look for]
//! Prints lengths and kinds only, never the text of a field.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use plume_core::hotkey::{Hotkey, Key};
use plume_platform::*;

fn main() {
    let seconds: u64 = std::env::args().nth(1).and_then(|v| v.parse().ok()).unwrap_or(0);
    println!("microphone: {:?}", permission(PermissionKind::Microphone));
    println!("accessibility: {:?}", permission(PermissionKind::Accessibility));
    println!("fn key does nothing: {:?}", fn_key_does_nothing());
    let app = front_app();
    println!("front app: id={} name={} pid={} title={} chars", app.id, app.name, app.pid, app.window_title.chars().count());
    println!("cursor: {:?}", cursor_position());
    println!("focused text: {:?} chars", focused_text().map(|t| t.chars().count()));
    println!("char before cursor: {}", if char_before_cursor().is_some() { "yes" } else { "none" });
    println!("selected text: {:?} chars", selected_text().map(|t| t.chars().count()));
    println!("focused field: {}", describe_focus());
    if let Some(id) = std::env::args().nth(2) {
        println!("{id} is running: {}", is_app_running(&id));
    }
    if seconds == 0 {
        return;
    }
    let counts: Arc<[AtomicUsize; 4]> = Arc::new([const { AtomicUsize::new(0) }; 4]);
    let seen = counts.clone();
    let hotkey = Hotkey::available()[0];
    match InputListener::start(
        hotkey,
        Box::new(move |event| {
            let slot = match event {
                InputEvent::Hotkey { down, command } => {
                    println!("  hotkey {} (command: {command})", if down { "down" } else { "up" });
                    0
                }
                InputEvent::Modifier { .. } => 1,
                InputEvent::Key(key) => {
                    if key != Key::Other {
                        println!("  key {key:?}");
                    }
                    2
                }
                _ => 3,
            };
            seen[slot].fetch_add(1, Ordering::Relaxed);
            false // never swallow: this is a probe
        }),
    ) {
        Ok(listener) => {
            println!("listening for {seconds}s with {hotkey:?}…");
            std::thread::sleep(Duration::from_secs(seconds));
            drop(listener);
            let n: Vec<usize> = counts.iter().map(|c| c.load(Ordering::Relaxed)).collect();
            println!("hotkey events {}, modifier {}, keys {}, mouse {}", n[0], n[1], n[2], n[3]);
        }
        Err(error) => println!("listener: {error}"),
    }
}
