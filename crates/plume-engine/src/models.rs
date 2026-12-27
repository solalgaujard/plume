//! The speech models: which one a language needs, where it comes from, how it is fetched and verified.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use plume_core::lang::is_european;
use plume_core::settings::AUTO;
use sha2::{Digest, Sha256};

use crate::transcriber::ModelFiles;
use crate::EngineError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelFile {
    pub name: &'static str,
    pub url: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Model {
    /// Parakeet Ultra: 25 European languages, which it recognises by itself. On French, fewer errors than Whisper in
    /// a fifth of the time (`docs/benchmarks.md`).
    Parakeet,
    /// Whisper large-v3-turbo: every other language.
    Whisper,
}

const PARAKEET: ModelFile = ModelFile {
    name: "ggml-parakeet-ultra-0.6b-q5_k.bin",
    url: "https://huggingface.co/LaToucheCarre/LaToucheCarre-Voix-S-Parakeet-Ultra-0.6B-Q5_K-GGML/resolve/3486ae453d6bae05451b9bfa1fce0de21bf63aea/ggml-parakeet-ultra-0.6b-q5_k.bin",
    size: 491_715_559,
    sha256: "da99352e5fffe9d4b2ae1652d84bd8a9a3b52ff61dd6b289c34e78767843a957",
};

const WHISPER: ModelFile = ModelFile {
    name: "ggml-large-v3-turbo-q5_0.bin",
    url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin",
    size: 574_041_195,
    sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
};

/// Silero, the voice detector Whisper needs.
const DETECTOR: ModelFile = ModelFile {
    name: "ggml-silero-v5.1.2.bin",
    url: "https://huggingface.co/ggml-org/whisper-vad/resolve/main/ggml-silero-v5.1.2.bin",
    size: 885_098,
    sha256: "29940d98d42b91fbd05ce489f3ecf7c72f0a42f027e4875919a28fb4c04ea2cf",
};

/// Languages that Whisper knows and Parakeet does not.
pub const OTHER_LANGUAGES: [&str; 75] = [
    "af", "am", "ar", "as", "az", "ba", "be", "bn", "bo", "br", "bs", "ca", "cy", "eu", "fa", "fo", "gl", "gu", "ha", "haw", "he", "hi", "ht", "hy",
    "id", "is", "ja", "jw", "ka", "kk", "km", "kn", "ko", "la", "lb", "ln", "lo", "mg", "mi", "mk", "ml", "mn", "mr", "ms", "my", "ne", "nn", "no",
    "oc", "pa", "ps", "sa", "sd", "si", "sn", "so", "sq", "sr", "su", "sw", "ta", "te", "tg", "th", "tk", "tl", "tr", "tt", "ur", "uz", "vi", "yi",
    "yo", "yue", "zh",
];

impl Model {
    pub const ALL: [Model; 2] = [Model::Parakeet, Model::Whisper];

    /// The model for the language of the settings.
    pub fn for_language(language: &str) -> Model {
        if language == AUTO || is_european(language) {
            Model::Parakeet
        } else {
            Model::Whisper
        }
    }

    pub fn files(self) -> &'static [ModelFile] {
        match self {
            Model::Parakeet => &[PARAKEET],
            Model::Whisper => &[WHISPER, DETECTOR],
        }
    }

    /// What a person reads in the diagnostics.
    pub fn name(self) -> &'static str {
        match self {
            Model::Parakeet => "Parakeet Ultra",
            Model::Whisper => "Whisper large-v3-turbo",
        }
    }

    pub fn megabytes(self) -> u64 {
        self.files().iter().map(|f| f.size).sum::<u64>() / 1_000_000
    }
}

/// The folder that holds the models.
pub struct ModelStore {
    dir: PathBuf,
    /// One download at a time: two of them would write the same file.
    busy: Mutex<()>,
}

