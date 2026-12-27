//! Checks Plume on a real Windows desktop, for the continuous integration. One PASS or FAIL line per check; exits with
//! the number of failures.
//!
//!   winprobe                                  what the system layer does with Notepad and the keyboard
//!   winprobe dictate <plume.exe> <speech.wav> <seconds to hold> <folder with the model | download> <words expected>
//!       a whole dictation in the app: the file plays in place of the microphone, Ctrl+Windows is held by script, the
//!       text is read in Notepad. `download`: Plume fetches its model itself, as on a new machine.

#[cfg(not(windows))]
fn main() {
    println!("winprobe only runs on Windows");
}

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let failures = match args[..] {
        [] => probe::system(),
        ["dictate", plume, wav, seconds, model, expected] => probe::dictate(plume, wav, seconds, model, expected),
        _ => panic!("see the top of winprobe.rs"),
    };
    println!("{failures} failure(s)");
    std::process::exit(failures);
}

#[cfg(windows)]
mod probe {
    use std::process::{Child, Command};
    use std::sync::{Arc, Mutex};
    use std::thread::sleep;
    use std::time::{Duration, Instant};

    use plume_core::hotkey::Hotkey;
    use plume_platform::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_LCONTROL, VK_LWIN,
    };

    #[derive(Default)]
    struct Checks(i32);

    impl Checks {
        fn say(&mut self, name: &str, ok: bool, detail: impl std::fmt::Debug) {
            println!("{} {name}: {detail:?}", if ok { "PASS" } else { "FAIL" });
            self.0 += i32::from(!ok);
        }
    }

    fn millis(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Waits until something is true, and says whether it came.
    fn wait_for(at_most: Duration, mut condition: impl FnMut() -> bool) -> bool {
        let started = Instant::now();
        while !condition() {
            if started.elapsed() > at_most {
                return false;
            }
            sleep(millis(100));
        }
        true
    }

    fn in_notepad() -> bool {
        front_app().id.contains("notepad")
    }

    fn open_notepad(checks: &mut Checks) -> Child {
        let notepad = Command::new("notepad.exe").spawn().expect("notepad did not start");
        let there = wait_for(millis(20_000), in_notepad);
        checks.say("Notepad is in front", there, front_app().id);
        sleep(millis(1500)); // its text field comes a little later
        notepad
    }

    fn close(mut program: Child) {
        let _ = program.kill();
        let _ = program.wait();
    }

    /// Holds Ctrl+Windows, as a person would.
    fn hold_the_dictation_key(time: Duration) {
        let press = |key: VIRTUAL_KEY, down: bool| {
            let flags = if down { KEYBD_EVENT_FLAGS(0) } else { KEYEVENTF_KEYUP };
            let input = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: key, dwFlags: flags, ..Default::default() } } };
            unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
            sleep(millis(60));
        };
        press(VK_LCONTROL, true);
        press(VK_LWIN, true);
        sleep(time);
        press(VK_LWIN, false);
        press(VK_LCONTROL, false);
    }

    pub fn system() -> i32 {
        let mut checks = Checks::default();
        println!("{} · {}", os_version(), system_locale());
        let notepad = open_notepad(&mut checks);

        const TEXT: &str = "Plume écrit ici, avec des accents : à é ç.";
        insert_text(TEXT, true, |_| {});
        sleep(millis(1500));
        let field = focused_text().unwrap_or_default();
        checks.say("a text is written and read back", field.contains(TEXT), &field);
        println!("focused field: {}", describe_focus());
        let before = char_before_cursor();
        checks.say("the character before the cursor", before == Some('.'), before);
        // Without an answer, the command mode copies the selection.
        checks.say("nothing is selected", selected_text().unwrap_or_default().is_empty(), selected_text());

        // Two texts in a row: neither takes the place of the other.
        insert_text(" Un.", true, |_| {});
        insert_text(" Deux.", true, |_| {});
        sleep(millis(1500));
        let field = focused_text().unwrap_or_default();
        checks.say("two texts in a row", field.contains("ç. Un. Deux."), &field);

        let seen: Arc<Mutex<Vec<InputEvent>>> = Arc::default();
        let sink = seen.clone();
        let listener = InputListener::start(
            Hotkey::CtrlWin,
            Box::new(move |event| {
                sink.lock().unwrap().push(event);
                false
            }),
        );
        checks.say("the keyboard is listened to", listener.is_ok(), listener.as_ref().err().map(ToString::to_string));
        sleep(millis(300));
        hold_the_dictation_key(millis(400));
        sleep(millis(400));
        let keys: Vec<InputEvent> = seen.lock().unwrap().iter().copied().filter(|event| matches!(event, InputEvent::Hotkey { .. })).collect();
        let expected = [true, false].map(|down| InputEvent::Hotkey { down, command: false });
        checks.say("Ctrl+Windows is the dictation key", keys == expected, keys);
        drop(listener);

        let apps: Vec<String> = running_apps().into_iter().map(|app| app.id).collect();
        checks.say("the open apps", apps.iter().any(|id| id.contains("notepad")), apps);
        close(notepad);
        checks.0
    }

    pub fn dictate(plume: &str, wav: &str, seconds: &str, model: &str, expected: &str) -> i32 {
        let mut checks = Checks::default();
        let data = std::env::temp_dir().join(format!("plume-e2e-{}", std::process::id()));
        std::fs::create_dir_all(data.join("models")).expect("data folder");
        if model != "download" {
            for file in std::fs::read_dir(model).expect("folder of the model").flatten().filter(|file| file.path().extension().is_some_and(|x| x == "bin")) {
                std::fs::copy(file.path(), data.join("models").join(file.file_name())).expect("copy of the model");
            }
        }
        std::fs::write(data.join("settings.json"), r#"{"engine":"off","polishEngine":"off","autoReview":false,"sounds":false,"duckVolume":false}"#).expect("settings");
        let log = data.join("logs").join("plume.log");
        let logged = |words: &str| std::fs::read_to_string(&log).unwrap_or_default().contains(words);

        // Notepad first: Plume must not take its place.
        let notepad = open_notepad(&mut checks);
        let app = Command::new(plume).arg("--hidden").env("PLUME_DATA_DIR", &data).env("PLUME_FEED_WAV", wav).spawn().expect("Plume did not start");
        let started = Instant::now();
        let mut intruders: Vec<String> = Vec::new();
        let ready = wait_for(Duration::from_secs(600), || {
            let front = front_app().id;
            if !front.contains("notepad") && !intruders.contains(&front) {
                intruders.push(front);
            }
            logged("speech model ready") && logged("listening to the dictation key")
        });
        checks.say("Plume is ready", ready, started.elapsed());
        checks.say("nothing came in front of Notepad meanwhile", intruders.is_empty(), intruders);

        hold_the_dictation_key(Duration::from_secs_f64(seconds.parse().expect("seconds")));
        let released = Instant::now();
        let mut field = String::new();
        let written = wait_for(Duration::from_secs(60), || {
            field = focused_text().unwrap_or_default();
            field.to_lowercase().contains(&expected.to_lowercase())
        });
        checks.say("the dictated text is in Notepad", written, (released.elapsed(), field));
        checks.say("Notepad is still in front", in_notepad(), front_app().id);

        println!("--- log of Plume");
        println!("{}", std::fs::read_to_string(&log).unwrap_or_default());
        close(notepad);
        close(app);
        checks.0
    }
}
