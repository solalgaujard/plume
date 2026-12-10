//! Command-line bench of the engine, without any window.
//!
//!   plume-cli transcribe <file.wav> [--model <path>] [--vad <path>] [--lang fr] [--prompt "…"] [--fitted <min frames>] [--cpu] [--threads n]
//!   plume-cli dictate <file.wav> --model <path> [--vad <path>] [--lang fr] [--vocabulary "a, b"] [--cpu]
//!                                                              a whole dictation as the app runs it: cut at
//!                                                              silences, each chunk given the end of the previous one
//!   plume-cli segments <file.wav> --model <path> --vad <path>   where the voice detector hears speech, and how loud
//!   plume-cli bench <folder of wav> --model <path> [--vad <path>] [--lang fr] [--fitted <min frames>] [--cpu] [--json out.json]
//!   plume-cli speed --model <path> [--vad <path>] [--cpu]      the start-up speed test of the app, on this machine
//!   plume-cli wake <file.wav> --model <path> [--vad <path>] [--lang fr] [--cpu]
//!                                                              what waking the model costs when it is warm, and the
//!                                                              same dictation without and after a wake-up
//!   plume-cli devices
//!   plume-cli fetch <large|medium|small> <folder>              downloads a model and the voice detector as the app does

use std::path::{Path, PathBuf};

use plume_core::lang::{Lang, Os};
use plume_core::settings::{Engine, Settings, Style};
use plume_engine::audio;
use plume_engine::cleanup::LlmSource;
use plume_engine::llm::Llm;
use plume_engine::session::{DictationContext, DictationSession, Services};
use plume_engine::whisper::{AudioContext, WhisperEngine, WhisperOptions};

/// No AI behind the command line.
struct NoLlm;

impl LlmSource for NoLlm {
    fn llm(&self, _: Engine, _: &Settings) -> Option<Box<dyn Llm>> {
        None
    }
}

