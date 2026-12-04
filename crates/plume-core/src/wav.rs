//! 16-bit PCM mono WAV encoding (Swift `WAV`).

/// Encodes samples (-1…1) as a 16-bit PCM mono WAV file.
pub fn encode(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let data_size = samples.len() * 2;
    let mut d = Vec::with_capacity(44 + data_size);
    d.extend_from_slice(b"RIFF");
    d.extend_from_slice(&(36 + data_size as u32).to_le_bytes());
    d.extend_from_slice(b"WAVE");
    d.extend_from_slice(b"fmt ");
    d.extend_from_slice(&16u32.to_le_bytes());
    d.extend_from_slice(&1u16.to_le_bytes());
    d.extend_from_slice(&1u16.to_le_bytes());
    d.extend_from_slice(&sample_rate.to_le_bytes());
    d.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    d.extend_from_slice(&2u16.to_le_bytes());
    d.extend_from_slice(&16u16.to_le_bytes());
    d.extend_from_slice(b"data");
    d.extend_from_slice(&(data_size as u32).to_le_bytes());
    for &v in samples {
        // Swift: `Int16(max(-1, min(1, v)) * 32767)`, truncated toward zero. Not `clamp`: NaN must give 32767 as in Swift.
        #[allow(clippy::manual_clamp)]
        let s = (v.min(1.0).max(-1.0) * 32767.0) as i16;
        d.extend_from_slice(&s.to_le_bytes());
    }
    d
}

/// The default sample rate (Whisper's).
pub const SAMPLE_RATE: u32 = 16000;
