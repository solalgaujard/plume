//! The transcription models Plume can run, where they come from, and how they are fetched and verified.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::EngineError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelFile {
    pub name: &'static str,
    pub url: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

/// A Whisper model, from the most accurate to the lightest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Model {
    /// large-v3-turbo, quantised: the reference. Needs a GPU or a recent processor.
    LargeTurbo,
    /// small: about five times cheaper to run, noticeably weaker on proper nouns.
    Small,
    /// base: for machines that cannot run anything else.
    Base,
}

impl Model {
    pub const ALL: [Model; 3] = [Model::LargeTurbo, Model::Small, Model::Base];

    /// The value stored in the settings (`transcriptionModel`): a tier, not the name of a Whisper model, so the
    /// model behind a tier can change without touching anyone's settings.
    pub fn key(self) -> &'static str {
        match self {
            Model::LargeTurbo => "large",
            Model::Small => "medium",
            Model::Base => "small",
        }
    }

    pub fn from_key(key: &str) -> Option<Model> {
        Model::ALL.into_iter().find(|m| m.key() == key)
    }

    pub fn file(self) -> ModelFile {
        match self {
            Model::LargeTurbo => ModelFile {
                name: "ggml-large-v3-turbo-q5_0.bin",
                url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin",
                size: 574_041_195,
                sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
            },
            Model::Small => ModelFile {
                name: "ggml-small-q5_1.bin",
                url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small-q5_1.bin",
                size: 190_085_487,
                sha256: "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb",
            },
            Model::Base => ModelFile {
                name: "ggml-base-q5_1.bin",
                url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_1.bin",
                size: 59_707_625,
                sha256: "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898",
            },
        }
    }
}

/// Voice activity detection (Silero), used by every model.
pub const VAD: ModelFile = ModelFile {
    name: "ggml-silero-v5.1.2.bin",
    url: "https://huggingface.co/ggml-org/whisper-vad/resolve/main/ggml-silero-v5.1.2.bin",
    size: 885_098,
    sha256: "29940d98d42b91fbd05ce489f3ecf7c72f0a42f027e4875919a28fb4c04ea2cf",
};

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

    /// The models ready to run on this machine (with the voice detector they all need), most accurate first.
    pub fn present(&self) -> Vec<Model> {
        if !self.has(&VAD) {
            return Vec::new();
        }
        Model::ALL.into_iter().filter(|m| self.has(&m.file())).collect()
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

    /// Takes a model already on this machine (another Plume install) instead of downloading it again.
    /// The copy is verified like a download.
    pub fn adopt(&self, file: &ModelFile, from_dir: &Path) -> Result<bool, EngineError> {
        let source = from_dir.join(file.name);
        if self.has(file) || fs::metadata(&source).map(|m| m.len() != file.size).unwrap_or(true) {
            return Ok(false);
        }
        fs::create_dir_all(&self.dir)?;
        let part = self.dir.join(format!("{}.part", file.name));
        fs::copy(&source, &part)?;
        self.accept(file, &part)?;
        Ok(true)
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
            download(&mirrored(file.url), &part, file.size, |written| progress((base + written) as f64 / total as f64))?;
            if let Err(error) = self.accept(file, &part) {
                // Right size, wrong content: the file was damaged on the way (`accept` removed it). Once more
                // from the start, then give up.
                log::warn!("{error}: downloading {} again", file.name);
                download(&mirrored(file.url), &part, file.size, |written| progress((base + written) as f64 / total as f64))?;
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

/// Where the models are fetched from. `PLUME_MODEL_MIRROR` replaces the host (a mirror of Hugging Face, for
/// networks that cannot reach it; the files are verified by checksum wherever they come from).
fn mirrored(url: &str) -> String {
    const HOST: &str = "https://huggingface.co";
    match std::env::var("PLUME_MODEL_MIRROR") {
        Ok(mirror) if !mirror.trim().is_empty() => url.replacen(HOST, mirror.trim().trim_end_matches('/'), 1),
        _ => url.to_string(),
    }
}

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

/// Fetches `url` into `dest`, `size` bytes in all. A model weighs up to 574 MB: when the connection drops, the
/// download resumes where it stopped (a `dest` left by an earlier run counts too) instead of starting over.
/// `progress` receives the bytes on disk so far. The content is verified by the caller.
fn download(url: &str, dest: &Path, size: u64, mut progress: impl FnMut(u64)) -> Result<(), EngineError> {
    let mut idle = 0;
    loop {
        let before = fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
        let outcome = fetch(url, dest, size, &mut progress);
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
    fn keys_round_trip() {
        for m in Model::ALL {
            assert_eq!(Model::from_key(m.key()), Some(m));
        }
        assert_eq!(Model::from_key("auto"), None);
    }

    #[test]
    fn only_models_with_their_voice_detector_are_present() {
        let dir = temp_dir("present");
        let store = ModelStore::new(&dir);
        let fake = |file: &ModelFile| fs::File::create(dir.join(file.name)).unwrap().set_len(file.size).unwrap();
        fake(&Model::Base.file());
        assert_eq!(store.present(), Vec::<Model>::new());
        fake(&VAD);
        assert_eq!(store.present(), vec![Model::Base]);
        fake(&Model::LargeTurbo.file());
        assert_eq!(store.present(), vec![Model::LargeTurbo, Model::Base]);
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
        download(&url, &dest, 300_000, |written| last = written).unwrap();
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
        download(&url, &dest, 300_000, |_| {}).unwrap();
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
        download(&url, &dest, 300_000, |_| {}).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), body());
        assert_eq!(*ranges.lock().unwrap(), vec![Some(1000), None]);
    }

    #[test]
    fn a_download_that_brings_nothing_gives_up_and_says_where_it_stopped() {
        let dir = temp_dir("dead");
        let dest = dir.join("model.part");
        let (url, ranges) = server(|_, _| ("503 Service Unavailable", 0, Vec::new()));
        let error = download(&url, &dest, 300_000, |_| {}).unwrap_err().to_string();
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
        download(&url, &dest, 300_000, |_| {}).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), body());
        assert_eq!(ranges.lock().unwrap().len(), 10);
    }

    #[test]
    fn adopt_verifies_the_checksum() {
        let from = temp_dir("from");
        let dir = temp_dir("to");
        let store = ModelStore::new(&dir);
        fs::write(from.join("abc.bin"), b"abd").unwrap(); // right size, wrong content
        assert!(store.adopt(&ABC, &from).is_err());
        assert!(!store.has(&ABC));
        fs::write(from.join("abc.bin"), b"abc").unwrap();
        assert!(store.adopt(&ABC, &from).unwrap());
        assert!(store.has(&ABC));
        assert!(!store.adopt(&ABC, &from).unwrap()); // already there
    }
}
