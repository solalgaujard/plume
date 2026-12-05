//! Microphone capture, converted on the fly to 16 kHz mono f32 (what Whisper reads).
//!
//! The stream lives on its own thread: on macOS an audio stream cannot move between threads, and the app
//! starts and stops recordings from wherever a key press lands.

use std::path::Path;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample};

use crate::resample::{downmix, resample_all, Resampler};
use crate::EngineError;

pub const SAMPLE_RATE: u32 = 16_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputDevice {
    /// Stable identifier, stored in the settings.
    pub id: String,
    pub name: String,
}

/// The microphones of this machine. Empty when none is plugged in or when the system denies access.
pub fn input_devices() -> Vec<InputDevice> {
    let host = cpal::default_host();
    let Ok(devices) = host.input_devices() else { return Vec::new() };
    devices
        .filter_map(|device| {
            let id = device.id().ok()?.to_string();
            let name = device.description().ok()?.name().to_string();
            Some(InputDevice { id, name })
        })
        .collect()
}

/// A recording in progress. Dropping it stops the microphone.
pub struct Recorder {
    stop: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Recorder {
    /// Opens the microphone (`device_id` from the settings, or the system default) and starts capturing.
    /// Both callbacks run on the audio thread: `on_samples` with each converted block, `on_level` with a
    /// level between 0 and 1. They must return quickly.
    pub fn start(
        device_id: Option<&str>,
        on_samples: impl FnMut(Vec<f32>) + Send + 'static,
        on_level: impl FnMut(f32) + Send + 'static,
    ) -> Result<Recorder, EngineError> {
        let wanted = device_id.map(str::to_string);
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), EngineError>>();
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("plume-microphone".into())
            .spawn(move || match open(wanted.as_deref(), on_samples, on_level) {
                Ok(stream) => {
                    let _ = ready_tx.send(Ok(()));
                    // Keep the stream alive until `stop` (or until the recorder is dropped).
                    let _ = stop_rx.recv();
                    drop(stream);
                }
                Err(error) => {
                    let _ = ready_tx.send(Err(error));
                }
            })
            .map_err(EngineError::Io)?;
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(Recorder { stop: Some(stop_tx), thread: Some(thread) }),
            Ok(Err(error)) => Err(error),
            Err(_) => Err(EngineError::Audio("the microphone did not start in time".into())),
        }
    }

    /// Plays a WAV file into the callbacks at the pace of a microphone, instead of opening one. For tests on
    /// machines without a microphone (continuous integration) and for end-to-end checks of a dictation.
    pub fn start_from_file(
        path: &Path,
        mut on_samples: impl FnMut(Vec<f32>) + Send + 'static,
        mut on_level: impl FnMut(f32) + Send + 'static,
    ) -> Result<Recorder, EngineError> {
        let samples = load_wav_16k(path)?;
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let thread = std::thread::Builder::new()
            .name("plume-file-microphone".into())
            .spawn(move || {
                // Blocks of 20 ms, like a sound card. After the file, silence until stopped.
                let block = SAMPLE_RATE as usize / 50;
                let mut position = 0;
                let mut meter = LevelMeter::default();
                loop {
                    match stop_rx.recv_timeout(Duration::from_millis(20)) {
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        _ => return,
                    }
                    let end = (position + block).min(samples.len());
                    let mut chunk = samples[position..end].to_vec();
                    chunk.resize(block, 0.0);
                    position = end;
                    if let Some(level) = meter.feed(&chunk) {
                        on_level(level);
                    }
                    on_samples(chunk);
                }
            })
            .map_err(EngineError::Io)?;
        Ok(Recorder { stop: Some(stop_tx), thread: Some(thread) })
    }

    pub fn stop(mut self) {
        self.shut_down();
    }

    fn shut_down(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.shut_down();
    }
}

