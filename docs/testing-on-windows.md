# Testing Plume on Windows

The Windows version compiles, its logic is the same tested code as on macOS, and its system layer is exercised
against Notepad by the continuous integration. What it still needs is people using it. Ten minutes are enough.

## Install

Run `Plume_<version>_x64-setup.exe`. SmartScreen warns about an unknown publisher: "More info", then "Run anyway".
On first launch Plume downloads its speech model (about 190 MB on a machine without a supported GPU).

## Try

1. Open Notepad and click in the text. Hold **Ctrl+Windows**, say a sentence, release. The sentence should appear
   within a couple of seconds.
2. Double-tap **Ctrl+Windows**, speak, tap once to finish (hands-free).
3. Dictate into the apps you really use: a browser field, Word, Outlook, Slack, VS Code, a terminal.
4. Press **Alt+Shift+V**: the last dictation is pasted again.
5. Click the small pill at the bottom of the screen: it should start a hands-free dictation without taking the
   focus away from the app you are in.

## Report

In Plume, open **Diagnostics** and click **Copy report**, then paste it in an issue together with:

- what you did and what happened instead of what you expected;
- the app you were dictating into;
- your keyboard layout (the dictation key is two modifiers held together; on some layouts another program may
  already use them).

The report holds versions, timings and error messages, never the text of a dictation. Plume's files are in
`%APPDATA%\Plume` (settings, history, models) and `%LOCALAPPDATA%\Plume\logs` (the log).

## Things we expect might go wrong

- The Start menu opening when the dictation key is released.
- Text pasted as a different shortcut if a modifier is still held when the text arrives.
- Apps running as administrator: Windows does not let a normal app paste into them.
- A slow first transcription on machines without a supported GPU. Settings > Transcription model shows the speed
  measured on your machine.

## From source

With Rust, Node.js 22, CMake, the Visual Studio C++ build tools and LLVM installed:

```
npm install && npm run setup
cargo test --workspace --release
cargo run --release -p plume-platform --example winprobe
```

`winprobe` opens Notepad, inserts a text the way Plume does, reads it back through UI Automation and presses the
dictation key by script; it prints one PASS or FAIL line per check.
