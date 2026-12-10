# Plume

Voice dictation everywhere you type, on macOS and Windows. Hold a key, speak, release: the text is written where
your cursor is. Transcription runs on your computer.

*[Lisez-moi en français](README.fr.md)*

![Plume's home page](docs/images/home-light.png)

## What it does

- **Dictates into any app.** Hold the dictation key (Fn on a Mac, Ctrl+Windows on a PC), speak, release. Double-tap
  for hands-free.
- **Runs locally.** Speech is transcribed by [whisper.cpp](https://github.com/ggml-org/whisper.cpp) on your machine.
  No account, no server, no audio leaving the computer.
- **Stays fast on long dictations.** Audio is cut at silences and transcribed while you speak; when you stop, only
  the last few seconds are left to process.
- **Cleans up what you said.** Local rules remove hesitations and apply your dictionary, spoken commands ("new
  line") and voice shortcuts. Optionally an AI model fixes punctuation and self-corrections, or rewrites in a more
  professional tone, per kind of app (code, chat, email). Guards refuse any AI output that no longer says what
  you said, and fall back to the rules.
- **Learns your words.** Correct a misspelled name right after dictating and Plume adds it to its dictionary. A
  daily review can propose more.
- **Never loses a dictation.** The audio is saved while you speak; a failed or cancelled dictation can be
  transcribed again from the menu.

![The pill in each of its states](docs/images/pill-states.png)

## Install

Download the installer for your system from the [Releases](../../releases) page.

**macOS** (13 or later, Apple Silicon or Intel). Open the `.dmg` and drag Plume to Applications. The app is not
notarised by Apple: the first time, right-click it and choose Open. Plume asks for two permissions: the microphone,
and Accessibility (to hear the dictation key and paste the text).

**Windows** (10 or 11, a processor with AVX2: Intel since 2013, AMD since 2015). Run the `.exe`. Windows SmartScreen warns about an unknown publisher: choose "More info",
then "Run anyway".

On first launch Plume downloads its speech model (60 to 574 MB depending on the machine, once). A download that is
cut resumes where it stopped, and Plume keeps trying by itself until it has its model. Once a model is on the
machine, dictation never waits for the network.

## Use

| | macOS | Windows |
|---|---|---|
| Dictate | Hold **Fn**, release to insert | Hold **Ctrl+Windows**, release to insert |
| Hands-free | Double-tap the key, or key + Space; tap once to finish | same |
| Command mode (transform the selection, or write a text from an instruction) | Key + **Ctrl** | Key + **Shift** |
| Cancel | **Esc** | **Esc** |
| Paste the last dictation again | **Ctrl+Cmd+V** | **Alt+Shift+V** |

The dictation key can be changed in Settings. A small pill at the bottom of the screen shows what Plume is doing;
it can be clicked to dictate hands-free, to finish or to cancel.

## Privacy

Audio and transcription never leave your computer. The optional AI clean-up sends the *text* of a dictation to the
engine you choose:

| Engine | Where the text goes |
|---|---|
| Rules only | nowhere |
| Claude through Claude Code | Anthropic, through the [Claude Code](https://claude.com/claude-code) CLI and your subscription |
| Claude through an API key | Anthropic, with your key (stored in the system keychain) |
| Local model | a server on your machine (Ollama, LM Studio, llama-server) |

Plume's log records lengths and timings, never the text of a dictation.

## Speed

Plume measures the machine at start-up and adapts: number of threads, a shorter Whisper window on slower machines,
and with the "Automatic" setting a lighter model when the large one would make you wait more than 2.5 seconds.
A model left unused goes cold on a machine short of memory: Plume wakes it when you start a dictation, while you
speak.
Measurements and method: [docs/benchmarks.md](docs/benchmarks.md). In short, on an Apple M4 Pro a six-second
dictation is transcribed in about half a second; on a processor alone the large model needs about two seconds and
makes half as many mistakes as the medium one.

## Status

Plume 2 is a rewrite of a Mac-only app in daily use since October 2026. Read this before relying on it.

| | macOS | Windows |
|---|---|---|
| Logic (rules, guards, learning, history): ported from the Mac app, 250 checks, compared against it on real data | tested | same code, tested on every change on a Windows machine (Windows Server 2025, the base of Windows 11 24H2) |
| Transcription | same texts as the Mac app on 12 of 14 test dictations | real speech transcribed on every change, faster than it was spoken |
| Keyboard hook, paste, reading the field | tested | tested on every change against Notepad |
| A whole dictation in the real app (key, audio, text inserted, focus left alone) | tested with a scripted key and an audio file | tested the same way on every change |
| First launch on a machine that never had Plume: the installer, the model downloaded by the app, then a dictation | first launch tested by hand, with the network cut and coming back; the disk image is not run by a test | the installer is run on every change, and the installed app downloads its model and dictates |
| Real microphone, real voice, daily use | used daily by its author | **not yet used by a person** |
| GPU acceleration | Metal | a separate installer (Vulkan). Run on every change on a software Vulkan device: it installs, computes through Vulkan and writes the right text. **Never run on a real graphics card** |

If you try Plume on Windows, the Diagnostics page has a "Copy report" button: an issue with that report is the most
useful thing you can send.

## Build from source

You need [Rust](https://rustup.rs), [Node.js](https://nodejs.org) 22 or later, and CMake. On Windows also the
Visual Studio C++ build tools and LLVM (for `bindgen`), and these variables set before building. Without the
first two, whisper.cpp is compiled without optimisation and transcription is fifty times slower; the others fix
the processor instructions it uses.

```
set CMAKE_C_FLAGS_RELEASE=-MT -O2 -Ob2 -DNDEBUG
set CMAKE_CXX_FLAGS_RELEASE=-MT -O2 -Ob2 -DNDEBUG
set GGML_NATIVE=OFF & set GGML_AVX=ON & set GGML_AVX2=ON & set GGML_FMA=ON & set GGML_F16C=ON
```

```sh
npm install && npm run setup     # Tauri CLI and the interface's dependencies
npm run dev                      # run Plume with live reload of the interface
npm run build                    # build the installer for this system
npm test                         # every test: Rust workspace and interface
```

Useful when working on the engine, without any window:

```sh
cargo run --release -p plume-engine --bin plume-cli -- transcribe speech.wav --model ggml-base-q5_1.bin --lang en
cargo run --release -p plume-engine --bin plume-cli -- dictate speech.wav --model … --vad …   # a whole dictation as the app runs it (cut at silences, chained)
cargo run --release -p plume-engine --bin plume-cli -- bench folder-of-wav --model … --json out.json
cargo run --release -p plume-engine --bin plume-cli -- wake speech.wav --model … --vad …   # what waking the model costs, and that it changes no text
cargo run --release -p plume-engine --bin plume-cli -- fetch small models/     # download a model as the app does
cargo run -p plume-platform --example probe -- 5      # what the platform layer sees on this machine
```

Environment variables for testing: `PLUME_DATA_DIR` (keep all data in one folder; such a copy runs beside an
installed Plume), `PLUME_FEED_WAV` (a WAV file takes the place of the microphone), `PLUME_PAGE` (open the window on a
page), `PLUME_PILL_LIFT` (raise the pill), `PLUME_WAKE_AFTER` (seconds without a dictation after which the model is
woken when one starts; 0 wakes it every time). `PLUME_MODEL_MIRROR` replaces `https://huggingface.co` as the place the
models are downloaded from, for networks that cannot reach it (the files are verified by checksum either way).

## How it is built

One code base. The compiler keeps the direction of the dependencies: each crate only knows the ones below it.

| Crate | What it holds |
|---|---|
| `crates/plume-core` | Everything that can be decided without a system or a window: text rules, guards on AI output, learning from edits, the dictation-key state machine, chunking at silences, settings, the append-only history. Pure and tested. |
| `crates/plume-engine` | From microphone to text: audio capture, whisper.cpp, the chunked pipeline, AI clean-up and its three engines, model downloads, safety recordings. Has a command-line bench. |
| `crates/plume-platform` | What Plume needs from the system, one small interface with an adapter per system: the dictation key, text insertion, the app and field in front, permissions. |
| `src-tauri` | The app: windows, pill, menu bar, and the commands the interface calls. |
| `ui` | The interface (React, TypeScript, hand-written CSS), served to both windows. Its contract with the app is one file, `ui/src/backend/contract.ts`, with a mock engine for working in a browser. |

On macOS the sidebar and the pill sit on the system's glass (Liquid Glass on macOS 26, vibrancy before); on Windows
they paint their own surfaces. The design direction and what it borrows from which apps is written down in
[docs/design.md](docs/design.md).

## Credits

Speech recognition by [whisper.cpp](https://github.com/ggml-org/whisper.cpp) and OpenAI's Whisper models; voice
detection by Silero VAD; the app shell is [Tauri](https://tauri.app); the wordmark is set in Bodoni Moda (SIL Open
Font License). Plume started as a free, local take on Wispr Flow.

## License

[MIT](LICENSE).
