# Contributing

Thank you for helping. What makes a change easy to accept:

- **It is as small as it can be.** Remove before you add: the size of the code has a ceiling, checked on every change (a
  good reason raises it, translations do not count). A comment says what the code cannot, in the present.
- **It is where it belongs.** What can be decided without a system or a window goes in `plume-core`, with a test. What talks
  to the system goes behind the interface of `plume-platform`, for every system.
- **The checks pass**: `npm test`, and `cargo clippy --workspace --all-targets -- -D warnings`.
- **What was seen is said**: on which system, with which app in front. Changes to speech come with figures
  (`plume-cli dictate`, see [docs/benchmarks.md](docs/benchmarks.md)).
- **The interface follows [docs/design.md](docs/design.md)**, in both themes and at both sizes: `npm --prefix ui run shots`
  photographs every page, `run motion` the animations, and `run probe` times the clicks.
- **No real dictation, name or recording is ever committed.** Test data is invented.

To see what Plume sees of the app in front: `cargo run -p plume-platform --example probe -- 20` (it prints lengths, never a
text), and `PLUME_TRACE_INPUT=1` logs the kind of every event it hears, never which key. `scripts/e2e-mac/dictate.sh` dictates in a real app.

The interface is in French and in English, and so are the messages of the Rust code (`Lang::pick`). Open an issue before
starting a third language: it touches both.

Something does not work? In Plume, Diagnostics > Copy the report, and paste it in an issue, with the app you were dictating
into. The report never holds what you said.
