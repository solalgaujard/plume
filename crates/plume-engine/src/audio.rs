//! Microphone capture, converted on the fly to what the models read: 16 kHz, mono.
//!
//! The system calls the microphone's callback on a thread that must never wait: a lock, a disk write or a page of
//! memory to find, and the sound of that moment is lost. So the callback only copies the sound into a buffer
//! reserved beforehand, and a thread of ours does the rest.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, Sample, SampleFormat, SizedSample, StreamInstant};
use plume_speech::SAMPLE_RATE;
use rtrb::{Consumer, Producer, RingBuffer};

use crate::resample::{downmix, Resampler};
use crate::EngineError;

/// Sound the buffer can hold while our thread is kept waiting, in seconds.
const BUFFERED: usize = 10;
/// How often our thread empties the buffer.
const PACE: Duration = Duration::from_millis(10);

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

type OnSamples = Box<dyn FnMut(Vec<f32>) + Send>;
type OnLevel = Box<dyn FnMut(f32) + Send>;

/// A microphone in use. Dropping it closes the microphone.
pub struct Recorder {
    opened: Receiver<Result<(), EngineError>>,
    listeners: Sender<(OnSamples, OnLevel)>,
    stop: Sender<()>,
    /// Receives the seconds of sound the microphone lost, once everything it caught has been delivered.
    finished: Receiver<f64>,
}

impl Recorder {
    /// Opens the microphone (`device_id` from the settings, or the system's) and returns at once: the sound is kept
    /// from the first moment, even if `deliver` comes a little later.
    pub fn open(device_id: Option<String>) -> Recorder {
        Recorder::start(move || open_microphone(device_id.as_deref()))
    }

    /// Plays a WAV file at the pace of a microphone, then silence. For tests, on machines without a microphone.
    pub fn open_file(path: &Path) -> Recorder {
        let path = path.to_path_buf();
        Recorder::start(move || play_file(&path))
    }

    fn start(open: impl FnOnce() -> Result<Input, EngineError> + Send + 'static) -> Recorder {
        let (opened_tx, opened) = mpsc::channel();
        let (listeners, listeners_rx) = mpsc::channel();
        let (stop, stop_rx) = mpsc::channel();
        let (finished_tx, finished) = mpsc::channel();
        // The thread that opens the microphone keeps it: on macOS a stream cannot change thread.
        std::thread::spawn(move || {
            let input = match open() {
                Ok(input) => input,
                Err(error) => return drop(opened_tx.send(Err(error))),
            };
            let _ = opened_tx.send(Ok(()));
            let Ok((on_samples, on_level)) = listeners_rx.recv() else { return };
            let mut reader = Reader::new(input, on_samples, on_level);
            while let Err(RecvTimeoutError::Timeout) = stop_rx.recv_timeout(PACE) {
                reader.read();
            }
            std::thread::sleep(PACE); // the last block is still on its way
            reader.read();
            let _ = finished_tx.send(reader.input.lost.seconds());
            // `reader` closes the microphone here, which can take a while: nobody waits for it.
        });
        Recorder { opened, listeners, stop, finished }
    }

    /// Waits until the microphone is open, then sends each block of sound to `on_samples` and, ten times a second,
    /// its loudness (0 to 1) to `on_level`.
    pub fn deliver(&self, on_samples: impl FnMut(Vec<f32>) + Send + 'static, on_level: impl FnMut(f32) + Send + 'static) -> Result<(), EngineError> {
        self.opened
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or_else(|_| Err(EngineError::Audio("the microphone did not start in time".into())))?;
        let _ = self.listeners.send((Box::new(on_samples), Box::new(on_level)));
        Ok(())
    }

    /// Stops, once all the sound caught so far has been delivered. Returns the seconds the microphone lost.
    pub fn stop(&self) -> f64 {
        let _ = self.stop.send(());
        self.finished.recv_timeout(Duration::from_secs(2)).unwrap_or(0.0)
    }
}

/// Where the sound comes from, as the system gives it.
struct Input {
    buffer: Consumer<f32>,
    channels: usize,
    rate: u32,
    lost: Arc<Lost>,
    /// The open microphone.
    _stream: Option<cpal::Stream>,
}

/// Sound that never reached the buffer, in microseconds.
#[derive(Default)]
struct Lost(AtomicU64);

