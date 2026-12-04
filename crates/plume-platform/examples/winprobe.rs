//! Checks the Windows adapter against a real desktop: opens Notepad, inserts a text the way Plume inserts a
//! dictation, reads it back through UI Automation, and presses Ctrl+Windows to see the dictation key fire.
//! Run by the continuous integration on a Windows machine; prints one PASS or FAIL line per check and exits
//! with the number of failures.
//!
//!   cargo run -p plume-platform --example winprobe

#[cfg(not(windows))]
fn main() {
    println!("winprobe only runs on Windows");
}

#[cfg(windows)]
fn main() {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use plume_platform::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_LCONTROL, VK_LWIN,
    };

    fn press(key: VIRTUAL_KEY, down: bool) {
        let input = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT { wVk: key, wScan: 0, dwFlags: if down { KEYBD_EVENT_FLAGS(0) } else { KEYEVENTF_KEYUP }, time: 0, dwExtraInfo: 0 },
            },
        };
        unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
        std::thread::sleep(Duration::from_millis(60));
    }

    let mut failures = 0;
    let mut check = |name: &str, ok: bool, detail: String| {
        println!("{} {name} — {detail}", if ok { "PASS" } else { "FAIL" });
        if !ok {
            failures += 1;
        }
    };

    println!("system: {} · locale {}", os_version(), system_locale());
    check("locale", !system_locale().is_empty(), system_locale());

    let mut notepad = std::process::Command::new("notepad.exe").spawn().expect("notepad did not start");
    std::thread::sleep(Duration::from_secs(4));

    let front = front_app();
    check("front app", front.id.contains("notepad"), format!("id={} name={} title={:?}", front.id, front.name, front.window_title));

    const TEXT: &str = "Plume écrit ici, avec des accents : à é ç.";
    insert_text(TEXT, true);
    std::thread::sleep(Duration::from_millis(1500));
    let field = focused_text();
    check(
        "insertion read back",
        field.as_deref().is_some_and(|t| t.contains(TEXT)),
        format!("field holds {:?} characters", field.as_ref().map(|t| t.chars().count())),
    );
    let before = char_before_cursor();
    check("character before the cursor", before == Some('.'), format!("{before:?}"));
    let selected = selected_text();
    check("selection", selected.as_deref() == Some(""), format!("{selected:?}"));

    // A second insertion: the space before it is decided from what precedes the cursor.
    let mut next = "Deuxième phrase.".to_string();
    if before.is_some_and(|c| needs_space(c, &next)) {
        next.insert(0, ' ');
    }
    insert_text(&next, true);
    std::thread::sleep(Duration::from_millis(1500));
    let field = focused_text().unwrap_or_default();
    check("second insertion with its space", field.contains("ç. Deuxième phrase."), format!("{} characters", field.chars().count()));

    // The dictation key: Ctrl+Windows held together, then released.
    let seen: Arc<Mutex<Vec<InputEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = seen.clone();
    let listener = InputListener::start(
        Hotkey::CtrlWin,
        Box::new(move |event| {
            if !matches!(event, InputEvent::MouseMove { .. }) {
                sink.lock().unwrap().push(event);
            }
            false
        }),
    );
    check("keyboard listener starts", listener.is_ok(), listener.as_ref().err().map(|e| e.to_string()).unwrap_or_default());
    std::thread::sleep(Duration::from_millis(300));
    press(VK_LCONTROL, true);
    press(VK_LWIN, true);
    std::thread::sleep(Duration::from_millis(400));
    press(VK_LWIN, false);
    press(VK_LCONTROL, false);
    std::thread::sleep(Duration::from_millis(400));
    let events = seen.lock().unwrap().clone();
    check(
        "Ctrl+Windows is the dictation key",
        events.contains(&InputEvent::Hotkey { down: true, command: false }) && events.contains(&InputEvent::Hotkey { down: false, command: false }),
        format!("{events:?}"),
    );
    drop(listener);

    let apps = running_apps();
    check("running apps", apps.iter().any(|a| a.id.contains("notepad")), format!("{} apps with a window", apps.len()));
    println!("cursor at {:?}", cursor_position());

    let _ = notepad.kill();
    println!("{failures} failure(s)");
    std::process::exit(failures);
}
