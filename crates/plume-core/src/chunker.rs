//! Cutting a long dictation at its silences.

/// 30 ms at 16 kHz.
const FRAME: usize = 480;
/// Shortest silence to cut in, in frames.
const SILENCE: usize = 12;

fn loudness(samples: &[f32]) -> f32 {
    (samples.iter().map(|v| v * v).sum::<f32>() / samples.len() as f32).sqrt()
}

/// Where to cut `samples` between `from` and `to`: in the middle of the longest silence. Without one, nowhere, or at the
/// quietest moment when `force` is set.
pub fn find_cut(samples: &[f32], from: usize, to: usize, force: bool) -> Option<usize> {
    let levels: Vec<f32> = samples.get(from..to)?.as_chunks::<FRAME>().0.iter().map(|frame| loudness(frame)).collect();
    let mut sorted = levels.clone();
    sorted.sort_by(f32::total_cmp);
    let (floor, median) = (sorted.get(levels.len() / 10)?, sorted.get(levels.len() / 2)?);
    // The noise of the room, from the quietest tenth. Capped by the voice: someone who never pauses would otherwise be
    // cut in the middle of a word.
    let silence = (floor * 2.5).min(median * 0.35).max(0.004);
    let mut longest = 0..0;
    let mut start = 0;
    for (i, level) in levels.iter().enumerate() {
        if *level >= silence {
            start = i + 1;
        } else if i + 1 - start > longest.len() {
            longest = start..i + 1;
        }
    }
    if longest.len() >= SILENCE {
        return Some(from + (longest.start + longest.len() / 2) * FRAME);
    }
    let quietest = levels.iter().enumerate().min_by(|a, b| a.1.total_cmp(b.1)).map(|(i, _)| i)?;
    force.then_some(from + quietest * FRAME + FRAME / 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: usize = 16_000;

    fn voice(seconds: usize) -> Vec<f32> {
        (0..seconds * SECOND).map(|i| 0.3 * (i as f32 * 0.09).sin()).collect()
    }

    #[test]
    fn the_cut_is_in_the_middle_of_the_silence() {
        let audio = [voice(18), vec![0.0; SECOND / 2], voice(10)].concat();
        let cut = find_cut(&audio, 14 * SECOND, audio.len(), false).unwrap() as f32 / SECOND as f32;
        assert!((18.1..18.4).contains(&cut), "{cut}");
    }

    #[test]
    fn a_voice_without_a_pause_is_only_cut_by_force() {
        let audio = voice(30);
        assert_eq!(find_cut(&audio, 14 * SECOND, audio.len(), false), None);
        assert!(find_cut(&audio, 14 * SECOND, audio.len(), true).is_some());
        assert_eq!(find_cut(&audio, 0, 100, true), None);
    }
}