impl Lost {
    fn add(&self, time: Duration) {
        self.0.fetch_add(time.as_micros() as u64, Ordering::Relaxed);
    }

    fn seconds(&self) -> f64 {
        self.0.load(Ordering::Relaxed) as f64 / 1e6
    }
}

/// A buffer whose memory is already there: written once, so that the first use of a page never waits for the system.
fn buffer(samples: usize) -> (Producer<f32>, Consumer<f32>) {
    let (mut producer, mut consumer) = RingBuffer::new(samples);
    if let Ok(all) = producer.write_chunk(samples) {
        all.commit_all();
    }
    if let Ok(all) = consumer.read_chunk(samples) {
        all.commit_all();
    }
    (producer, consumer)
}

fn open_microphone(device_id: Option<&str>) -> Result<Input, EngineError> {
    let host = cpal::default_host();
    // A microphone that was unplugged since it was chosen: the system's instead.
    let device = device_id
        .and_then(|id| id.parse().ok())
        .and_then(|id| host.device_by_id(&id))
        .or_else(|| host.default_input_device())
        .ok_or(EngineError::NoInput)?;
    let config = device.default_input_config().map_err(|e| EngineError::Audio(e.to_string()))?;
    let (channels, rate) = (config.channels() as usize, config.sample_rate());
    if channels == 0 || rate == 0 {
        return Err(EngineError::NoInput);
    }
    let (producer, consumer) = buffer(BUFFERED * rate as usize * channels);
    let lost = Arc::new(Lost::default());
    let callback = Callback { buffer: producer, channels, rate, due: None, lost: lost.clone() };
    let stream = match config.sample_format() {
        SampleFormat::F32 => callback.listen::<f32>(&device, config.into()),
        SampleFormat::I16 => callback.listen::<i16>(&device, config.into()),
        SampleFormat::U16 => callback.listen::<u16>(&device, config.into()),
        SampleFormat::I32 => callback.listen::<i32>(&device, config.into()),
        SampleFormat::I8 => callback.listen::<i8>(&device, config.into()),
        other => Err(EngineError::Audio(format!("unsupported sample format {other}"))),
    }?;
    stream.play().map_err(|e| EngineError::Audio(e.to_string()))?;
    Ok(Input { buffer: consumer, channels, rate, lost, _stream: Some(stream) })
}

/// What runs on the system's audio thread. No lock, no allocation, no system call.
struct Callback {
    buffer: Producer<f32>,
    channels: usize,
    rate: u32,
    /// When the next block should start.
    due: Option<StreamInstant>,
    lost: Arc<Lost>,
}

impl Callback {
    fn listen<T: SizedSample>(mut self, device: &cpal::Device, config: cpal::StreamConfig) -> Result<cpal::Stream, EngineError>
    where
        f32: FromSample<T>,
    {
        device
            .build_input_stream(
                config,
                move |data: &[T], info: &cpal::InputCallbackInfo| self.take(data, info.timestamp().callback),
                // Overruns are reported on the audio thread, and already counted by `take`.
                |error| {
                    if error.kind() != ErrorKind::Xrun {
                        log::warn!("microphone: {error}");
                    }
                },
                None,
            )
            .map_err(|e| EngineError::Audio(e.to_string()))
    }

    fn take<T: SizedSample>(&mut self, data: &[T], at: StreamInstant)
    where
        f32: FromSample<T>,
    {
        let lasts = |samples: usize| Duration::from_secs_f64(samples as f64 / self.channels as f64 / f64::from(self.rate));
        // Between two blocks that follow each other there is nothing. A few milliseconds are only jitter.
        if let Some(hole) = self.due.and_then(|due| at.checked_duration_since(due)).filter(|hole| *hole > Duration::from_millis(3)) {
            self.lost.add(hole);
        }
        self.due = at.checked_add(lasts(data.len()));
        let room = data.len().min(self.buffer.slots());
        if let Ok(chunk) = self.buffer.write_chunk_uninit(room) {
            chunk.fill_from_iter(data.iter().map(|s| f32::from_sample(*s)));
        }
        if room < data.len() {
            self.lost.add(lasts(data.len() - room));
        }
    }
}

