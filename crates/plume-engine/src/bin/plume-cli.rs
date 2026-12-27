//! The engine without any window, for measuring and for the continuous integration.
//!
//!   plume-cli fetch <folder> [language]        downloads the model of a language, as the app does
//!   plume-cli dictate <folder> <file.wav>…     whole dictations as the app runs them, with the models of the folder
//!       --language ja        the spoken language (European ones are recognised by themselves)
//!       --vocabulary "a, b"  the names of the dictionary
//!       --json               one line per file: file, audio (seconds), wait (seconds), text
//!   plume-cli listen <seconds>                 opens the microphone and says how much sound it lost

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use plume_core::Lang;
use plume_core::settings::{Engine, Settings, Style, AUTO};
use plume_engine::audio::{load_wav_16k, Recorder};
use plume_engine::cleanup::LlmSource;
use plume_engine::llm::Llm;
use plume_engine::models::{Model, ModelStore};
use plume_engine::session::{DictationContext, DictationSession, Services};
use plume_engine::transcriber::Transcriber;

/// No AI behind the command line.
struct NoLlm;

impl LlmSource for NoLlm {
    fn llm(&self, _: Engine, _: &Settings) -> Option<Arc<dyn Llm>> {
        None
    }
}

/// Writes the engine's log on stderr.
struct Stderr;

impl log::Log for Stderr {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.target().starts_with("plume")
    }
    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            eprintln!("{}", record.args());
        }
    }
    fn flush(&self) {}
}

type Outcome = Result<(), Box<dyn std::error::Error>>;

fn main() -> Outcome {
    let _ = log::set_logger(&Stderr);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let option = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["fetch", folder] => fetch(folder, AUTO),
        ["fetch", folder, language] => fetch(folder, language),
        ["listen", seconds] => listen(seconds.parse()?),
        ["dictate", folder, ..] => {
            if std::env::var_os("PLUME_LOG").is_some() {
                log::set_max_level(log::LevelFilter::Debug);
            }
            let files: Vec<&String> = args[2..].iter().filter(|a| a.ends_with(".wav")).collect();
            let vocabulary = option("--vocabulary").unwrap_or_default().split(',').map(|w| w.trim().to_string()).filter(|w| !w.is_empty()).collect();
            dictate(folder, &files, option("--language").unwrap_or(AUTO.into()), vocabulary, args.iter().any(|a| a == "--json"))
        }
        _ => Err("usage: plume-cli fetch | dictate | listen (see the top of plume-cli.rs)".into()),
    }
}

fn fetch(folder: &str, language: &str) -> Outcome {
    let store = ModelStore::new(folder);
    let mut shown = 0;
    store.ensure(Model::for_language(language).files(), |done| {
        let tenth = (done * 10.0) as i64;
        if tenth != shown {
            shown = tenth;
            eprintln!("{tenth}0 %");
        }
    })?;
    Ok(())
}

fn listen(seconds: f64) -> Outcome {
    let asked = Instant::now();
    let recorder = Recorder::open(None);
    let first = Arc::new(std::sync::OnceLock::new());
    let (heard, samples) = (first.clone(), Arc::new(std::sync::atomic::AtomicUsize::new(0)));
    let count = samples.clone();
    recorder.deliver(
        move |block| {
            let _ = heard.set(asked.elapsed());
            count.fetch_add(block.len(), std::sync::atomic::Ordering::Relaxed);
        },
        |_| {},
    )?;
    std::thread::sleep(Duration::from_secs_f64(seconds));
    let lost = recorder.stop();
    println!(
        "first sound after {:.3}s, {:.2}s of sound, {lost:.3}s lost",
        first.get().copied().unwrap_or_default().as_secs_f64(),
        samples.load(std::sync::atomic::Ordering::Relaxed) as f64 / plume_speech::SAMPLE_RATE as f64,
    );
    Ok(())
}

fn dictate(folder: &str, files: &[&String], language: String, vocabulary: Vec<String>, json: bool) -> Outcome {
    let model = Model::for_language(&language);
    let transcriber = Arc::new(Transcriber::default());
    transcriber.use_model(ModelStore::new(folder).installed(model).ok_or("no model in this folder: plume-cli fetch")?);
    transcriber.prepare();
    // The local rules only: they give the same text every time.
    let settings = Arc::new(Settings { engine: Engine::Off, polish_engine: Engine::Off, language, vocabulary, ..Settings::default() });
    let (mut audio, mut waited, mut failed) = (0.0, 0.0, false);
    for file in files {
        let samples = load_wav_16k(Path::new(file))?;
        let ctx = DictationContext {
            settings: settings.clone(),
            style: Style::Neutral,
            app_name: "plume-cli".into(),
            app_id: String::new(),
            window_title: String::new(),
            sid: "cli".into(),
            interface: Lang::En,
            is_talk: false,
        };
        let services = Services { transcriber: transcriber.clone(), llms: Arc::new(NoLlm), is_ordinary: |_| true };
        let session = DictationSession::new(ctx, services, None);
        for block in samples.chunks(plume_speech::SAMPLE_RATE / 100) {
            session.append(block);
        }
        session.close();
        let result = session.result("");
        audio += result.seconds;
        waited += result.transcription_wait;
        failed |= result.failed;
        if json {
            println!("{}", serde_json::json!({ "file": file, "audio": result.seconds, "wait": result.transcription_wait, "text": result.text }));
        } else {
            println!("{}", result.text);
        }
    }
    transcriber.unload();
    eprintln!("{} files, {audio:.1}s of audio transcribed in {waited:.2}s", files.len());
    if failed { Err("a dictation failed".into()) } else { Ok(()) }
}
