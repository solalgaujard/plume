//! Writes a text where the cursor is, the way Plume inserts a dictation:
//!   cargo run -p plume-platform --example insert -- "text" [--no-restore]
//! With a space before the text when what precedes the cursor asks for one.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut text = args.first().cloned().unwrap_or_else(|| "Plume".to_string());
    let keep = !args.iter().any(|a| a == "--no-restore");
    if let Some(previous) = plume_platform::char_before_cursor() {
        if plume_platform::needs_space(previous, &text) {
            text.insert(0, ' ');
        }
    }
    plume_platform::insert_text(&text, keep);
    // The previous clipboard comes back 0.9 s after the paste: stay alive until then.
    std::thread::sleep(std::time::Duration::from_millis(1300));
}
