# Contributing

Thank you for helping. What makes a change easy to accept:

- **It is as small as it can be.** Remove before you add: the size of the code has a ceiling, checked on every change. A comment says what the code cannot, in the present.
- **It is where it belongs.** What can be decided without a system or a window goes in `plume-core`, with a test. What talks
  to the system goes behind the interface of `plume-platform`, for every system.
- **The checks pass**: `npm test`, and `cargo clippy --workspace --all-targets -- -D warnings`.
- **What was seen is said**: on which system, with which app in front. Changes to speech come with figures
  (`plume-cli dictate`, see [docs/benchmarks.md](docs/benchmarks.md)).
- **The interface follows [docs/design.md](docs/design.md)**, in both themes and at both sizes: `npm --prefix ui run shots`
  photographs every page, `run motion` the animations, and `run probe` times the clicks.
- **No real dictation, name or recording is ever committed.** Test data is invented.

Something does not work? In Plume, Diagnostics > Copy the report, and paste it in an issue, with the app you were dictating
into. The report never holds what you said.
