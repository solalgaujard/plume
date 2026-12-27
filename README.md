# Plume

Voice dictation everywhere you type, on macOS and Windows. Hold a key, speak, release: the text is where your cursor is, a
fifth of a second later on a recent Mac. Everything runs on your computer. Free, open source, no account.

*[Lisez-moi en français](README.fr.md)*

![The pill of Plume, with the words as they are spoken](docs/images/live-words.png)

## Install

**macOS** 13 or later. In Terminal:

```sh
curl -fsSL https://raw.githubusercontent.com/solalgaujard/plume/main/install.sh | sh
```

**Windows** 10 or 11. In PowerShell:

```powershell
irm https://raw.githubusercontent.com/solalgaujard/plume/main/install.ps1 | iex
```

Plume then downloads its speech model, once (490 MB), and asks a Mac for two permissions: the microphone, and Accessibility,
to hear the dictation key and to paste the text. It updates itself. The same commands install over an older version.

There are installers on the [Releases](../../releases/latest) page too. Plume is signed, but not by Apple or Microsoft, whose
certificates are paid for: a Mac then opens it from System Settings > Privacy & Security > Open Anyway, and Windows from
"More info" > "Run anyway". The commands above avoid that.

## What it does

- **Writes in any app.** Hold Fn on a Mac, Ctrl+Windows on a PC. Double-tap to keep your hands free.
- **Shows the words while you speak**, so you know it hears you.
- **Understands 25 European languages by itself**, French, English, German, Spanish and Italian among them, and never
  translates one into another. 75 other languages can be chosen in the settings.
- **Spells your names.** A word it is unsure of, and that sounds like a name of your dictionary, is written as you write it.
  Correct a name by hand after a dictation: Plume learns it.
- **Cleans up what you said.** Hesitations go, "new line" makes a new line, your voice shortcuts become whole texts. If you
  like, an AI takes care of "tomorrow, no sorry, Monday", or writes in a more professional tone in your emails.
- **Follows spoken orders.** Select a text, hold the key with Ctrl (Shift on Windows), and say "translate this".
- **Transcribes any audio or video file.** Drop a voice message, a meeting or a video on the window.
- **Never loses a dictation.** The audio is on the disk while you speak. If the machine stops in the middle, the text is there
  at the next start.

![The home page of Plume](docs/images/home-light.png)

| | macOS | Windows |
|---|---|---|
| Dictate | hold **Fn** | hold **Ctrl+Windows** |
| Hands-free | double-tap, then tap once to finish | same |
| Give an order | the key + **Ctrl** | the key + **Shift** |
| Cancel | **Esc** | **Esc** |
| Paste the last dictation again | **Ctrl+Cmd+V** | **Alt+Shift+V** |

## How fast, how right

On an Apple M4 Pro, five seconds of speech take a tenth of a second. On the two cores of a cloud machine running Windows,
without a graphics card, twelve seconds take a bit more than two.

On 300 French sentences read by many people (7,633 words), Plume gets 5.5 % of the words wrong, against 6.3 % for Whisper
large-v3-turbo, in a sixth of the time. The method and the other languages are in [docs/benchmarks.md](docs/benchmarks.md).

The model is in memory only around a dictation: Plume takes some 200 MB the rest of the time.

## Privacy

The audio never leaves your computer. The text does not either, unless you turn on the AI clean-up and choose Claude, by your
[Claude Code](https://claude.com/claude-code) subscription or an API key; a model on your own machine (Ollama, LM Studio)
does it too. Plume goes on the network to download its model, and once a day to ask GitHub for a new version. Its log holds
times and lengths, never what you say.

## Build it

You need [Rust](https://rustup.rs), [Node.js](https://nodejs.org) 22 and CMake; on Windows, the C++ build tools of Visual
Studio.

```sh
git clone --recurse-submodules https://github.com/solalgaujard/plume && cd plume
npm install && npm run setup
npm run dev                       # Plume, with live reload of the interface
npm run build                     # the installer for this system
npm test                          # every test
```

On a Mac, sign what you build with an identity of your own, or macOS asks for the permissions again at every build:
`scripts/local-signing.sh target/release/bundle/macos/Plume.app`.

| Folder | What it holds |
|---|---|
| `crates/plume-core` | what can be decided without a microphone, a system or a window: the rules, the names, the guards on the AI, the dictation key, the history |
| `crates/plume-speech` | speech recognition: [whisper.cpp](https://github.com/ggml-org/whisper.cpp) behind a small safe interface |
| `crates/plume-engine` | from the microphone to the text, without a window. `plume-cli` runs it from a terminal |
| `crates/plume-platform` | what Plume needs from macOS and from Windows |
| `src-tauri` | the app: the window, the pill, the menu bar |
| `ui` | the interface. `npm --prefix ui run dev` shows it in a browser, with a pretend app behind |

For tests: `PLUME_DATA_DIR` keeps all the data in one folder, and such a Plume runs beside the installed one;
`PLUME_FEED_WAV` puts a WAV file in place of the microphone. See [CONTRIBUTING.md](CONTRIBUTING.md) and, for the look of
things, [docs/design.md](docs/design.md).

## Thanks

Plume listens with Parakeet Ultra by [Moondream](https://moondream.ai), made from
[parakeet-tdt-0.6b-v3](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3) by NVIDIA and converted by LaToucheCarre
([CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)), and with [Whisper](https://github.com/openai/whisper) by OpenAI
and [Silero VAD](https://github.com/snakers4/silero-vad) for the other languages. whisper.cpp runs them all.
[Tauri](https://tauri.app) holds the app together. The wordmark is set in Bodoni Moda (SIL Open Font License).

[MIT](LICENSE).
