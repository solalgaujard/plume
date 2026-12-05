//! Command-line bench of the engine, without any window.
//!
//!   plume-cli transcribe <file.wav> [--model <path>] [--vad <path>] [--lang fr] [--prompt "…"] [--fitted <min frames>] [--cpu] [--threads n]
//!   plume-cli bench <folder of wav> --model <path> [--vad <path>] [--lang fr] [--fitted <min frames>] [--cpu] [--json out.json]
//!   plume-cli speed --model <path> [--vad <path>] [--cpu]      the start-up speed test of the app, on this machine
//!   plume-cli devices
//!   plume-cli fetch <large|medium|small> <folder>              downloads a model and the voice detector as the app does

use std::path::{Path, PathBuf};

use plume_engine::audio;
use plume_engine::whisper::{AudioContext, WhisperEngine, WhisperOptions};

struct Args {
    positional: Vec<String>,
    model: Option<PathBuf>,
    vad: Option<PathBuf>,
    lang: String,
    prompt: String,
    json: Option<PathBuf>,
    options: WhisperOptions,
}

fn parse() -> Args {
    let mut args = Args {
        positional: Vec::new(),
        model: None,
        vad: None,
        lang: "fr".into(),
        prompt: String::new(),
        json: None,
        options: WhisperOptions::default(),
    };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--model" => args.model = it.next().map(PathBuf::from),
            "--vad" => args.vad = it.next().map(PathBuf::from),
            "--lang" => args.lang = it.next().unwrap_or_default(),
            "--prompt" => args.prompt = it.next().unwrap_or_default(),
            "--json" => args.json = it.next().map(PathBuf::from),
            "--threads" => args.options.threads = it.next().and_then(|v| v.parse().ok()),
            "--fitted" => {
                let min_frames = it.next().and_then(|v| v.parse().ok()).unwrap_or(750);
                args.options.audio_context = AudioContext::Fitted { min_frames };
            }
            "--cpu" => args.options.use_gpu = false,
            _ => args.positional.push(a),
        }
    }
    args
}

fn load(args: &Args) -> WhisperEngine {
    let model = args.model.clone().unwrap_or_else(|| fail("--model <path> is required"));
    WhisperEngine::load(&model, args.vad.as_deref(), &args.options).unwrap_or_else(|e| fail(&e.to_string()))
}

fn fail(message: &str) -> ! {
    eprintln!("{message}");
    std::process::exit(2);
}

fn main() {
    let args = parse();
    match args.positional.first().map(String::as_str) {
        Some("fetch") => {
            // The app's own download: resumed when the connection drops, verified by size and checksum.
            let [_, tier, folder] = &args.positional[..] else { fail("usage: plume-cli fetch <large|medium|small> <folder>") };
            let Some(model) = plume_engine::models::Model::from_key(tier) else { fail("unknown model: large, medium or small") };
            let store = plume_engine::models::ModelStore::new(folder);
            let files = [model.file(), plume_engine::models::VAD];
            let mut shown = -1;
            let result = store.ensure(&files, |done| {
                let percent = (done * 100.0) as i64;
                if percent / 10 != shown / 10 {
                    shown = percent;
                    eprintln!("{percent} %");
                }
            });
            match result {
                Ok(()) => {
                    for file in files {
                        println!("{}", store.path(&file).display());
                    }
                }
                Err(error) => fail(&error.to_string()),
            }
        }
        Some("devices") => {
            for d in audio::input_devices() {
                println!("{}\t{}", d.id, d.name);
            }
        }
        Some("speed") => {
            let model = args.model.clone().unwrap_or_else(|| fail("--model <path> is required"));
            let transcriber = plume_engine::transcriber::Transcriber::new();
            let started = std::time::Instant::now();
            let test = transcriber.load(&model, args.vad.as_deref(), args.options.use_gpu).unwrap_or_else(|e| fail(&e.to_string()));
            println!(
                "six seconds of speech in {:.2}s (fitted window: {}); ready after {:.1}s",
                test.seconds,
                test.fitted,
                started.elapsed().as_secs_f64()
            );
        }
        Some("transcribe") => {
            let file = args.positional.get(1).unwrap_or_else(|| fail("transcribe <file.wav>"));
            let engine = load(&args);
            let samples = audio::load_wav_16k(Path::new(file)).unwrap_or_else(|e| fail(&e.to_string()));
            let (text, timing) = engine.transcribe(&samples, &args.lang, &args.prompt).unwrap_or_else(|e| fail(&e.to_string()));
            println!("{text}");
            eprintln!("{:.1}s of audio in {:.2}s ({} threads)", timing.audio_seconds, timing.seconds, engine.threads());
            eprintln!("{}", plume_engine::whisper::system_info());
            engine.print_timings();
        }
        Some("bench") => {
            let dir = args.positional.get(1).unwrap_or_else(|| fail("bench <folder>"));
            let engine = load(&args);
            let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
                .unwrap_or_else(|e| fail(&e.to_string()))
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|x| x == "wav"))
                .collect();
            files.sort();
            let mut rows = Vec::new();
            let mut total = 0.0;
            for file in &files {
                let Ok(samples) = audio::load_wav_16k(file) else { continue };
                // Same preparation as a live dictation: a quiet voice is raised before Whisper.
                let samples = normalized(&samples);
                match engine.transcribe(&samples, &args.lang, &args.prompt) {
                    Ok((text, timing)) => {
                        total += timing.seconds;
                        rows.push(serde_json::json!({
                            "file": file.file_name().and_then(|n| n.to_str()),
                            "audio_s": timing.audio_seconds, "seconds": timing.seconds, "text": text,
                        }));
                    }
                    Err(e) => eprintln!("{}: {e}", file.display()),
                }
            }
            eprintln!("{} files, {:.2}s in all, {:.2}s on average", rows.len(), total, total / rows.len().max(1) as f64);
            let out = serde_json::to_string_pretty(&rows).unwrap();
            match &args.json {
                Some(path) => std::fs::write(path, out).unwrap_or_else(|e| fail(&e.to_string())),
                None => println!("{out}"),
            }
        }
        _ => fail("usage: plume-cli transcribe|bench|speed|fetch|devices … (see the top of plume-cli.rs)"),
    }
}

/// A quiet or whispered voice is raised before Whisper (capped gain). Mirrors `Chunker.normalized`.
fn normalized(s: &[f32]) -> Vec<f32> {
    let peak = s.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    if peak <= 0.001 || peak >= 0.5 {
        return s.to_vec();
    }
    let gain = (0.9 / peak).min(8.0);
    s.iter().map(|v| v * gain).collect()
}
