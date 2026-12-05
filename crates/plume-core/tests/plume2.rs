//! What Plume 2 adds or changes on purpose, and the Swift behaviours the port must keep (formats, Unicode, dates).

mod common;

use common::{tallinn, temp_dir};
use plume_core::cleaner;
use plume_core::date::{Calendar, Timestamp};
use plume_core::formats;
use plume_core::guard::{self, Rejection};
use plume_core::history::{HistoryEntry, HistoryJournal, Record};
use plume_core::hotkey::Hotkey;
use plume_core::json::{self, swift_double, JsonStyle};
use plume_core::log::{Cat, Level, Log};
use plume_core::persistence::{DataFolder, Persistence};
use plume_core::settings::{
    Defaults, Engine, InterfaceLanguage, Settings, SettingsStore, Style, TranscriptionModel,
};
use plume_core::spoken_language;
use plume_core::text_rules as tr;
use plume_core::unicode as u;
use plume_core::whisper_state::WhisperState;
use plume_core::{Lang, Os};

// ── English rules, which must not change a French result ─────────────────────────────────────────────────────

#[test]
fn english_fillers_and_cues() {
    assert_eq!(tr::remove_fillers("Uhm, can you come?"), "Can you come?");
    assert_eq!(tr::remove_fillers("I think, um, yes."), "I think, yes.");
    assert_eq!(tr::remove_fillers("C'est des dingueries quoi. Ehm... Bah ça dépend."), "C'est des dingueries quoi. Bah ça dépend.");
    // French words that contain the new filler are left alone (letters around it).
    assert_eq!(tr::remove_fillers("Le muhmm reste"), "Le muhmm reste");
    assert!(tr::needs_ai("send it tomorrow, scratch that, on Monday"));
    assert!(tr::needs_ai("the blue one, or rather the red one"));
    assert!(tr::needs_ai("let me rephrase this"));
    assert!(!tr::needs_ai("See you tomorrow at noon."));
    // "rather" alone is not a cue (no change for a French text quoting it).
    assert!(!tr::needs_ai("Je préfère rather que non."));
}

#[test]
fn english_spoken_commands_and_lists() {
    assert_eq!(tr::apply_spoken_commands("Hi Sam, new line. How are you?"), "Hi Sam,\nHow are you?");
    assert_eq!(tr::apply_spoken_commands("End. New paragraph. Next"), "End.\n\nNext");
    assert_eq!(tr::apply_spoken_commands("Look at new line 12 of the file."), "Look at new line 12 of the file.");
    assert_eq!(
        tr::format_lists("Three things: firstly the photos, secondly the budget and thirdly the follow-up."),
        "Three things :\n1. The photos\n2. The budget\n3. The follow-up"
    );
}

#[test]
fn english_hallucination() {
    assert!(tr::remove_hallucinations("Subtitles by the Amara.org community").is_empty());
    assert_eq!(tr::remove_hallucinations("Subtitles by Alice, thanks."), "Subtitles by Alice, thanks.");
}

#[test]
fn english_guards_and_extract() {
    let ph: Vec<String> = vec![];
    assert_eq!(
        guard::check("Of course! Here it is.", "can you send me the file", &ph, false, false),
        Some(Rejection::ModelReplied("of course".into()))
    );
    assert_eq!(
        guard::check("Hi Sam, see you Thursday. I corrected the punctuation.", "hi sam see you thursday", &ph, true, true),
        Some(Rejection::ModelComment("i corrected".into()))
    );
    // An English phrase the person dictated is not the model's.
    assert_eq!(guard::check("Feel free to call me.", "feel free to call me", &ph, false, false), None);
    assert_eq!(Rejection::TooLong(140).message(Lang::Fr), "texte rallongé (140 %)");
    assert_eq!(Rejection::TooLong(140).message(Lang::En), "text lengthened (140%)");
    assert_eq!(cleaner::extract("Corrected text: “Hi Sam”"), "Hi Sam");
    assert_eq!(cleaner::extract("<texte>Hi Sam</texte> I hope this helps."), "Hi Sam");
}

