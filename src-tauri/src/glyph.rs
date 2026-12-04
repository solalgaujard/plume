//! The Plume mark drawn in code, same geometry as the app icon in its seven-barb version: the menu bar icon,
//! sharp at every scale. The dot lights up while recording.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dot {
    None,
    Filled,
    Ring,
}

struct Geometry {
    /// Barbs, as segments in the feather's own frame: x across the shaft, y towards the tip.
    barbs: Vec<((f64, f64), (f64, f64))>,
    thickness: f64,
    gap: f64,
    quill_top: f64,
    quill_bottom: f64,
    quill_half: f64,
    dot_y: f64,
    dot_r: f64,
}

/// Almond: two circles of radius R, centres at ±kR. Barbs are capsules tilted by `beta`, spaced by t/φ.
fn geometry() -> Geometry {
    let (n, beta, k, r_big) = (7usize, 32.0f64, 0.5f64, 300.0f64);
    let phi = (1.0 + 5.0f64.sqrt()) / 2.0;
    let d = k * r_big;
    let h = (r_big * r_big - d * d).sqrt();
    let t = 2.0 * h * 0.80 / (n as f64 + (n as f64 - 1.0) / phi);
    let g = t / phi;
    let (r, p, b) = (g / 2.0, t + g, beta.to_radians());
    let mut barbs = Vec::new();
    for i in 0..n {
        let s = (i as f64 - (n as f64 - 1.0) / 2.0) * p - t * b.tan() * 0.5;
        for side in [-1.0, 1.0] {
            let (x0, y0, rm) = (side * (r + t / 2.0), s, r_big - t / 2.0);
            let bb = 2.0 * ((x0.abs() + d) * b.cos() + y0 * b.sin());
            let c = (x0.abs() + d).powi(2) + y0 * y0 - rm * rm;
            let disc = bb * bb - 4.0 * c;
            if disc <= 0.0 || c >= 0.0 {
                continue;
            }
            let ell = (-bb + disc.sqrt()) / 2.0;
            if ell < t * 0.35 {
                continue;
            }
            barbs.push(((x0, y0), (x0 + side * b.cos() * ell, y0 + b.sin() * ell)));
        }
    }
    let bottom = barbs.iter().map(|(a, b)| a.1.min(b.1)).fold(f64::MAX, f64::min) - t / 2.0;
    let quill_top = bottom - g;
    let quill_bottom = quill_top - h / phi;
    let dot_r = t * 0.5;
    Geometry { barbs, thickness: t, gap: g, quill_top, quill_bottom, quill_half: g * 0.55, dot_y: quill_bottom - g - dot_r, dot_r }
}

fn distance_to_segment(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (abx, aby) = (b.0 - a.0, b.1 - a.1);
    let len2 = abx * abx + aby * aby;
    let u = if len2 > 0.0 { (((p.0 - a.0) * abx + (p.1 - a.1) * aby) / len2).clamp(0.0, 1.0) } else { 0.0 };
    ((p.0 - a.0 - u * abx).powi(2) + (p.1 - a.1 - u * aby).powi(2)).sqrt()
}

