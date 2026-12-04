//! Checks the Windows adapter against a real desktop: opens Notepad, inserts a text the way Plume inserts a
//! dictation, reads it back through UI Automation, and presses Ctrl+Windows to see the dictation key fire.
//! Run by the continuous integration on a Windows machine; prints one PASS or FAIL line per check and exits
//! with the number of failures.
//!
//!   cargo run -p plume-platform --example winprobe
//!
//! With arguments, it runs a whole dictation in the real app instead: Plume is started on a data folder of its
//! own with a WAV file in place of the microphone, Ctrl+Windows is held by script while the file plays, and the
//! text is read back from Notepad.
//!
//!   winprobe dictate <plume.exe> <speech.wav> <seconds to hold> <folder with the model files> <words expected>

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

    /// Clicks in the middle of the first visible window of a process.
    fn click_window_of(pid: u32) {
        use windows::Win32::Foundation::{HWND, LPARAM, RECT};
        use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT};
        use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, SetCursorPos};
        struct Search(u32, Option<RECT>);
        unsafe extern "system" fn visit(window: HWND, lparam: LPARAM) -> windows::core::BOOL {
            let search = &mut *(lparam.0 as *mut Search);
            let mut owner = 0u32;
            GetWindowThreadProcessId(window, Some(&mut owner));
            let mut rect = RECT::default();
            if owner == search.0 && IsWindowVisible(window).as_bool() && GetWindowRect(window, &mut rect).is_ok() && rect.right - rect.left > 200 {
                search.1 = Some(rect);
                return false.into();
            }
            true.into()
        }
        let mut search = Search(pid, None);
        unsafe {
            let _ = EnumWindows(Some(visit), LPARAM(&mut search as *mut _ as isize));
            let Some(rect) = search.1 else {
                println!("no window found for process {pid}");
                return;
            };
            let _ = SetCursorPos((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2);
            for flags in [MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP] {
                let input = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: flags, ..Default::default() } } };
                SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
                std::thread::sleep(Duration::from_millis(60));
            }
        }
    }

    let mut failures = 0;
    let mut check = |name: &str, ok: bool, detail: String| {
        println!("{} {name} — {detail}", if ok { "PASS" } else { "FAIL" });
        if !ok {
            failures += 1;
        }
    };

    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("dictate") {
        let [_, plume, wav, hold, models, expected] = &args[..] else {
            eprintln!("usage: winprobe dictate <plume.exe> <speech.wav> <seconds> <models folder> <words expected>");
            std::process::exit(2);
        };
        // A data folder of its own, with the lightest model already in place and no AI.
        let data = std::env::temp_dir().join(format!("plume-e2e-{}", std::process::id()));
        std::fs::create_dir_all(data.join("models")).expect("data folder");
        for entry in std::fs::read_dir(models).expect("models folder").flatten() {
            if entry.path().extension().is_some_and(|x| x == "bin") {
                std::fs::copy(entry.path(), data.join("models").join(entry.file_name())).expect("copy of a model");
            }
        }
        std::fs::write(
            data.join("settings.json"),
            r#"{"hotkey":"ctrlWin","engine":"off","polishEngine":"off","autoReview":false,"language":"en","transcriptionModel":"small","sounds":false,"duckVolume":false}"#,
        )
        .expect("settings");
        let log = data.join("logs").join("dictee.log");
        let read_log = || std::fs::read_to_string(&log).unwrap_or_default();

        let mut app = std::process::Command::new(plume)
            .arg("--hidden")
            .env("PLUME_DATA_DIR", &data)
            .env("PLUME_FEED_WAV", wav)
            .env("PLUME_TRACE_INPUT", "1")
            .spawn()
            .expect("Plume did not start");
        let started = std::time::Instant::now();
        while started.elapsed() < Duration::from_secs(90) && !read_log().contains("whisper ready") {
            std::thread::sleep(Duration::from_millis(500));
        }
        check("Plume starts and loads its model", read_log().contains("whisper ready"), format!("{:.0}s", started.elapsed().as_secs_f64()));
        check("the dictation key is listened to", read_log().contains("listening to the dictation key"), String::new());

        let before = front_app();
        println!("in front once Plume has started: {} {:?}", before.id, before.window_title);
        let mut notepad = std::process::Command::new("notepad.exe").spawn().expect("notepad did not start");
        std::thread::sleep(Duration::from_secs(4));
        if !front_app().id.contains("notepad") {
            // Windows does not give the foreground to a window opened by a background program: do what a
            // person does, click in it.
            click_window_of(notepad.id());
            std::thread::sleep(Duration::from_secs(1));
        }
        let front = front_app();
        check("Notepad is in front", front.id.contains("notepad"), format!("{} {:?}", front.id, front.window_title));

        press(VK_LCONTROL, true);
        press(VK_LWIN, true);
        std::thread::sleep(Duration::from_secs_f64(hold.parse().unwrap_or(12.0)));
        press(VK_LWIN, false);
        press(VK_LCONTROL, false);

        // The text arrives after the transcription: wait for it in the field.
        let wanted = expected.to_lowercase();
        let waited = std::time::Instant::now();
        let mut field = String::new();
        while waited.elapsed() < Duration::from_secs(60) {
            field = focused_text().unwrap_or_default();
            if field.to_lowercase().contains(&wanted) {
                break;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        check("the dictation started", read_log().contains("started in"), String::new());
        check(
            "the dictated text is in Notepad",
            field.to_lowercase().contains(&wanted),
            format!("after {:.1}s the field holds: {field:?}", waited.elapsed().as_secs_f64()),
        );
        check("front app unchanged: the pill did not take the focus", front_app().id.contains("notepad"), front_app().id);

        println!("--- log of the app");
        for line in read_log().lines() {
            println!("{line}");
        }
        let _ = notepad.kill();
        let _ = app.kill();
        println!("{failures} failure(s)");
        std::process::exit(failures);
    }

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
    println!("focused field: {}", describe_focus());
    let before = char_before_cursor();
    check("character before the cursor", before == Some('.'), format!("{before:?}"));
    let selected = selected_text();
    // A field that does not expose its selection is not a failure: Plume then reads it by copying.
    check(
        "selection",
        matches!(selected.as_deref(), Some("") | None),
        match &selected {
            Some(_) => "exposed by the field, nothing selected".to_string(),
            None => "not exposed by this field: command mode will copy the selection instead".to_string(),
        },
    );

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