#[test]
fn prompts_by_language() {
    let vocab = vec!["Claude".to_string(), "GitHub".into()];
    let fr = cleaner::cleanup_prompt(&vocab, Style::Email, false, Lang::Fr);
    assert!(fr.starts_with("Tu es un correcteur de dictée."));
    assert!(fr.contains("Orthographe exacte de ces noms : Claude, GitHub.\nContexte : email."));
    assert!(fr.ends_with("sans rien avant ni après."));
    let en = cleaner::cleanup_prompt(&vocab, Style::Neutral, true, Lang::En);
    assert!(en.starts_with("You are a dictation corrector."));
    assert!(en.contains("Exact spelling of these names: Claude, GitHub.\n\n\nExample\nDictation: yeah so hi Mark"));
    assert_eq!(Lang::for_dictation("fr"), Lang::Fr);
    assert_eq!(Lang::for_dictation("en"), Lang::En);
    assert_eq!(Lang::for_dictation("de"), Lang::En);
    let (system, user) = cleaner::command_prompts("translate into French", Some("Hello"), Lang::En);
    assert!(system.starts_with("You transform a text"));
    assert_eq!(user, "Instruction: translate into French\n\nText:\nHello");
    assert_eq!(cleaner::cleanup_user_message("salut", "Mail", "", Lang::Fr), "Contexte (seulement pour écrire les noms correctement) : Mail\n\nDictée : salut\nTexte corrigé :");
    assert_eq!(cleaner::max_tokens("un deux trois"), 315);
}

// ── Labels ───────────────────────────────────────────────────────────────────────────────────────────────────

#[test]
fn labels_in_both_languages() {
    assert_eq!(Engine::ClaudeCode.short(Lang::Fr), "Claude (abonnement)");
    assert_eq!(Engine::ClaudeCode.short(Lang::En), "Claude (subscription)");
    assert_eq!(WhisperState::Downloading { percent: 42 }.text(Lang::En), "Downloading the transcription model: 42%");
    assert_eq!(spoken_language::label("fr+en", Lang::En), "French and English");
    // A voice in the room in another alphabet is not the dictation.
    assert!(spoken_language::foreign_script("追いかけましょうか", "fr"));
    assert!(spoken_language::foreign_script("Спасибо за просмотр", "fr+en"));
    assert!(!spoken_language::foreign_script("Ça dépend, c'est déjà très propre. Über, naïve, cœur.", "fr+en+de"));
    assert!(!spoken_language::foreign_script("Le mot 東京 au milieu d'une phrase en français", "fr"));
    assert!(!spoken_language::foreign_script("追いかけましょうか", "auto"));
    assert!(!spoken_language::foreign_script("... 12", "fr"));
    assert_eq!(formats::count(113_707, Lang::En), "113,707");
    assert_eq!(formats::compact(1_240_000, Lang::En), "1.2\u{a0}million");
    assert_eq!(formats::plural(0, "dictation", "dictations", Lang::En), "0\u{a0}dictations");
    assert_eq!(formats::latency(0.74, Lang::En), "0.7\u{a0}s");
    let cal = tallinn();
    let now = cal.date(2026, 12, 3, 4, 30);
    assert_eq!(formats::day_title(cal.date(2026, 11, 30, 12, 0), now, &cal, Lang::En), "Monday, November 30");
    assert_eq!(formats::day_title(cal.date(2025, 12, 24, 12, 0), now, &cal, Lang::En), "Wednesday, December 24, 2025");
    assert_eq!(formats::moment(cal.date(2026, 11, 12, 9, 15), now, &cal, Lang::En), "on November 12 at 09:15");
    assert_eq!(InterfaceLanguage::System.resolve("fr-FR"), Lang::Fr);
    assert_eq!(InterfaceLanguage::System.resolve("en-US"), Lang::En);
    assert_eq!(InterfaceLanguage::Fr.resolve("en-US"), Lang::Fr);
}

// ── Systems ──────────────────────────────────────────────────────────────────────────────────────────────────

