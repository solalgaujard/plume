//! Streaming conversion of microphone audio to what the models read: 16 kHz, mono, f32.
//!
//! A windowed-sinc filter (Blackman), fed block by block. Microphones run at 44.1 or 48 kHz; plain decimation would fold
//! everything above 8 kHz back into the voice band.

use std::f64::consts::PI;

pub struct Resampler {
    /// So many input samples make so many output samples: 3 make 1 from 48 to 16 kHz.
    input: usize,
    output: usize,
    /// Input samples the filter reads on each side.
    half: usize,
    /// An output sample falls on an input sample or between two, at one of `output` places: the filter of each.
    filters: Vec<Vec<f32>>,
    /// Mono input not yet fully consumed, preceded by the history the filter needs.
    buffer: Vec<f32>,
    /// Where the next output sample falls: after this sample of `buffer`, at this place.
    position: usize,
    place: usize,
}

impl Resampler {
    pub fn new(input_rate: u32, output_rate: u32) -> Self {
        let (mut shared, mut rest) = (input_rate, output_rate);
        while rest > 0 {
            (shared, rest) = (rest, shared % rest);
        }
        let (input, output) = ((input_rate / shared) as usize, (output_rate / shared) as usize);
        let step = input as f64 / output as f64;
        // The lower the cut-off, the longer the filter.
        let half = 8 * (step.ceil() as usize).max(3);
        // Slightly below the output Nyquist frequency when downsampling; full band otherwise.
        let cutoff = if step > 1.0 { 0.94 / step } else { 1.0 };
        let filter = |place: usize| {
            let distance = |i: usize| place as f64 / output as f64 + half as f64 - 1.0 - i as f64;
            let weights: Vec<f64> = (0..2 * half).map(distance).map(|x| sinc(x * cutoff) * blackman(x / half as f64)).collect();
            let sum: f64 = weights.iter().sum();
            weights.iter().map(|weight| (weight / sum) as f32).collect()
        };
        Self { input, output, half, filters: (0..output).map(filter).collect(), buffer: vec![0.0; half], position: half, place: 0 }
    }

    /// Feeds mono samples at the input rate; returns what can be produced at the output rate.
    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        if self.input == self.output {
            return input.to_vec();
        }
        self.buffer.extend_from_slice(input);
        let mut out = Vec::with_capacity(input.len() * self.output / self.input + 2);
        while self.position + self.half < self.buffer.len() {
            let around = &self.buffer[self.position + 1 - self.half..];
            out.push(self.filters[self.place].iter().zip(around).map(|(weight, sample)| weight * sample).sum());
            self.place += self.input;
            self.position += self.place / self.output;
            self.place %= self.output;
        }
        // Drop what no later output can need.
        self.buffer.drain(..self.position - self.half);
        self.position = self.half;
        out
    }

    /// What the filter still holds, once everything was given to it.
    pub fn finish(mut self) -> Vec<f32> {
        if self.input == self.output { Vec::new() } else { self.process(&vec![0.0; 2 * self.half]) }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The whole of `input`, given in blocks.
    fn resample(input: &[f32], rate: u32, block: usize) -> Vec<f32> {
        let mut resampler = Resampler::new(rate, 16_000);
        let mut out: Vec<f32> = input.chunks(block).flat_map(|block| resampler.process(block)).collect();
        out.extend(resampler.finish());
        out
    }

    fn sine(freq: f64, rate: u32, seconds: f64) -> Vec<f32> {
        (0..(rate as f64 * seconds) as usize).map(|i| (2.0 * PI * freq * i as f64 / rate as f64).sin() as f32).collect()
    }

    fn rms(s: &[f32]) -> f64 {
        (s.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / s.len().max(1) as f64).sqrt()
    }

    #[test]
    fn keeps_length_and_level_of_a_voice_band_tone() {
        for rate in [44_100u32, 48_000, 96_000, 22_050, 8_000] {
            let out = resample(&sine(440.0, rate, 1.0), rate, rate as usize);
            assert!((out.len() as i64 - 16_000).abs() < 60, "{rate} Hz gave {} samples", out.len());
            let level = rms(&out[1000..15_000]);
            assert!((level - std::f64::consts::FRAC_1_SQRT_2).abs() < 0.02, "{rate} Hz: level {level}");
        }
    }

    #[test]
    fn removes_what_would_alias() {
        // 12 kHz cannot exist at 16 kHz: it must be filtered out, not folded back to 4 kHz.
        for rate in [44_100, 48_000, 96_000, 192_000] {
            let out = resample(&sine(12_000.0, rate, 1.0), rate, 4410);
            assert!(rms(&out[1000..15_000]) < 0.02, "{rate} Hz");
        }
    }

    #[test]
    fn streaming_equals_one_shot() {
        let input = sine(300.0, 48_000, 0.5);
        let whole = resample(&input, 48_000, input.len());
        let pieces = resample(&input, 48_000, 441);
        assert_eq!(whole.len(), pieces.len());
        assert!(whole.iter().zip(&pieces).all(|(a, b)| (a - b).abs() < 1e-6));
    }

    #[test]
    fn same_rate_is_untouched() {
        let input = sine(300.0, 16_000, 0.1);
        assert_eq!(resample(&input, 16_000, 441), input);
    }

    #[test]
    fn downmix_averages_channels() {
        assert_eq!(downmix(&[1.0, 0.0, 0.5, 0.5], 2), vec![0.5, 0.5]);
    }
}
