//! The audio of every dictation is on the disk while the person speaks: neither a crash nor a failed transcription
//! loses it. The last ones are kept and can be transcribed again.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, NaiveDateTime, TimeZone};
use plume_speech::SAMPLE_RATE;

const HEADER: usize = 44;
/// In the names of the files: "2026-12-04_23-09-52".
const STAMP: &str = "%Y-%m-%d_%H-%M-%S";
/// Extension of a dictation in progress: the samples alone.
const OPEN: &str = "pcm";
const KEPT: usize = 30;

#[derive(Clone)]
pub struct Recordings {
    dir: PathBuf,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    pub path: PathBuf,
    pub date: DateTime<Local>,
    pub seconds: f64,
}

impl Recordings {
    pub fn new(dir: impl Into<PathBuf>) -> Recordings {
        Recordings { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Starts writing a dictation. `None` when the disk refuses: the dictation goes on without a copy.
    pub fn writer(&self) -> Option<Writer> {
        let date = Local::now().format(STAMP).to_string();
        // Two dictations can start within a second.
        let names = std::iter::once(date.clone()).chain((2..).map(|n| format!("{date}_{n}")));
        let path = names.map(|name| self.dir.join(name).with_extension(OPEN)).find(|path: &PathBuf| !path.exists() && !path.with_extension("wav").exists())?;
        match fs::create_dir_all(&self.dir).and_then(|()| File::create(&path)) {
            Ok(file) => Some(Writer { recordings: self.clone(), path, file }),
            Err(error) => {
                log::error!("the audio of this dictation is not kept: {error}");
                None
            }
        }
    }

    /// Makes a WAV file of the audio of a dictation. If it fails, the audio waits for the next start.
    fn keep(&self, open: &Path, suffix: &str) -> Option<PathBuf> {
        let audio = fs::read(open).ok()?;
        let path = open.with_file_name(format!("{}{suffix}.wav", open.file_stem()?.to_string_lossy()));
        if !audio.is_empty() {
            if let Err(error) = fs::write(&path, [wav_header(audio.len() as u32), audio].concat()) {
                log::error!("{} not written: {error}", path.display());
                return None;
            }
        }
        let _ = fs::remove_file(open);
        for old in self.list().into_iter().skip(KEPT) {
            let _ = fs::remove_file(old.path);
        }
        path.exists().then_some(path)
    }

    /// To call at start-up: the recordings of the dictations that a crash or a shutdown interrupted.
    pub fn recover_interrupted(&self) -> Vec<PathBuf> {
        let open = self.files().filter(|path| path.extension().is_some_and(|extension| extension == OPEN));
        open.filter_map(|path| self.keep(&path, "_recupere")).collect()
    }

    /// Most recent first.
    pub fn list(&self) -> Vec<Recording> {
        let read = |path: PathBuf| {
            let name = path.file_stem()?.to_str()?.get(..19)?;
            let date = Local.from_local_datetime(&NaiveDateTime::parse_from_str(name, STAMP).ok()?).earliest()?;
            let audio = (fs::metadata(&path).ok()?.len() as usize).saturating_sub(HEADER);
            (path.extension()? == "wav").then_some(Recording { date, seconds: audio as f64 / 2.0 / SAMPLE_RATE as f64, path })
        };
        let mut list: Vec<Recording> = self.files().filter_map(read).collect();
        list.sort_by_key(|recording| std::cmp::Reverse(recording.date));
        list
    }

    fn files(&self) -> impl Iterator<Item = PathBuf> {
        fs::read_dir(&self.dir).into_iter().flatten().flatten().map(|file| file.path())
    }
}

/// Header of a 16-bit mono WAV file.
fn wav_header(audio: u32) -> Vec<u8> {
    let rate = SAMPLE_RATE as u32;
    let numbers = |list: &[u32]| list.iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<u8>>();
    // Format: 16 bytes, uncompressed (1), one channel (1), rate, bytes per second, 2 bytes per frame, 16 bits.
    [b"RIFF".to_vec(), numbers(&[audio + 36]), b"WAVEfmt ".to_vec(), numbers(&[16, 1 | 1 << 16, rate, rate * 2, 2 | 16 << 16]), b"data".to_vec(), numbers(&[audio])].concat()
}

/// A dictation being written.
pub struct Writer {
    recordings: Recordings,
    path: PathBuf,
    file: File,
}

impl Writer {
    pub fn append(&mut self, samples: &[f32]) {
        let audio: Vec<u8> = samples.iter().flat_map(|v| ((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).collect();
        let _ = self.file.write_all(&audio);
    }

    /// `suffix` goes after the date in the name of the file.
    pub fn finish(self, suffix: &str) -> Option<PathBuf> {
        drop(self.file); // Windows does not delete a file that is open
        self.recordings.keep(&self.path, suffix)
    }

    pub fn discard(self) {
        drop(self.file);
        let _ = fs::remove_file(self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recordings() -> Recordings {
        Recordings::new(std::env::temp_dir().join(format!("plume-recordings-{}", uuid::Uuid::new_v4())))
    }

    fn write(recordings: &Recordings, samples: &[f32]) -> Writer {
        let mut writer = recordings.writer().unwrap();
        writer.append(samples);
        writer
    }

    #[test]
    fn a_dictation_becomes_a_readable_wav() {
        let recordings = recordings();
        let mut writer = write(&recordings, &vec![0.5; 16_000]);
        writer.append(&vec![-2.0; 8_000]); // clipped, not wrapped
        let path = writer.finish("_annulee").unwrap();
        let samples = crate::audio::load_wav_16k(&path).unwrap();
        assert_eq!(samples.len(), 24_000);
        assert!((samples[0] - 0.5).abs() < 0.001 && (samples[20_000] + 1.0).abs() < 0.001);
        let list = recordings.list();
        assert_eq!((list.len(), list[0].seconds, &list[0].path), (1, 1.5, &path));
        assert!((Local::now() - list[0].date).num_seconds().abs() < 5);
        assert!(path.to_str().unwrap().ends_with("_annulee.wav"));
    }

    #[test]
    fn two_dictations_of_the_same_second_have_their_own_files() {
        let recordings = recordings();
        let (first, second) = (write(&recordings, &[0.1; 1600]), write(&recordings, &[0.1; 3200]));
        assert_ne!(first.finish("").unwrap(), second.finish("").unwrap());
        assert_eq!(recordings.list().len(), 2);
    }

    #[test]
    fn an_empty_or_discarded_dictation_leaves_nothing() {
        let recordings = recordings();
        assert_eq!(recordings.writer().unwrap().finish(""), None);
        write(&recordings, &[0.1; 1600]).discard();
        assert!(recordings.list().is_empty() && recordings.recover_interrupted().is_empty());
    }

    #[test]
    fn interrupted_dictations_are_recovered_once() {
        let recordings = recordings();
        std::mem::forget(write(&recordings, &[0.1; 16_000])); // a crash: nothing was finished
        let recovered = recordings.recover_interrupted();
        assert!(matches!(&recovered[..], [path] if path.to_str().unwrap().ends_with("_recupere.wav")));
        assert!(recordings.recover_interrupted().is_empty());
        assert_eq!(recordings.list()[0].seconds, 1.0);
    }

    #[test]
    fn only_the_last_thirty_are_kept() {
        let recordings = recordings();
        fs::create_dir_all(recordings.dir()).unwrap();
        for i in 0..35 {
            fs::write(recordings.dir().join(format!("2026-01-01_10-00-{i:02}.wav")), wav_header(0)).unwrap();
        }
        let newest = write(&recordings, &[0.1; 1600]).finish("").unwrap();
        let list = recordings.list();
        assert_eq!((list.len(), &list[0].path), (KEPT, &newest));
        assert!(list.iter().all(|r| !r.path.ends_with("2026-01-01_10-00-00.wav")));
    }
}