fn open(
    device_id: Option<&str>,
    on_samples: impl FnMut(Vec<f32>) + Send + 'static,
    on_level: impl FnMut(f32) + Send + 'static,
) -> Result<cpal::Stream, EngineError> {
    let host = cpal::default_host();
    // A microphone that was unplugged since it was chosen: fall back to the system default.
    let device = device_id
        .and_then(|id| id.parse().ok())
        .and_then(|id| host.device_by_id(&id))
        .or_else(|| host.default_input_device())
        .ok_or(EngineError::NoInput)?;
    let config = device.default_input_config().map_err(|e| EngineError::Audio(e.to_string()))?;
    let channels = config.channels() as usize;
    let rate = config.sample_rate();
    if channels == 0 || rate == 0 {
        return Err(EngineError::NoInput);
    }
    let format = config.sample_format();
    let converter = Converter { channels, resampler: Resampler::new(rate, SAMPLE_RATE), meter: LevelMeter::default(), on_samples, on_level };
    let stream = match format {
        SampleFormat::F32 => build::<f32, _, _>(&device, config.into(), converter),
        SampleFormat::I16 => build::<i16, _, _>(&device, config.into(), converter),
        SampleFormat::U16 => build::<u16, _, _>(&device, config.into(), converter),
        SampleFormat::I32 => build::<i32, _, _>(&device, config.into(), converter),
        SampleFormat::I8 => build::<i8, _, _>(&device, config.into(), converter),
        other => Err(EngineError::Audio(format!("unsupported sample format {other}"))),
    }?;
    stream.play().map_err(|e| EngineError::Audio(e.to_string()))?;
    Ok(stream)
}

struct Converter<S, L> {
    channels: usize,
    resampler: Resampler,
    meter: LevelMeter,
    on_samples: S,
    on_level: L,
}

impl<S: FnMut(Vec<f32>), L: FnMut(f32)> Converter<S, L> {
    fn feed(&mut self, interleaved: &[f32]) {
        let samples = self.resampler.process(&downmix(interleaved, self.channels));
        if samples.is_empty() {
            return;
        }
        if let Some(level) = self.meter.feed(&samples) {
            (self.on_level)(level);
        }
        (self.on_samples)(samples);
    }
}

fn build<T, S, L>(device: &cpal::Device, config: cpal::StreamConfig, mut converter: Converter<S, L>) -> Result<cpal::Stream, EngineError>
where
    T: SizedSample,
    f32: FromSample<T>,
    S: FnMut(Vec<f32>) + Send + 'static,
    L: FnMut(f32) + Send + 'static,
{
    let mut scratch: Vec<f32> = Vec::new();
    device
        .build_input_stream(
            config,
            move |data: &[T], _: &cpal::InputCallbackInfo| {
                scratch.clear();
                scratch.extend(data.iter().map(|s| f32::from_sample(*s)));
                converter.feed(&scratch);
            },
            |error| log::warn!("microphone stream: {error}"),
            None,
        )
        .map_err(|e| EngineError::Audio(e.to_string()))
}

/// Root mean square of a block.
pub fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples.iter().map(|v| v * v).sum::<f32>() / samples.len() as f32).sqrt()
}

/// Loudness of a block between 0 and 1, for the wave of the pill: -55 dB reads as silence, -13 dB as full.
pub fn level(samples: &[f32]) -> f32 {
    level_of(rms(samples))
}

fn level_of(rms: f32) -> f32 {
    let db = 20.0 * rms.max(1e-6).log10();
    ((db + 55.0) / 42.0).clamp(0.0, 1.0)
}

/// The pace of the wave of the pill: one level for every tenth of a second of sound, whatever the size of the
/// blocks the sound card delivers (a few milliseconds each). Each level moves the wave by one bar, so this pace
/// is the speed at which the wave crosses the pill: 22 bars in 2.2 seconds, as in the Mac app Plume comes from,
/// whose microphone delivered tenths of a second.
#[derive(Default)]
struct LevelMeter {
    squares: f64,
    count: usize,
}

impl LevelMeter {
    const WINDOW: usize = SAMPLE_RATE as usize / 10;

    /// Takes a block; returns the loudness of the window when the block completes one. Windows are exactly a
    /// tenth of a second: a block that straddles two of them is shared between them.
    fn feed(&mut self, samples: &[f32]) -> Option<f32> {
        let mut done = None;
        let mut rest = samples;
        while !rest.is_empty() {
            let (now, later) = rest.split_at(rest.len().min(Self::WINDOW - self.count));
            self.squares += now.iter().map(|v| f64::from(*v) * f64::from(*v)).sum::<f64>();
            self.count += now.len();
            if self.count == Self::WINDOW {
                done = Some(level_of((self.squares / Self::WINDOW as f64).sqrt() as f32));
                *self = Self::default();
            }
            rest = later;
        }
        done
    }
}