#[test]
fn hotkeys_per_system() {
    assert_eq!(Hotkey::default_for(Os::MacOS), Hotkey::Fn);
    assert_eq!(Hotkey::default_for(Os::Windows), Hotkey::CtrlWin);
    assert_eq!(Hotkey::available(Os::Windows), &[Hotkey::CtrlWin, Hotkey::RightControl]);
    assert_eq!(Hotkey::Fn.command_modifier_label(Os::MacOS, Lang::Fr), "Ctrl");
    assert_eq!(Hotkey::RightControl.command_modifier_label(Os::MacOS, Lang::Fr), "Option");
    assert_eq!(Hotkey::CtrlWin.command_modifier_label(Os::Windows, Lang::Fr), "Maj");
    assert_eq!(Hotkey::CtrlWin.command_modifier_label(Os::Windows, Lang::En), "Shift");
    assert_eq!(Hotkey::CtrlWin.raw(), "ctrlWin");
    // A Windows key read on a Mac (copied folder) stays readable.
    let s = Settings::decode(br#"{"hotkey":"ctrlWin"}"#, Os::MacOS).unwrap();
    assert_eq!(s.hotkey, Hotkey::CtrlWin);
    let s = Settings::decode(br#"{"hotkey":"nope"}"#, Os::Windows).unwrap();
    assert_eq!(s.hotkey, Hotkey::CtrlWin);
}

#[test]
fn app_rules_per_system() {
    let mac = Defaults::app_rules(Os::MacOS);
    assert_eq!(mac.len(), 19);
    assert_eq!(mac[0].bundle_id, "com.microsoft.VSCode");
    let win = Defaults::app_rules(Os::Windows);
    assert!(win.iter().any(|r| r.bundle_id == "code.exe" && r.style == Style::Code));
    assert!(win.iter().all(|r| r.bundle_id == r.bundle_id.to_lowercase() && r.bundle_id.ends_with(".exe")));
    assert!(Defaults::browsers(Os::Windows).contains(&"msedge.exe"));
    assert_eq!(Settings::defaults_for(Os::Windows).app_rules.len(), win.len());
    // The JSON key stays `bundleID`.
    let v = win[0].to_json();
    assert_eq!(v["bundleID"], "code.exe");
}

// ── Settings: new keys, neutral defaults, lossless round trip ───────────────────────────────────────────────

#[test]
fn new_settings_keys() {
    let d = Settings::defaults_for(Os::MacOS);
    assert_eq!(d.transcription_model, TranscriptionModel::Auto);
    assert_eq!(d.interface_language, InterfaceLanguage::System);
    let s = Settings::decode(br#"{"transcriptionModel":"small","interfaceLanguage":"en"}"#, Os::MacOS).unwrap();
    assert_eq!(s.transcription_model, TranscriptionModel::Small);
    assert_eq!(s.interface_language, InterfaceLanguage::En);
    let s = Settings::decode(br#"{"transcriptionModel":"huge","interfaceLanguage":42}"#, Os::MacOS).unwrap();
    assert_eq!(s.transcription_model, TranscriptionModel::Auto);
    assert_eq!(s.interface_language, InterfaceLanguage::System);
    let json = d.to_json_string();
    assert!(json.contains("\"transcriptionModel\" : \"auto\""));
    assert!(json.contains("\"interfaceLanguage\" : \"system\""));
    assert_eq!(TranscriptionModel::from_raw("medium"), Some(TranscriptionModel::Medium));
    assert_eq!(TranscriptionModel::from_raw("large-v3-turbo"), None);
}

#[test]
fn neutral_defaults_and_seeding() {
    assert_eq!(Defaults::VERSION, 1);
    let vocab = Defaults::vocabulary();
    assert!(vocab.contains(&"Claude Code".to_string()) && vocab.len() == 10);
    assert_eq!(tr::apply_fixes("ouvre cloud code", &Defaults::fixes()), "ouvre Claude Code");
    // An old file without `seededDefaults` gets the defaults appended, without touching what is there.
    let dir = temp_dir("plume-settings");
    std::fs::write(dir.join(DataFolder::SETTINGS), br#"{"vocabulary":["Zorglub"],"fixes":[]}"#).unwrap();
    let store = SettingsStore::open(&dir, Os::MacOS, Persistence::read_only());
    let s = store.settings();
    assert_eq!(s.vocabulary[0], "Zorglub");
    assert_eq!(s.vocabulary.len(), 11);
    assert_eq!(s.fixes.len(), 5);
    assert_eq!(s.seeded_defaults, 1);
    // The Mac app's file (seededDefaults 2) is not seeded again.
    std::fs::write(dir.join(DataFolder::SETTINGS), br#"{"vocabulary":["Zorglub"],"fixes":[],"seededDefaults":2}"#).unwrap();
    let store = SettingsStore::open(&dir, Os::MacOS, Persistence::read_only());
    assert_eq!(store.settings().vocabulary, vec!["Zorglub".to_string()]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn settings_file_written_as_swift_writes_it() {
    // Layout of JSONEncoder with [.prettyPrinted, .sortedKeys]: " : ", two spaces, "\/", empty containers.
    let file = "{\n  \"aiForStyle\" : {\n    \"code\" : false\n  },\n  \"appRules\" : [\n\n  ],\n  \"appearance\" : \"dark\",\n  \"autoLearn\" : true,\n  \"autoReview\" : false,\n  \"duckVolume\" : true,\n  \"engine\" : \"local\",\n  \"fixes\" : [\n    {\n      \"from\" : \"a\",\n      \"id\" : \"6F2A7C1E-0B1D-4C55-9C0A-1B2C3D4E5F60\",\n      \"learned\" : true,\n      \"source\" : \"revue\",\n      \"to\" : \"B\"\n    }\n  ],\n  \"hotkey\" : \"rightOption\",\n  \"idlePill\" : true,\n  \"interfaceLanguage\" : \"system\",\n  \"keepClipboard\" : true,\n  \"language\" : \"fr+en\",\n  \"localModel\" : \"local\",\n  \"localURL\" : \"http:\\/\\/127.0.0.1:8179\\/v1\\/chat\\/completions\",\n  \"microphoneUID\" : \"BuiltIn\",\n  \"polishEngine\" : \"claude\",\n  \"polishForStyle\" : {\n\n  },\n  \"seededDefaults\" : 2,\n  \"smartSpacing\" : true,\n  \"snippets\" : [\n\n  ],\n  \"sounds\" : false,\n  \"spokenCommands\" : true,\n  \"transcriptionModel\" : \"auto\",\n  \"vocabulary\" : [\n    \"Zorglub\"\n  ]\n}";
    let s = Settings::decode(file.as_bytes(), Os::MacOS).unwrap();
    assert_eq!(s.to_json_string(), file);
}

#[test]
fn history_line_written_as_swift_writes_it() {
    // A line written by the Swift app (sorted keys, unescaped slashes, Swift number format).
    let line = r#"{"app":"Code","command":false,"date":"2026-12-03T01:29:43Z","engine":"Claude (abonnement)","ia":"appliquée","id":"6F2A7C1E-0B1D-4C55-9C0A-1B2C3D4E5F60","latency":0.6621450185775757,"raw":"voir https://a.b/c","seconds":1,"sid":"a1b2c3","style":"code","text":"Voir https://a.b/c.\n\"ok\""}"#;
    let e = HistoryEntry::from_json(&serde_json::from_str(line).unwrap()).unwrap();
    let back = HistoryJournal::line(&Record::Entry(e));
    assert_eq!(String::from_utf8(back).unwrap(), format!("{line}\n"));
    // Windows line endings: the journal still reads.
    let crlf = format!("{line}\r\n{line}\r\n");
    let r = HistoryJournal::replay(crlf.as_bytes());
    assert_eq!((r.entries.len(), r.skipped, r.dead), (1, 0, 1));
}

#[test]
fn swift_number_and_uuid_formats() {
    assert_eq!(swift_double(1.0), "1");
    assert_eq!(swift_double(0.1), "0.1");
    assert_eq!(swift_double(1e-5), "1e-05");
    assert_eq!(swift_double(0.0001), "0.0001");
    assert_eq!(swift_double(9_007_199_254_740_992.0), "9007199254740992");
    assert_eq!(swift_double(9.5e15), "9.5e+15");
    assert_eq!(swift_double(1.2345678901234568e17), "1.2345678901234568e+17");
    assert_eq!(swift_double(350609.62749999977), "350609.62749999977");
    assert_eq!(swift_double(f64::from(0.816_719_05_f32)), "0.8167190551757812"); // exact tie: even digit, as Swift
    assert_eq!(swift_double(-2.5), "-2.5");
    assert_eq!(swift_double(100.0), "100");
    assert!(json::parse_uuid("6f2a7c1e-0b1d-4c55-9c0a-1b2c3d4e5f60").is_some());
    assert!(json::parse_uuid("6F2A7C1E0B1D4C559C0A1B2C3D4E5F60").is_none());
    let id = json::parse_uuid("6f2a7c1e-0b1d-4c55-9c0a-1b2c3d4e5f60").unwrap();
    assert_eq!(json::uuid_string(&id), "6F2A7C1E-0B1D-4C55-9C0A-1B2C3D4E5F60");
    let v = serde_json::json!({"a": [], "b": {"c": "x/y"}});
    assert_eq!(json::to_string(&v, JsonStyle::PRETTY), "{\n  \"a\" : [\n\n  ],\n  \"b\" : {\n    \"c\" : \"x\\/y\"\n  }\n}");
}

#[test]
fn dates_like_foundation() {
    let p = |s: &str| Timestamp::parse_iso8601(s).map(|t| t.0);
    assert_eq!(p("2026-12-03T01:29:43Z"), Some(1796261383.0));
    assert_eq!(p("2026-12-03T01:29:43.5Z"), Some(1796261383.5));
    assert_eq!(p("2026-12-03T03:29:43+02:00"), Some(1796261383.0));
    assert_eq!(p("2026-12-03T03:29:43+0200"), Some(1796261383.0));
    assert_eq!(p("2026-02-30T01:29:43Z"), Some(1772414983.0));
    assert_eq!(p("2026-12-03t01:29:43z"), None);
    assert_eq!(p("2026-12-03T01:29:43"), None);
    assert_eq!(p("2026-13-01T00:00:00Z"), None);
    assert_eq!(Timestamp(1.9).to_iso8601(), "1970-01-01T00:00:01Z");
    assert_eq!(Timestamp(-1.5).to_iso8601(), "1969-12-31T23:59:58Z");
    assert_eq!(Timestamp::parse_iso8601_millis("2026-10-18T09:00:01Z"), None);
    assert_eq!(Timestamp::parse_iso8601_millis("2026-10-18T09:00:01.000Z").map(|t| t.0), Some(1792314001.0));
    // The calendar is the app's, never the machine's.
    let cal = tallinn();
    assert_eq!(formats::time(Timestamp(1796261383.0), &cal), "03:29");
    assert_eq!(formats::time(Timestamp(1796261383.0), &Calendar::utc()), "01:29");
    // Daylight saving time: 2026-10-25 04:00 local is after the change (UTC+2).
    let t = cal.date(2026, 10, 25, 4, 0);
    assert_eq!(t.to_iso8601(), "2026-10-25T02:00:00Z");
    assert_eq!(cal.start_of_day(t).to_iso8601(), "2026-10-24T21:00:00Z");
}

#[test]
fn unicode_like_swift() {
    assert_eq!(u::lowercased("ΟΔΟΣ"), "οδοσ"); // no final sigma, as Swift
    assert_eq!(u::uppercased("ß"), "SS");
    assert_eq!(u::fold_diacritics("Straße ÆØÅ œ ł"), "Straße ÆØA œ ł");
    assert_eq!(u::fold_case_diacritics("Straße ÆØÅ ﬁ"), "strasse æøa fi");
    assert_eq!(u::fold_diacritics("e\u{301}te\u{301}"), "ete");
    assert_eq!(u::count("e\u{301}t🇫🇷"), 3);
    assert!(u::is_uppercase("É") && !u::is_uppercase("é") && !u::is_uppercase("1"));
    // Swift crashes here (a two-character upper case); the port writes "SS".
    assert_eq!(tr::capitalize_sentences("ßa"), "SSa");
}

#[test]
fn log_and_persistence() {
    let dir = temp_dir("plume-log");
    let log = Log::new(&dir);
    log.info(Cat::App, "Dictation transcribed", &[("sid", "abc".into()), ("audio_s", "4".into())]);
    log.error(Cat::Ai, "Model call failed", &[]);
    let recent = log.recent(&[Level::Error], None, 10);
    assert_eq!(recent.len(), 1);
    assert_eq!(recent[0].msg, "Model call failed");
    assert!(recent[0].at.starts_with("plume2.rs:"));
    assert_eq!(log.recent_lines().len(), 2);
    log.set_silenced(true);
    log.info(Cat::App, "hidden", &[]);
    assert_eq!(log.recent_lines().len(), 2);
    // A write failure is logged, not swallowed.
    let p = Persistence::new(log.clone());
    log.set_silenced(false);
    assert!(!p.write(b"x", &dir.join("missing").join("x.json")));
    assert_eq!(log.recent(&[Level::Error], None, 10)[0].msg, "Write failed");
    assert!(p.append(b"a", &dir.join("j.jsonl")) && p.append(b"b", &dir.join("j.jsonl")));
    assert_eq!(std::fs::read(dir.join("j.jsonl")).unwrap(), b"ab");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stats_seed_reads_english_engine_log() {
    let line = |ts: &str, msg: &str, ctx: &str| format!(r#"{{"ts":"{ts}","level":"info","cat":"app","msg":"{msg}","at":"x","ctx":{{{ctx}}}}}"#);
    let log = vec![
        line("2026-10-18T09:00:00.000Z", "Dictation transcribed", r#""sid":"a","audio_s":"40""#),
        line("2026-10-18T09:00:01.000Z", "Text inserted", r#""sid":"a","car":"600""#),
    ];
    let st = plume_core::stats::LifetimeStats::seed(&[], &log);
    assert_eq!((st.dictations, st.words, st.seconds), (1, 100, 40.0));
}