fn inside_convex(p: (f64, f64), polygon: &[(f64, f64)]) -> bool {
    let mut sign = 0.0f64;
    for i in 0..polygon.len() {
        let (a, b) = (polygon[i], polygon[(i + 1) % polygon.len()]);
        let cross = (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
        if cross.abs() < 1e-12 {
            continue;
        }
        if sign == 0.0 {
            sign = cross.signum();
        } else if cross.signum() != sign {
            return false;
        }
    }
    true
}

/// The glyph as RGBA pixels, in `color` on a transparent background, tilted 42°. `points` is its size on
/// screen and `pixels_per_point` the density (2 on a Retina screen): the image is `points × density` wide.
pub fn rgba(points: u32, pixels_per_point: u32, dot: Dot, color: [u8; 3]) -> Vec<u8> {
    let size = points * pixels_per_point;
    let density = pixels_per_point as f64;
    let g = geometry();
    let a = 42.0f64.to_radians();
    // Feather frame (y up) to image frame (y down).
    let rot = |p: (f64, f64)| (p.0 * a.cos() + p.1 * a.sin(), -(-p.0 * a.sin() + p.1 * a.cos()));
    let mut points: Vec<(f64, f64)> = g.barbs.iter().flat_map(|(p, q)| [rot(*p), rot(*q)]).collect();
    points.push(rot((0.0, g.dot_y - g.dot_r)));
    let pad = g.thickness / 2.0;
    let (min_x, max_x) = points.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| (lo.min(p.0 - pad), hi.max(p.0 + pad)));
    let (min_y, max_y) = points.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| (lo.min(p.1 - pad), hi.max(p.1 + pad)));
    let size_f = size as f64;
    let margin = size_f * 0.04;
    let scale = (size_f - 2.0 * margin) / (max_x - min_x).max(max_y - min_y);
    let ox = (size_f - (max_x - min_x) * scale) / 2.0 - min_x * scale;
    let oy = (size_f - (max_y - min_y) * scale) / 2.0 - min_y * scale;
    let place = |p: (f64, f64)| {
        let q = rot(p);
        (ox + q.0 * scale, oy + q.1 * scale)
    };
    let barbs: Vec<_> = g.barbs.iter().map(|(p, q)| (place(*p), place(*q))).collect();
    let half = g.thickness * scale / 2.0;
    let quill = [
        place((-g.quill_half, g.quill_top)),
        place((g.quill_half, g.quill_top)),
        place((0.1 * g.quill_half, g.quill_bottom)),
        place((-0.1 * g.quill_half, g.quill_bottom)),
    ];
    let dot_center = place((0.0, g.dot_y));
    let dot_radius = g.dot_r * scale * 1.25;
    // Never thinner than one point, or the ring disappears in a menu bar.
    let ring = (g.thickness * scale * 0.45).max(density) / 2.0;
    let _ = g.gap;

    let covered = |p: (f64, f64)| {
        if barbs.iter().any(|(a, b)| distance_to_segment(p, *a, *b) <= half) || inside_convex(p, &quill) {
            return true;
        }
        let d = ((p.0 - dot_center.0).powi(2) + (p.1 - dot_center.1).powi(2)).sqrt();
        match dot {
            Dot::None => false,
            Dot::Filled => d <= dot_radius,
            Dot::Ring => (d - dot_radius).abs() <= ring,
        }
    };
    // Four by four samples per pixel: smooth edges at 18 points.
    const N: u32 = 4;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let mut hits = 0u32;
            for sy in 0..N {
                for sx in 0..N {
                    let p = (x as f64 + (sx as f64 + 0.5) / N as f64, y as f64 + (sy as f64 + 0.5) / N as f64);
                    hits += covered(p) as u32;
                }
            }
            out.extend_from_slice(&[color[0], color[1], color[2], (hits * 255 / (N * N)) as u8]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha_sum(pixels: &[u8]) -> u64 {
        pixels.chunks(4).map(|p| p[3] as u64).sum()
    }

    #[test]
    fn the_feather_has_fourteen_barbs_and_fits() {
        assert_eq!(geometry().barbs.len(), 14);
        let pixels = rgba(18, 2, Dot::None, [0, 0, 0]);
        assert_eq!(pixels.len(), 36 * 36 * 4);
        // Nothing touches the border, and a fair share of the square is inked.
        let border = (0..36).flat_map(|i| [(i, 0), (i, 35), (0, i), (35, i)]).all(|(x, y)| pixels[((y * 36 + x) * 4 + 3) as usize] == 0);
        assert!(border);
        let ink = alpha_sum(&pixels) as f64 / (36.0 * 36.0 * 255.0);
        assert!((0.12..0.45).contains(&ink), "{ink}");
    }

    #[test]
    fn the_dot_shows_two_distinct_states() {
        let none = rgba(18, 2, Dot::None, [0, 0, 0]);
        let ring = rgba(18, 2, Dot::Ring, [0, 0, 0]);
        let filled = rgba(18, 2, Dot::Filled, [0, 0, 0]);
        // Both states add ink to the resting feather, and they do not look the same.
        assert!(alpha_sum(&none) < alpha_sum(&ring) && alpha_sum(&none) < alpha_sum(&filled));
        assert_ne!(ring, filled);
    }
}
