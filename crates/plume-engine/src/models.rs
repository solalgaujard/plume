//! The transcription models Plume can run, where they come from, and how they are fetched and verified.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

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
}

impl ModelStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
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
            download(file.url, &part, |written| progress((base + written) as f64 / total as f64))?;
            self.accept(file, &part)?;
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

fn download(url: &str, dest: &Path, mut progress: impl FnMut(u64)) -> Result<(), EngineError> {
    let response = ureq::get(url).call().map_err(|e| EngineError::Download(e.to_string()))?;
    let mut reader = response.into_body().into_reader();
    let mut out = fs::File::create(dest)?;
    let mut buffer = vec![0u8; 1 << 16];
    let mut written: u64 = 0;
    loop {
        let n = reader.read(&mut buffer).map_err(|e| EngineError::Download(e.to_string()))?;
        if n == 0 {
            break;
        }
        out.write_all(&buffer[..n])?;
        written += n as u64;
        progress(written);
    }
    out.flush()?;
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
    fn a_file_of_the_wrong_size_is_missing() {
        let dir = temp_dir("size");
        let store = ModelStore::new(&dir);
        assert_eq!(store.missing(&[ABC]), vec![ABC]);
        fs::write(dir.join("abc.bin"), b"ab").unwrap();
        assert!(!store.has(&ABC));
        fs::write(dir.join("abc.bin"), b"abc").unwrap();
        assert!(store.has(&ABC));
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
