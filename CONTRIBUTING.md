# Contributing

Thank you for helping. A few things make a change easy to accept.

- **Run the tests**: `npm test` runs the Rust workspace and the interface. `cargo clippy --workspace --all-targets
  -- -D warnings` must be clean.
- **Put the code where it belongs.** If it can be decided without a system or a window, it goes in `plume-core`
  with a test. If it talks to the system, it goes behind the interface of `plume-platform`, for every system (an
  honest "not available" is fine). The app crate wires things together.
- **Text rules are per language and measured.** A new rule comes with examples that pass and, when it touches
  French, must leave the existing checks unchanged.
- **The interface follows [docs/design.md](docs/design.md).** Look at it in both themes and at both window sizes
  (`npm --prefix ui run shots` takes the screenshots, `run motion` the animations frame by frame, `run probe` the
  time a click takes to be painted).
- **Say what you verified** in the pull request, and on which system. Windows reports are especially welcome:
  include the report from the Diagnostics page.
- **Never commit real dictations**, names or recordings. Test data is invented.