impl ModelStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into(), busy: Mutex::new(()) }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The files of a model, when they are all here.
    pub fn installed(&self, model: Model) -> Option<ModelFiles> {
        let mut paths = model.files().iter().filter(|f| self.has(f)).map(|f| self.path(f));
        let files = ModelFiles { model: paths.next()?, detector: paths.next() };
        (self.missing(model.files()).is_empty()).then_some(files)
    }

    /// Deletes everything but the files of `model`: the others can be downloaded again.
    pub fn keep_only(&self, model: Model) {
        let Ok(entries) = fs::read_dir(&self.dir) else { return };
        for path in entries.flatten().map(|entry| entry.path()) {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if name.starts_with("ggml-") && !model.files().iter().any(|f| name.starts_with(f.name)) {
                log::info!("{name} is not used any more: deleted");
                let _ = fs::remove_file(&path);
            }
        }
    }

    pub fn path(&self, file: &ModelFile) -> PathBuf {
        self.dir.join(file.name)
    }

    /// Present with the expected size (the checksum was verified when it was downloaded).
    pub fn has(&self, file: &ModelFile) -> bool {
        fs::metadata(self.path(file)).map(|m| m.len() == file.size).unwrap_or(false)
    }

    pub fn missing(&self, files: &[ModelFile]) -> Vec<ModelFile> {
        files.iter().copied().filter(|f| !self.has(f)).collect()
    }

    /// Downloads the missing files; `progress` receives 0…1 over the whole set.
    pub fn ensure(&self, files: &[ModelFile], mut progress: impl FnMut(f64)) -> Result<(), EngineError> {
        let _one_at_a_time = self.busy.lock().unwrap_or_else(|p| p.into_inner());
        let todo = self.missing(files);
        if todo.is_empty() {
            return Ok(());
        }
        fs::create_dir_all(&self.dir)?;
        let total: u64 = todo.iter().map(|f| f.size).sum();
        let mut done: u64 = 0;
        for file in &todo {
            log::info!("downloading model {} ({} MB)", file.name, file.size / 1_000_000);
            let part = self.dir.join(format!("{}.part", file.name));
            let base = done;
            let places = [file.url, &format!("{MIRROR}/{}", file.name)];
            download(&places, &part, file.size, |written| progress((base + written) as f64 / total as f64))?;
            if let Err(error) = self.accept(file, &part) {
                // Right size, wrong content: the file was damaged on the way (`accept` removed it). Once more
                // from the start, then give up.
                log::warn!("{error}: downloading {} again", file.name);
                download(&places, &part, file.size, |written| progress((base + written) as f64 / total as f64))?;
                self.accept(file, &part)?;
            }
            done += file.size;
            progress(done as f64 / total as f64);
        }
        Ok(())
    }

    /// Checks size and checksum of a fetched file, then moves it into place.
    fn accept(&self, file: &ModelFile, part: &Path) -> Result<(), EngineError> {
        let size = fs::metadata(part).map(|m| m.len()).unwrap_or(0);
        if size != file.size || sha256_of(part)? != file.sha256 {
            let _ = fs::remove_file(part);
            log::error!("model {} is incomplete or corrupt ({} bytes): removed", file.name, size);
            return Err(EngineError::Download(format!("{} is incomplete or corrupt", file.name)));
        }
        let dest = self.path(file);
        let _ = fs::remove_file(&dest);
        fs::rename(part, &dest)?;
        log::info!("model ready: {}", file.name);
        Ok(())
    }
}

pub fn sha256_of(path: &Path) -> Result<String, EngineError> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Our own copies, for the day when the first place does not answer.
const MIRROR: &str = "https://github.com/solalgaujard/plume/releases/download/models";

/// Attempts in a row that bring nothing before a download gives up. An attempt that received data does not
/// count: a slow or unstable connection still gets to the end, piece by piece.
const IDLE_ATTEMPTS: u32 = 4;

fn retry_delay(attempt: u32) -> Duration {
    if cfg!(test) {
        Duration::from_millis(20)
    } else {
        Duration::from_secs(2 * u64::from(attempt))
    }
}

/// Fetches a file of `size` bytes into `dest`, from the first of its `places` that answers. When the connection drops, the
/// download resumes where it stopped, even in a later run. `progress` receives the bytes on disk so far. The content is
/// verified by the caller.
fn download(places: &[&str], dest: &Path, size: u64, mut progress: impl FnMut(u64)) -> Result<(), EngineError> {
    let mut idle = 0;
    loop {
        let before = fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
        let outcome = fetch(places[idle as usize % places.len()], dest, size, &mut progress);
        let after = fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
        match outcome {
            Ok(()) if after == size => return Ok(()),
            Ok(()) => log::warn!("download stopped at {after} of {size} bytes"),
            Err(error) => log::warn!("download interrupted at {after} of {size} bytes: {error}"),
        }
        idle = if after > before { 0 } else { idle + 1 };
        if idle >= IDLE_ATTEMPTS {
            return Err(EngineError::Download(format!("the download stopped at {} of {} MB; check the connection", after / 1_000_000, size / 1_000_000)));
        }
        std::thread::sleep(retry_delay(idle.max(1)));
    }
}