/// Reads a WAV file of any rate and channel count and returns it as 16 kHz mono.
pub fn load_wav_16k(path: &Path) -> Result<Vec<f32>, EngineError> {
    let mut reader = hound::WavReader::open(path).map_err(|e| EngineError::Audio(format!("{}: {e}", path.display())))?;
    let spec = reader.spec();
    let interleaved: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().filter_map(Result::ok).collect(),
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1i64 << (spec.bits_per_sample - 1)) as f32;
            reader.samples::<i32>().filter_map(Result::ok).map(|s| s as f32 * scale).collect()
        }
    };
    let mono = downmix(&interleaved, spec.channels as usize);
    Ok(if spec.sample_rate == SAMPLE_RATE { mono } else { resample_all(&mono, spec.sample_rate, SAMPLE_RATE) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_maps_silence_and_full_scale() {
        assert_eq!(level(&[0.0; 160]), 0.0);
        assert_eq!(level(&[1.0; 160]), 1.0);
        let quiet = level(&[0.01; 160]); // -40 dB
        assert!((quiet - 15.0 / 42.0).abs() < 0.01, "{quiet}");
    }

    #[test]
    fn the_wave_gets_one_level_per_tenth_of_a_second_whatever_the_block_size() {
        // One second of sound, loud for the first half and quiet for the second.
        let sound: Vec<f32> = (0..SAMPLE_RATE as usize).map(|i| if i < 8000 { 0.2 } else { 0.01 }).collect();
        for block in [160, 320, 480, 441, 1600] {
            let mut meter = LevelMeter::default();
            let levels: Vec<f32> = sound.chunks(block).filter_map(|c| meter.feed(c)).collect();
            assert_eq!(levels.len(), 10, "blocks of {block}");
            // Each level is the loudness of its own tenth of a second, as if it had come in one block.
            for (i, got) in levels.iter().enumerate() {
                let want = level(&sound[i * 1600..(i + 1) * 1600]);
                assert!((got - want).abs() < 1e-4, "blocks of {block}, window {i}: {got} against {want}");
            }
        }
    }

    #[test]
    fn converter_resamples_and_reports() {
        use std::sync::{Arc, Mutex};
        let got = Arc::new(Mutex::new(Vec::new()));
        let sink = got.clone();
        let mut c = Converter {
            channels: 2,
            resampler: Resampler::new(48_000, SAMPLE_RATE),
            meter: LevelMeter::default(),
            on_samples: move |s: Vec<f32>| sink.lock().unwrap().extend(s),
            on_level: |_| {},
        };
        // One second of stereo at 48 kHz, in blocks of 480 frames.
        for _ in 0..100 {
            c.feed(&[0.25f32; 960]);
        }
        let n = got.lock().unwrap().len();
        assert!((15_900..=16_000).contains(&n), "{n}");
    }

    #[test]
    fn a_file_is_played_at_the_pace_of_a_microphone() {
        use std::sync::{Arc, Mutex};
        let path = std::env::temp_dir().join(format!("plume-feed-{}.wav", std::process::id()));
        let spec = hound::WavSpec { channels: 1, sample_rate: 16_000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::create(&path, spec).unwrap();
        for _ in 0..3200 {
            w.write_sample(8192i16).unwrap(); // 0.2 s
        }
        w.finalize().unwrap();
        let got = Arc::new(Mutex::new(Vec::new()));
        let sink = got.clone();
        let recorder = Recorder::start_from_file(&path, move |s| sink.lock().unwrap().extend(s), |_| {}).unwrap();
        std::thread::sleep(Duration::from_millis(400));
        recorder.stop();
        let samples = got.lock().unwrap();
        // The 0.2 s of the file, then silence; real time, so well under a second of audio in 0.4 s.
        assert!(samples.len() >= 3200 && samples.len() < 16_000, "{}", samples.len());
        assert!((samples[100] - 0.25).abs() < 0.01);
        assert_eq!(*samples.last().unwrap(), 0.0);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn wav_round_trip_through_the_loader() {
        let path = std::env::temp_dir().join(format!("plume-audio-{}.wav", std::process::id()));
        let spec = hound::WavSpec { channels: 2, sample_rate: 48_000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::create(&path, spec).unwrap();
        for _ in 0..48_000 {
            w.write_sample(8192i16).unwrap();
            w.write_sample(8192i16).unwrap();
        }
        w.finalize().unwrap();
        let s = load_wav_16k(&path).unwrap();
        assert!((s.len() as i64 - 16_000).abs() < 60);
        assert!((s[8000] - 0.25).abs() < 0.01);
        let _ = std::fs::remove_file(path);
    }
}