fn play_file(path: &Path) -> Result<Input, EngineError> {
    let mut samples = load_wav_16k(path)?.into_iter();
    let (mut producer, consumer) = buffer(BUFFERED * SAMPLE_RATE);
    std::thread::spawn(move || {
        while !producer.is_abandoned() {
            std::thread::sleep(PACE);
            for _ in 0..SAMPLE_RATE / 100 {
                let _ = producer.push(samples.next().unwrap_or(0.0));
            }
        }
    });
    Ok(Input { buffer: consumer, channels: 1, rate: SAMPLE_RATE as u32, lost: Arc::default(), _stream: None })
}

/// Empties the buffer: converts the sound and hands it over.
struct Reader {
    input: Input,
    resampler: Resampler,
    meter: LevelMeter,
    on_samples: OnSamples,
    on_level: OnLevel,
}

impl Reader {
    fn new(input: Input, on_samples: OnSamples, on_level: OnLevel) -> Reader {
        Reader { resampler: Resampler::new(input.rate, SAMPLE_RATE as u32), meter: LevelMeter::default(), input, on_samples, on_level }
    }

    fn read(&mut self) {
        let ready = self.input.buffer.slots();
        let Ok(chunk) = self.input.buffer.read_chunk(ready - ready % self.input.channels) else { return };
        let (first, second) = chunk.as_slices();
        let interleaved = [first, second].concat();
        chunk.commit_all();
        let samples = self.resampler.process(&downmix(&interleaved, self.input.channels));
        if samples.is_empty() {
            return;
        }
        if let Some(level) = self.meter.feed(&samples) {
            (self.on_level)(level);
        }
        (self.on_samples)(samples);
    }
}

/// Loudness between 0 and 1, for the wave of the pill: -55 dB reads as silence, -13 dB as full.
fn level_of(rms: f32) -> f32 {
    let db = 20.0 * rms.max(1e-6).log10();
    ((db + 55.0) / 42.0).clamp(0.0, 1.0)
}

/// One loudness for every tenth of a second of sound, whatever the size of the blocks. Each one moves the wave of the
/// pill by one bar, so this is also the speed of the wave.
#[derive(Default)]
struct LevelMeter {
    squares: f64,
    count: usize,
}

impl LevelMeter {
    const WINDOW: usize = SAMPLE_RATE / 10;