/// One connection: asks for what is missing of `dest` and appends it.
fn fetch(url: &str, dest: &Path, size: u64, progress: &mut impl FnMut(u64)) -> Result<(), String> {
    let mut have = fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
    if have == size {
        return Ok(());
    }
    if have > size {
        // Not a piece of this file.
        let _ = fs::remove_file(dest);
        have = 0;
    }
    // No limit on the whole transfer (it depends on the connection), but nothing may stay silent for long: a
    // stalled connection is dropped and the next attempt resumes.
    let agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(30)))
        .build()
        .new_agent();
    let mut request = agent.get(url);
    if have > 0 {
        request = request.header("Range", format!("bytes={have}-"));
    }
    let response = match request.call() {
        Ok(response) => response,
        Err(ureq::Error::StatusCode(416)) => {
            // The server refuses the range: the piece on disk is not usable.
            let _ = fs::remove_file(dest);
            return Err("the server refused to resume; starting over".into());
        }
        Err(error) => return Err(error.to_string()),
    };
    // 206: the server sends the rest. Anything else (200): it sends the whole file, so the piece is dropped.
    let resumed = have > 0 && response.status().as_u16() == 206;
    let mut out = if resumed {
        fs::OpenOptions::new().append(true).open(dest).map_err(|e| e.to_string())?
    } else {
        fs::File::create(dest).map_err(|e| e.to_string())?
    };
    let mut written = if resumed { have } else { 0 };
    let mut reader = response.into_body().into_reader();
    let mut buffer = vec![0u8; 1 << 16];
    loop {
        let n = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(error) => {
                let _ = out.flush();
                return Err(error.to_string());
            }
        };
        out.write_all(&buffer[..n]).map_err(|e| e.to_string())?;
        written += n as u64;
        progress(written);
    }
    out.flush().map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("plume-models-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    // sha256 of the three bytes "abc".
    const ABC: ModelFile = ModelFile {
        name: "abc.bin",
        url: "",
        size: 3,
        sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    };

    #[test]
    fn the_language_chooses_the_model() {
        for language in ["auto", "fr", "en", "uk"] {
            assert_eq!(Model::for_language(language), Model::Parakeet, "{language}");
        }
        for language in ["ja", "ar", "tr"] {
            assert_eq!(Model::for_language(language), Model::Whisper, "{language}");
        }
    }

    #[test]
    fn a_model_is_installed_with_all_its_files_and_the_others_are_deleted() {
        let dir = temp_dir("installed");
        let store = ModelStore::new(&dir);
        let fake = |file: &ModelFile| fs::File::create(dir.join(file.name)).unwrap().set_len(file.size).unwrap();
        fake(&WHISPER);
        assert_eq!(store.installed(Model::Whisper), None);
        fake(&DETECTOR);
        assert_eq!(store.installed(Model::Whisper), Some(ModelFiles { model: dir.join(WHISPER.name), detector: Some(dir.join(DETECTOR.name)) }));
        fake(&PARAKEET);
        fs::write(dir.join("notes.txt"), "mine").unwrap();
        store.keep_only(Model::Parakeet);
        assert_eq!(store.installed(Model::Parakeet), Some(ModelFiles { model: dir.join(PARAKEET.name), detector: None }));
        assert_eq!(store.installed(Model::Whisper), None);
        assert!(dir.join("notes.txt").exists());
    }

    #[test]
    fn a_file_of_the_wrong_size_is_missing() {
        let dir = temp_dir("size");
        let store = ModelStore::new(&dir);
        assert_eq!(store.missing(&[ABC]), vec![ABC]);
        fs::write(dir.join("abc.bin"), b"ab").unwrap();
        assert!(!store.has(&ABC));
        fs::write(dir.join("abc.bin"), b"abc").unwrap();
        assert!(store.has(&ABC));
    }

    /// A local server for one test. `serve` receives the number of the connection (from 0) and the value of
    /// the Range header, and returns the status line, the Content-Length to announce and the bytes to send
    /// before closing. Returns the address and the ranges asked for.
    fn server(serve: impl Fn(usize, Option<u64>) -> (&'static str, usize, Vec<u8>) + Send + 'static) -> (String, std::sync::Arc<std::sync::Mutex<Vec<Option<u64>>>>) {
        use std::io::{BufRead, BufReader};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model.bin", listener.local_addr().unwrap());
        let ranges = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = ranges.clone();
        std::thread::spawn(move || {
            for (index, stream) in listener.incoming().enumerate() {
                let Ok(mut stream) = stream else { break };
                let mut range = None;
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                        range = value.trim().trim_end_matches('-').parse().ok();
                    }
                }
                seen.lock().unwrap().push(range);
                let (status, length, body) = serve(index, range);
                let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n");
                let _ = stream.write_all(&body);
            }
        });
        (url, ranges)
    }

    fn body() -> Vec<u8> {
        (0..300_000u32).map(|i| (i % 251) as u8).collect()
    }

    #[test]
    fn a_download_cut_half_way_resumes_where_it_stopped() {
        let dir = temp_dir("resume");
        let dest = dir.join("model.part");
        let (url, ranges) = server(|index, range| match (index, range) {
            // First connection: the whole file is announced, half of it arrives, the line drops.
            (0, None) => ("200 OK", 300_000, body()[..150_000].to_vec()),
            (_, Some(from)) => ("206 Partial Content", 300_000 - from as usize, body()[from as usize..].to_vec()),
            _ => ("500 Unexpected", 0, Vec::new()),
        });
        let mut last = 0;
        download(&[&url], &dest, 300_000, |written| last = written).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), body());
        assert_eq!(last, 300_000);
        assert_eq!(*ranges.lock().unwrap(), vec![None, Some(150_000)]);
    }

    #[test]
    fn a_server_that_cannot_resume_sends_the_file_again_whole() {
        let dir = temp_dir("norange");
        let dest = dir.join("model.part");
        // A piece left by an earlier run, then a server that ignores Range.
        fs::write(&dest, &body()[..1000]).unwrap();
        let (url, ranges) = server(|_, _| ("200 OK", 300_000, body()));
        download(&[&url], &dest, 300_000, |_| {}).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), body());
        assert_eq!(*ranges.lock().unwrap(), vec![Some(1000)]);
    }

    #[test]
    fn a_piece_the_server_refuses_is_dropped_and_the_download_starts_over() {
        let dir = temp_dir("refused");
        let dest = dir.join("model.part");
        fs::write(&dest, &body()[..1000]).unwrap();
        let (url, ranges) = server(|_, range| match range {
            Some(_) => ("416 Range Not Satisfiable", 0, Vec::new()),
            None => ("200 OK", 300_000, body()),
        });
        download(&[&url], &dest, 300_000, |_| {}).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), body());
        assert_eq!(*ranges.lock().unwrap(), vec![Some(1000), None]);
    }

    #[test]
    fn a_place_that_does_not_answer_leaves_it_to_the_next() {
        let dest = temp_dir("mirror").join("model.part");
        let (dead, _) = server(|_, _| ("404 Not Found", 0, Vec::new()));
        let (alive, _) = server(|_, _| ("200 OK", 300_000, body()));
        download(&[&dead, &alive], &dest, 300_000, |_| {}).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), body());
    }

    #[test]
    fn a_download_that_brings_nothing_gives_up_and_says_where_it_stopped() {
        let dir = temp_dir("dead");
        let dest = dir.join("model.part");
        let (url, ranges) = server(|_, _| ("503 Service Unavailable", 0, Vec::new()));
        let error = download(&[&url], &dest, 300_000, |_| {}).unwrap_err().to_string();
        assert!(error.contains("0 of 0 MB") || error.contains("stopped"), "{error}");
        assert_eq!(ranges.lock().unwrap().len(), IDLE_ATTEMPTS as usize);
    }

    #[test]
    fn a_slow_connection_that_keeps_bringing_data_is_never_given_up_on() {
        let dir = temp_dir("slow");
        let dest = dir.join("model.part");
        // Every connection brings 30 000 bytes and drops: ten of them, more than IDLE_ATTEMPTS.
        let (url, ranges) = server(|_, range| {
            let from = range.unwrap_or(0) as usize;
            let status = if range.is_some() { "206 Partial Content" } else { "200 OK" };
            (status, 300_000 - from, body()[from..(from + 30_000).min(300_000)].to_vec())
        });
        download(&[&url], &dest, 300_000, |_| {}).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), body());
        assert_eq!(ranges.lock().unwrap().len(), 10);
    }
}
