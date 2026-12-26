//! Streaming conversion of microphone audio to what Whisper reads: 16 kHz, mono, f32.
//!
//! A windowed-sinc resampler (Blackman window, 24 taps on each side), fed block by block. Microphones run at
//! 44.1 or 48 kHz; plain decimation would fold everything above 8 kHz back into the voice band.

use std::f64::consts::PI;

const HALF_TAPS: isize = 24;

pub struct Resampler {
    /// Input samples per output sample.
    step: f64,
    /// Low-pass cut-off relative to the input Nyquist frequency.
    cutoff: f64,
    /// Mono input not yet fully consumed, preceded by the history the filter needs.
    buffer: Vec<f32>,
    /// Position of the next output sample, in input samples from the start of `buffer`.
    position: f64,
}

impl Resampler {
    pub fn new(input_rate: u32, output_rate: u32) -> Self {
        let step = input_rate as f64 / output_rate as f64;
        Self {
            step,
            // Slightly below the output Nyquist frequency when downsampling; full band otherwise.
            cutoff: if step > 1.0 { 0.94 / step } else { 1.0 },
            buffer: vec![0.0; HALF_TAPS as usize],
            position: HALF_TAPS as f64,
        }
    }

    /// Feeds mono samples at the input rate; returns what can be produced at the output rate.
    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        if (self.step - 1.0).abs() < 1e-9 {
            return input.to_vec();
        }
        self.buffer.extend_from_slice(input);
        let mut out = Vec::with_capacity((input.len() as f64 / self.step) as usize + 2);
        // An output sample needs HALF_TAPS input samples after its position.
        while self.position + (HALF_TAPS as f64) < self.buffer.len() as f64 {
            out.push(self.sample_at(self.position));
            self.position += self.step;
        }
        // Drop what no later output can need.
        let keep_from = (self.position.floor() as isize - HALF_TAPS).max(0) as usize;
        if keep_from > 0 {
            self.buffer.drain(..keep_from);
            self.position -= keep_from as f64;
        }
        out
    }

    fn sample_at(&self, t: f64) -> f32 {
        let center = t.floor() as isize;
        let mut acc = 0.0f64;
        let mut norm = 0.0f64;
        for k in (center - HALF_TAPS + 1)..=(center + HALF_TAPS) {
            if k < 0 || k as usize >= self.buffer.len() {
                continue;
            }
            let x = t - k as f64;
            let w = sinc(x * self.cutoff) * blackman(x / HALF_TAPS as f64);
            acc += self.buffer[k as usize] as f64 * w;
            norm += w;
        }
        if norm.abs() < 1e-9 {
            0.0
        } else {
            (acc / norm) as f32
        }
    }
}

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-9 {
        1.0
    } else {
        (PI * x).sin() / (PI * x)
    }
}

/// Blackman window on [-1, 1].
fn blackman(x: f64) -> f64 {
    if x.abs() >= 1.0 {
        0.0
    } else {
        0.42 + 0.5 * (PI * x).cos() + 0.08 * (2.0 * PI * x).cos()
    }
}

/// Interleaved frames to mono, by averaging the channels.
pub fn downmix(interleaved: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return interleaved.to_vec();
    }
    interleaved.chunks_exact(channels).map(|frame| frame.iter().sum::<f32>() / channels as f32).collect()
}

/// Conversion of a whole file.
pub fn resample_all(mono: &[f32], input_rate: u32, output_rate: u32) -> Vec<f32> {
    if input_rate == output_rate {
        return mono.to_vec();
    }
    let mut r = Resampler::new(input_rate, output_rate);
    let mut out = r.process(mono);
    // Flush the tail the filter is still holding.
    out.extend(r.process(&vec![0.0; HALF_TAPS as usize * 2]));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f64, rate: u32, seconds: f64) -> Vec<f32> {
        (0..(rate as f64 * seconds) as usize).map(|i| (2.0 * PI * freq * i as f64 / rate as f64).sin() as f32).collect()
    }

    fn rms(s: &[f32]) -> f64 {
        (s.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / s.len().max(1) as f64).sqrt()
    }

    #[test]
    fn keeps_length_and_level_of_a_voice_band_tone() {
        for rate in [44_100u32, 48_000, 96_000, 22_050, 8_000] {
            let out = resample_all(&sine(440.0, rate, 1.0), rate, 16_000);
            assert!((out.len() as i64 - 16_000).abs() < 60, "{rate} Hz gave {} samples", out.len());
            let level = rms(&out[1000..15_000]);
            assert!((level - std::f64::consts::FRAC_1_SQRT_2).abs() < 0.02, "{rate} Hz: level {level}");
        }
    }

    #[test]
    fn removes_what_would_alias() {
        // 12 kHz cannot exist at 16 kHz: it must be filtered out, not folded back to 4 kHz.
        let out = resample_all(&sine(12_000.0, 48_000, 1.0), 48_000, 16_000);
        assert!(rms(&out[1000..15_000]) < 0.02);
    }

    #[test]
    fn streaming_equals_one_shot() {
        let input = sine(300.0, 48_000, 0.5);
        let whole = resample_all(&input, 48_000, 16_000);
        let mut r = Resampler::new(48_000, 16_000);
        let mut pieces = Vec::new();
        for block in input.chunks(441) {
            pieces.extend(r.process(block));
        }
        pieces.extend(r.process(&vec![0.0; HALF_TAPS as usize * 2]));
        assert_eq!(whole.len(), pieces.len());
        assert!(whole.iter().zip(&pieces).all(|(a, b)| (a - b).abs() < 1e-6));
    }

    #[test]
    fn same_rate_is_untouched() {
        let input = sine(300.0, 16_000, 0.1);
        assert_eq!(resample_all(&input, 16_000, 16_000), input);
        assert_eq!(Resampler::new(16_000, 16_000).process(&input), input);
    }

    #[test]
    fn downmix_averages_channels() {
        assert_eq!(downmix(&[1.0, 0.0, 0.5, 0.5], 2), vec![0.5, 0.5]);
    }
}