    /// Takes a block; returns the loudness of a tenth of a second when the block completes one.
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

/// Reads a WAV file of any rate and channel count, as 16 kHz mono. It is converted second by second: a meeting of two hours
/// takes gigabytes before.
pub fn load_wav_16k(path: &Path) -> Result<Vec<f32>, EngineError> {
    let mut reader = hound::WavReader::open(path).map_err(|e| EngineError::Audio(format!("{}: {e}", path.display())))?;
    let (spec, frames) = (reader.spec(), reader.duration() as usize);
    let (rate, channels) = (spec.sample_rate as usize, spec.channels as usize);
    let mut samples: Box<dyn Iterator<Item = f32>> = match spec.sample_format {
        hound::SampleFormat::Float => Box::new(reader.samples::<f32>().filter_map(Result::ok)),
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1i64 << (spec.bits_per_sample - 1)) as f32;
            Box::new(reader.samples::<i32>().filter_map(Result::ok).map(move |s| s as f32 * scale))
        }
    };
    let mut resampler = Resampler::new(spec.sample_rate, SAMPLE_RATE as u32);
    let mut out = Vec::with_capacity(frames * SAMPLE_RATE / rate.max(1) + SAMPLE_RATE);
    loop {
        let second: Vec<f32> = samples.by_ref().take(rate * channels).collect();
        if second.is_empty() {
            out.extend(resampler.finish());
            return Ok(out);
        }
        out.extend(resampler.process(&downmix(&second, channels)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::time::Instant;

    fn level(samples: &[f32]) -> f32 {
        level_of((samples.iter().map(|v| v * v).sum::<f32>() / samples.len() as f32).sqrt())
    }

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
        let sound: Vec<f32> = (0..SAMPLE_RATE).map(|i| if i < 8000 { 0.2 } else { 0.01 }).collect();
        for block in [160, 320, 480, 441, 1600] {
            let mut meter = LevelMeter::default();
            let levels: Vec<f32> = sound.chunks(block).filter_map(|c| meter.feed(c)).collect();
            assert_eq!(levels.len(), 10, "blocks of {block}");
            for (i, got) in levels.iter().enumerate() {
                let want = level(&sound[i * 1600..(i + 1) * 1600]);
                assert!((got - want).abs() < 1e-4, "blocks of {block}, window {i}: {got} against {want}");
            }
        }
    }

    /// The system's side and ours, without a microphone: stereo at 48 kHz, a buffer of `samples`.
    fn pair(samples: usize) -> (Callback, Input) {
        let (producer, consumer) = buffer(samples);
        let lost = Arc::new(Lost::default());
        (
            Callback { buffer: producer, channels: 2, rate: 48_000, due: None, lost: lost.clone() },
            Input { buffer: consumer, channels: 2, rate: 48_000, lost, _stream: None },
        )
    }

    fn at(millis: u64) -> StreamInstant {
        StreamInstant::new(1 + millis / 1000, (millis % 1000) as u32 * 1_000_000)
    }

    #[test]
    fn the_sound_goes_through_the_buffer_and_comes_out_converted() {
        let (mut callback, input) = pair(96_000);
        let got = Arc::new(Mutex::new(Vec::new()));
        let sink = got.clone();
        let mut reader = Reader::new(input, Box::new(move |s| sink.lock().unwrap().extend(s)), Box::new(|_| {}));
        // One second in blocks of ten milliseconds, read every third block.
        for block in 0..100 {
            callback.take(&[0.25f32; 960], at(block * 10));
            if block % 3 == 0 {
                reader.read();
            }
        }
        reader.read();
        let got = got.lock().unwrap();
        assert!((15_900..=16_000).contains(&got.len()), "{}", got.len());
        assert!((got[8000] - 0.25).abs() < 0.01);
        assert_eq!(reader.input.lost.seconds(), 0.0);
    }

    #[test]
    fn what_the_microphone_loses_is_measured() {
        let (mut callback, input) = pair(96_000);
        callback.take(&[0.0f32; 960], at(0));
        callback.take(&[0.0f32; 960], at(11)); // a millisecond of jitter
        callback.take(&[0.0f32; 960], at(321)); // 300 ms late
        assert!((input.lost.seconds() - 0.3).abs() < 0.001, "{}", input.lost.seconds());

        // A buffer that nobody empties: what does not fit is lost, and counted.
        let (mut callback, input) = pair(1920);
        for block in 0..5 {
            callback.take(&[0.0f32; 960], at(block * 10));
        }
        assert!((input.lost.seconds() - 0.03).abs() < 0.001, "{}", input.lost.seconds());
    }

    fn wav(name: &str, channels: u16, sample_rate: u32, frames: usize) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("plume-{name}-{}.wav", std::process::id()));
        let spec = hound::WavSpec { channels, sample_rate, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut writer = hound::WavWriter::create(&path, spec).unwrap();
        for _ in 0..frames * channels as usize {
            writer.write_sample(8192i16).unwrap();
        }
        writer.finalize().unwrap();
        path
    }

    #[test]
    fn a_file_plays_like_a_microphone_and_nothing_said_before_stop_is_missing() {
        let recorder = Recorder::open_file(&wav("feed", 1, 16_000, 3200)); // 0.2 s
        // The listeners come late, as in the app: the first sounds wait for them.
        std::thread::sleep(Duration::from_millis(100));
        let got = Arc::new(Mutex::new(Vec::new()));
        let sink = got.clone();
        recorder.deliver(move |s| sink.lock().unwrap().extend(s), |_| {}).unwrap();
        let started = Instant::now();
        while got.lock().unwrap().len() <= 3200 {
            assert!(started.elapsed() < Duration::from_secs(10), "the file does not play");
            std::thread::sleep(PACE);
        }
        assert_eq!(recorder.stop(), 0.0);
        let samples = got.lock().unwrap();
        assert!(samples[..3200].iter().all(|sample| (sample - 0.25).abs() < 0.01));
        assert!(samples[3200..].iter().all(|sample| *sample == 0.0), "then silence");
    }

    #[test]
    fn a_missing_file_is_an_error() {
        assert!(Recorder::open_file(Path::new("nowhere.wav")).deliver(|_| {}, |_| {}).is_err());
    }

    #[test]
    fn a_wav_of_any_rate_is_loaded_at_16_khz() {
        let samples = load_wav_16k(&wav("load", 2, 48_000, 48_000)).unwrap();
        assert!((samples.len() as i64 - 16_000).abs() < 60);
        assert!((samples[8000] - 0.25).abs() < 0.01);
    }
}