struct Args {
    positional: Vec<String>,
    model: Option<PathBuf>,
    vad: Option<PathBuf>,
    lang: String,
    prompt: String,
    json: Option<PathBuf>,
    vocabulary: Vec<String>,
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
        vocabulary: Vec::new(),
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
            "--vocabulary" => {
                args.vocabulary = it.next().unwrap_or_default().split(',').map(|w| w.trim().to_string()).filter(|w| !w.is_empty()).collect();
            }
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
        Some("wake") => {
            // The wake-up the app runs when a dictation starts. A model cannot be made cold on demand: what is
            // measured here is the cost of a wake-up on a warm model (the most a very short dictation can lose),
            // and that a dictation gives the same text, as fast, after it.
            use plume_engine::session::Transcribe;
            let file = args.positional.get(1).unwrap_or_else(|| fail("wake <file.wav>"));
            let model = args.model.clone().unwrap_or_else(|| fail("--model <path> is required"));
            let samples = normalized(&audio::load_wav_16k(Path::new(file)).unwrap_or_else(|e| fail(&e.to_string())));
            let transcriber = plume_engine::transcriber::Transcriber::new();
            transcriber.load(&model, args.vad.as_deref(), args.options.use_gpu).unwrap_or_else(|e| fail(&e.to_string()));
            // Returns the text, and the time spent computing (the wait for the model left out).
            let dictate = |label: &str| {
                let started = std::time::Instant::now();
                let transcript = transcriber.transcribe(&samples, &args.lang, &args.prompt).unwrap_or_else(|e| fail(&e.to_string()));
                let seconds = started.elapsed().as_secs_f64();
                eprintln!("{label}: {seconds:.2}s ({})", transcript.stages);
                (transcript.text, seconds - transcript.stages.queue)
            };
            let (before, alone) = dictate("dictation, no wake-up");
            if transcriber.wake_after(std::time::Duration::from_secs(3600)).is_some() {
                fail("a model that has just been used was woken");
            }
            for _ in 0..3 {
                let woken = transcriber.wake_after(std::time::Duration::ZERO).unwrap_or_else(|| fail("the model was not woken"));
                eprintln!("wake-up, warm model: whisper {:.2}s, detector {:.2}s", woken.whisper, woken.detector);
            }
            let (after, _) = dictate("dictation after a wake-up");
            // A chunk that arrives while the model is being woken waits for it, says so, and then runs alone.
            let (woken, (during, beside)) = std::thread::scope(|scope| {
                let waking = scope.spawn(|| transcriber.wake_after(std::time::Duration::ZERO));
                std::thread::sleep(std::time::Duration::from_millis(30));
                let dictated = dictate("dictation during a wake-up");
                (waking.join().ok().flatten(), dictated)
            });
            match woken {
                Some(woken) => eprintln!("wake-up during that dictation: whisper {:.2}s, detector {:.2}s", woken.whisper, woken.detector),
                None => eprintln!("the model was not woken during that dictation (it started first)"),
            }
            transcriber.unload();
            println!("{after}");
            if before != after || before != during {
                eprintln!("without a wake-up: {before}\nduring one: {during}");
                fail("the wake-up changed the text of the dictation");
            }
            eprintln!("same text without, after and during a wake-up");
            if collapsed(alone, beside) {
                fail("a dictation started during a wake-up computed far slower than alone: two computations ran at once");
            }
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
        Some("dictate") => {
            let file = args.positional.get(1).unwrap_or_else(|| fail("dictate <file.wav>"));
            let model = args.model.clone().unwrap_or_else(|| fail("--model <path> is required"));
            let samples = audio::load_wav_16k(Path::new(file)).unwrap_or_else(|e| fail(&e.to_string()));
            let transcriber = std::sync::Arc::new(plume_engine::transcriber::Transcriber::new());
            transcriber.load(&model, args.vad.as_deref(), args.options.use_gpu).unwrap_or_else(|e| fail(&e.to_string()));
            // The local rules only: what is checked here is the cutting and the chaining of the chunks.
            let mut settings = Settings::defaults_for(Os::current());
            settings.engine = Engine::Off;
            settings.polish_engine = Engine::Off;
            settings.language = args.lang.clone();
            settings.vocabulary = args.vocabulary.clone();
            let ctx = DictationContext {
                settings,
                style: Style::Neutral,
                app_name: "plume-cli".into(),
                app_id: String::new(),
                command: false,
                window_title: String::new(),
                sid: "cli".into(),
                interface: Lang::En,
            };
            let session = DictationSession::new(ctx, Services { transcriber: transcriber.clone(), llms: std::sync::Arc::new(NoLlm) }, None);
            // Blocks of 10 ms, as a sound card delivers them.
            for block in samples.chunks(160) {
                session.append(block);
            }
            let result = session.finish("");
            transcriber.unload();
            println!("{}", result.raw);
            eprintln!("{:.1}s of audio, {} chunks, failed {}", result.seconds, result.chunks, result.failed);
            if result.failed {
                std::process::exit(1);
            }
        }
        Some("segments") => {
            // Where the voice detector hears speech, and how loud: start, end (seconds), root mean square, peak.
            let file = args.positional.get(1).unwrap_or_else(|| fail("segments <file.wav>"));
            let engine = load(&args);
            let samples = normalized(&audio::load_wav_16k(Path::new(file)).unwrap_or_else(|e| fail(&e.to_string())));
            for (start, end) in engine.speech_segments(&samples).unwrap_or_else(|| fail("--vad <path> is required")) {
                let at = |hundredths: f32| ((hundredths as usize) * 160).min(samples.len());
                let part = &samples[at(start)..at(end)];
                let peak = part.iter().fold(0.0f32, |m, v| m.max(v.abs()));
                println!("{:.2}\t{:.2}\t{:.4}\t{:.4}", start / 100.0, end / 100.0, audio::rms(part), peak);
            }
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
        _ => fail("usage: plume-cli transcribe|dictate|segments|bench|speed|wake|fetch|devices … (see the top of plume-cli.rs)"),
    }
}

/// Two computations of whisper.cpp at once, on more threads than cores, wait for one another: the same dictation
/// then takes ten times longer, where the noise of a busy machine does not double it.
fn collapsed(alone: f64, beside: f64) -> bool {
    beside > 4.0 * alone + 1.0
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

#[cfg(test)]
mod tests {
    use super::collapsed;

    #[test]
    fn a_collapse_is_told_from_the_noise_of_a_busy_machine() {
        // Windows, four threads, 2.0.2 before the fix: the detector of the wake-up ran beside the dictation.
        assert!(collapsed(2.08, 27.16));
        // The same machine after a wake-up, and a Mac on its graphics card and on its processor.
        assert!(!collapsed(2.08, 2.42));
        assert!(!collapsed(0.49, 0.49));
        assert!(!collapsed(2.48, 3.93));
    }
}
