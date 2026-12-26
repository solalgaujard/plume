//! Cutting long dictations at silences. 16 kHz mono samples.

/// 30 ms at 16 kHz.
const FRAME: usize = 480;

/// Energy of a slice (root mean square).
pub fn rms(s: &[f32]) -> f32 {
    if s.is_empty() {
        return 0.0;
    }
    let mut sum = 0.0f32;
    for v in s {
        sum += v * v;
    }
    (sum / s.len() as f32).sqrt()
}

/// Cut point in the middle of the longest silence of the zone `from..to`; failing that and if `force`, at the quietest
/// moment. `None`: no cut.
pub fn find_cut(s: &[f32], from: usize, to: usize, force: bool) -> Option<usize> {
    if to.saturating_sub(from) <= FRAME * 20 || to < from {
        return None;
    }
    let mut energies: Vec<f32> = vec![];
    let mut i = from;
    while i + FRAME <= to {
        energies.push(rms(&s[i..i + FRAME]));
        i += FRAME;
    }
    if energies.is_empty() {
        return None;
    }
    let mut sorted = energies.clone();
    sorted.sort_by(f32::total_cmp);
    let floor = sorted[sorted.len() / 10];
    let median = sorted[sorted.len() / 2];
    // Background noise estimated on the quietest 10 %, but capped against the voice level: without the cap, speech
    // with almost no pause raised the threshold until it cut in the middle of a word.
    let threshold = (floor * 2.5f32).min(median * 0.35f32).max(0.004f32);
    let mut best: Option<(usize, usize)> = None;
    let mut run_start: Option<usize> = None;
    for (k, &e) in energies.iter().enumerate() {
        if e < threshold {
            let start = *run_start.get_or_insert(k);
            let len = k - start + 1;
            if len >= 12 && len > best.map_or(0, |b| b.1) {
                best = Some((start, len));
            }
        } else {
            run_start = None;
        }
    }
    if let Some((start, len)) = best {
        return Some(from + (start + len / 2) * FRAME);
    }
    if !force {
        return None;
    }
    let mut k = 0;
    for (j, &e) in energies.iter().enumerate() {
        if e < energies[k] {
            k = j;
        }
    }
    Some(from + k * FRAME + FRAME / 2)
}
