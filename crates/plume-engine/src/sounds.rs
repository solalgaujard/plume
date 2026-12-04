//! The small sounds of a dictation (start, stop, cancel), generated: no file to ship.

use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sound {
    Start,
    Stop,
    Cancel,
}

impl Sound {
    /// Start and end frequency in Hz, duration in seconds.
    fn shape(self) -> (f64, f64, f64) {
        match self {
            Sound::Start => (660.0, 990.0, 0.075),
            Sound::Stop => (990.0, 660.0, 0.075),
            Sound::Cancel => (440.0, 330.0, 0.09),
        }
    }
}

/// A short glide between two notes, with a soft attack and release.
pub fn blip(sound: Sound, rate: u32) -> Vec<f32> {
    let (from, to, seconds) = sound.shape();
    let n = (rate as f64 * seconds) as usize;
    let mut phase = 0.0f64;
    (0..n)
        .map(|i| {
            let t = i as f64 / n as f64;
            phase += 2.0 * std::f64::consts::PI * (from + (to - from) * t) / rate as f64;
            let envelope = (std::f64::consts::PI * t).sin().powi(2);
            (phase.sin() * envelope * 0.16) as f32
        })
        .collect()
}

/// Plays a sound on the default output, without blocking the caller. Silent if there is no output.
pub fn play(sound: Sound) {
    std::thread::spawn(move || {
        let host = cpal::default_host();
        let Some(device) = host.default_output_device() else { return };
        let Ok(config) = device.default_output_config() else { return };
        if config.sample_format() != cpal::SampleFormat::F32 {
            return; // every desktop output mixes in float; anything else is not worth a converter
        }
        let channels = config.channels() as usize;
        let samples = blip(sound, config.sample_rate());
        let seconds = samples.len() as f64 / config.sample_rate() as f64;
        let mut position = 0usize;
        let stream = device.build_output_stream(
            config.into(),
            move |out: &mut [f32], _: &cpal::OutputCallbackInfo| {
                for frame in out.chunks_mut(channels) {
                    let value = samples.get(position).copied().unwrap_or(0.0);
                    position += 1;
                    frame.fill(value);
                }
            },
            |_| {},
            None,
        );
        if let Ok(stream) = stream {
            if stream.play().is_ok() {
                std::thread::sleep(Duration::from_secs_f64(seconds + 0.12));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blips_are_short_quiet_and_fade_at_both_ends() {
        for sound in [Sound::Start, Sound::Stop, Sound::Cancel] {
            let s = blip(sound, 44_100);
            assert!(s.len() > 3000 && s.len() < 4500);
            assert!(s.iter().all(|v| v.abs() <= 0.16));
            assert!(s[0].abs() < 0.001 && s[s.len() - 1].abs() < 0.001);
        }
    }
}
