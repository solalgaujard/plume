//! The audio of every dictation is written to disk while the person speaks: a crash or a failed
//! transcription never loses five minutes of speech. The last thirty are kept and can be transcribed again.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use plume_core::date::{Calendar, Timestamp};

const SAMPLE_RATE: u32 = 16_000;
/// Bytes per second of the files: 16-bit mono at 16 kHz.
const BYTES_PER_SECOND: f64 = 32_000.0;
const HEADER: u64 = 44;

#[derive(Clone)]
pub struct Recordings {
    dir: PathBuf,
    calendar: Calendar,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Recording {
    pub path: PathBuf,
    pub date: Timestamp,
    pub seconds: f64,
}

impl Recordings {
    pub const KEEP: usize = 30;

    /// `calendar` gives local time to the file names.
    pub fn new(dir: impl Into<PathBuf>, calendar: Calendar) -> Recordings {
        Recordings { dir: dir.into(), calendar }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn pending(&self) -> PathBuf {
        self.dir.join("en-cours.pcm")
    }

    /// `2026-12-04_23-09-52`, in local time.
    fn stamp(&self, date: Timestamp) -> String {
        let t = self.calendar.components(date);
        format!("{:04}-{:02}-{:02}_{:02}-{:02}-{:02}", t.year, t.month, t.day, t.hour, t.minute, t.second)
    }

    fn parse_stamp(&self, name: &str) -> Option<Timestamp> {
        let digits: Vec<i64> = name.get(..19)?.split(['-', '_']).map(|p| p.parse().ok()).collect::<Option<_>>()?;
        let [year, month, day, hour, minute, second] = digits[..] else { return None };
        Some(self.calendar.date(year, month, day, hour, minute).adding(second as f64))
    }

    /// Starts writing a dictation. `None` when the file cannot be opened (the dictation goes on without a copy).
    pub fn writer(&self) -> Option<Writer> {
        fs::create_dir_all(&self.dir).ok()?;
        match File::create(self.pending()) {
            Ok(file) => Some(Writer { recordings: self.clone(), file: Some(file), started: Timestamp::now() }),
            Err(error) => {
                log::error!("the safety recording could not be opened: {error}");
                None
            }
        }
    }

    /// Turns the PCM in progress into a dated WAV file, then keeps only the most recent ones.
    fn wrap_pending(&self, date: Timestamp, suffix: &str) -> Option<PathBuf> {
        let pending = self.pending();
        let pcm = fs::read(&pending).unwrap_or_default();
        if pcm.is_empty() {
            let _ = fs::remove_file(&pending);
            return None;
        }
        let path = self.dir.join(format!("{}{suffix}.wav", self.stamp(date)));
        let mut wav = wav_header(pcm.len() as u32);
        wav.extend_from_slice(&pcm);
        if let Err(error) = fs::write(&path, &wav) {
            // The audio stays in `en-cours.pcm`: it is picked up again at the next start.
            log::error!("recording not written ({}): {error}", path.display());
            return None;
        }
        let _ = fs::remove_file(&pending);
        self.prune();
        Some(path)
    }

    /// At start-up: a dictation interrupted by a crash or a shutdown becomes a recording that can be recovered.
    pub fn recover_interrupted(&self) -> Option<PathBuf> {
        let modified = fs::metadata(self.pending()).ok()?.modified().ok()?;
        let unix = modified.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_secs_f64();
        self.wrap_pending(Timestamp::from_unix(unix), "_recupere")
    }

    /// The recordings kept, most recent first.
    pub fn list(&self) -> Vec<Recording> {
        let Ok(entries) = fs::read_dir(&self.dir) else { return Vec::new() };
        let mut items: Vec<Recording> = entries
            .filter_map(Result::ok)
            .filter(|e| e.path().extension().is_some_and(|x| x == "wav"))
            .filter_map(|e| {
                let path = e.path();
                let meta = e.metadata().ok()?;
                let name = path.file_stem()?.to_str()?.to_string();
                let date = self.parse_stamp(&name).or_else(|| {
                    let unix = meta.modified().ok()?.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_secs_f64();
                    Some(Timestamp::from_unix(unix))
                })?;
                Some(Recording { path, date, seconds: meta.len().saturating_sub(HEADER) as f64 / BYTES_PER_SECOND })
            })
            .collect();
        items.sort_by(|a, b| b.date.unix().total_cmp(&a.date.unix()));
        items
    }

    fn prune(&self) {
        for old in self.list().into_iter().skip(Self::KEEP) {
            let _ = fs::remove_file(old.path);
        }
    }
}

/// Header of a 16-bit mono PCM file at 16 kHz.
fn wav_header(data_bytes: u32) -> Vec<u8> {
    let mut h = Vec::with_capacity(44);
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    h.extend_from_slice(b"WAVEfmt ");
    h.extend_from_slice(&16u32.to_le_bytes());
    h.extend_from_slice(&1u16.to_le_bytes()); // PCM
    h.extend_from_slice(&1u16.to_le_bytes()); // mono
    h.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    h.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    h.extend_from_slice(&2u16.to_le_bytes());
    h.extend_from_slice(&16u16.to_le_bytes());
    h.extend_from_slice(b"data");
    h.extend_from_slice(&data_bytes.to_le_bytes());
    h
}

/// Writes the 16-bit PCM as it comes; at the end, makes a dated WAV file of it.
pub struct Writer {
    recordings: Recordings,
    file: Option<File>,
    started: Timestamp,
}

impl Writer {
    pub fn append(&mut self, samples: &[f32]) {
        let Some(file) = self.file.as_mut() else { return };
        let mut bytes = Vec::with_capacity(samples.len() * 2);
        for v in samples {
            bytes.extend_from_slice(&((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
        }
        let _ = file.write_all(&bytes);
    }

    /// `suffix` is added to the name of the file kept ("_annulee" for a cancelled dictation).
    pub fn finish(mut self, suffix: &str) -> Option<PathBuf> {
        self.file.take();
        self.recordings.wrap_pending(self.started, suffix)
    }

    pub fn discard(mut self) {
        self.file.take();
        let _ = fs::remove_file(self.recordings.pending());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("plume-rec-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_dictation_becomes_a_readable_wav() {
        let rec = Recordings::new(folder("wav"), Calendar::utc());
        let mut w = rec.writer().unwrap();
        w.append(&vec![0.5; 16_000]);
        w.append(&vec![-2.0; 8_000]); // clipped, not wrapped
        let path = w.finish("").unwrap();
        let samples = crate::audio::load_wav_16k(&path).unwrap();
        assert_eq!(samples.len(), 24_000);
        assert!((samples[0] - 0.5).abs() < 0.001);
        assert!((samples[20_000] + 1.0).abs() < 0.001);
        let list = rec.list();
        assert_eq!(list.len(), 1);
        assert!((list[0].seconds - 1.5).abs() < 0.001);
        assert!(!rec.pending().exists());
    }

    #[test]
    fn a_cancelled_dictation_keeps_its_suffix_and_an_empty_one_leaves_nothing() {
        let rec = Recordings::new(folder("suffix"), Calendar::utc());
        let mut w = rec.writer().unwrap();
        w.append(&[0.1; 1600]);
        let path = w.finish("_annulee").unwrap();
        assert!(path.file_name().unwrap().to_str().unwrap().ends_with("_annulee.wav"));
        assert!(rec.writer().unwrap().finish("").is_none());
        assert_eq!(rec.list().len(), 1);
    }

    #[test]
    fn discard_leaves_nothing() {
        let rec = Recordings::new(folder("discard"), Calendar::utc());
        let mut w = rec.writer().unwrap();
        w.append(&[0.1; 1600]);
        w.discard();
        assert!(rec.list().is_empty());
        assert!(!rec.pending().exists());
    }

    #[test]
    fn an_interrupted_dictation_is_recovered() {
        let rec = Recordings::new(folder("crash"), Calendar::utc());
        let mut w = rec.writer().unwrap();
        w.append(&[0.1; 16_000]);
        std::mem::forget(w); // the app crashed: nothing was finished
        let path = rec.recover_interrupted().unwrap();
        assert!(path.to_str().unwrap().ends_with("_recupere.wav"));
        assert!(rec.recover_interrupted().is_none());
    }

    #[test]
    fn only_the_last_thirty_are_kept() {
        let rec = Recordings::new(folder("prune"), Calendar::utc());
        fs::create_dir_all(rec.dir()).unwrap();
        for i in 0..35 {
            let mut wav = wav_header(2);
            wav.extend_from_slice(&[0, 0]);
            fs::write(rec.dir().join(format!("2026-01-01_10-00-{i:02}.wav")), wav).unwrap();
        }
        let mut w = rec.writer().unwrap();
        w.append(&[0.1; 1600]);
        w.finish("").unwrap();
        let list = rec.list();
        assert_eq!(list.len(), Recordings::KEEP);
        // The newest is the one just written, the oldest ones are gone.
        assert!(list.iter().all(|r| !r.path.to_str().unwrap().ends_with("10-00-00.wav")));
    }

    #[test]
    fn dates_come_from_the_file_name() {
        let rec = Recordings::new(folder("stamp"), Calendar::fixed(7200));
        let t = rec.parse_stamp("2026-12-04_23-09-52_annulee").unwrap();
        assert_eq!(rec.stamp(t), "2026-12-04_23-09-52");
        assert!(rec.parse_stamp("notes").is_none());
    }
}
