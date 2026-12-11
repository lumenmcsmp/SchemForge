//! Coarse colour-balance statistics, used to tell the model when its build's dominant colours differ from the reference.

use image::RgbImage;

pub const NAMES: [&str; 9] = ["black/very dark", "dark gray", "light gray", "white", "orange/copper", "brown/red", "yellow/gold", "green", "blue/purple"];

pub fn classify(p: [u8; 3]) -> usize {
    let (r, g, b) = (p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0);
    let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
    let (v, d) = (mx, mx - mn);
    let s = if mx > 0.0 { d / mx } else { 0.0 };
    if v < 0.2 {
        return 0;
    }
    if s < 0.2 {
        return if v < 0.45 { 1 } else if v < 0.8 { 2 } else { 3 };
    }
    let h = if d == 0.0 {
        0.0
    } else if mx == r {
        (60.0 * ((g - b) / d)).rem_euclid(360.0)
    } else if mx == g {
        60.0 * ((b - r) / d) + 120.0
    } else {
        60.0 * ((r - g) / d) + 240.0
    };
    match h {
        h if (5.0..45.0).contains(&h) && v >= 0.5 => 4,
        h if !(5.0..340.0).contains(&h) || h < 45.0 => 5,
        h if h < 70.0 => 6,
        h if h < 170.0 => 7,
        _ => 8,
    }
}

/// Shares (summing to 1) of each category over pixels where `keep(x, y)` is true.
pub fn histogram(img: &RgbImage, keep: impl Fn(u32, u32, [u8; 3]) -> bool) -> Vec<f32> {
    let mut c = vec![0f32; NAMES.len()];
    let mut n = 0f32;
    for (x, y, p) in img.enumerate_pixels() {
        if keep(x, y, p.0) {
            c[classify(p.0)] += 1.0;
            n += 1.0;
        }
    }
    if n > 0.0 {
        c.iter_mut().for_each(|v| *v /= n);
    }
    c
}

fn skyish(p: [u8; 3]) -> bool {
    let (r, g, b) = (p[0] as f32, p[1] as f32, p[2] as f32);
    let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
    // light, desaturated blue: sky and haze backdrops (not dark blue-ish stone)
    b >= mx && mx > 165.0 && (mx - mn) / mx > 0.18 && (mx - mn) / mx < 0.7 && g > r
}

/// Histogram of a reference image, ignoring near-white and sky-blue backdrop pixels.
pub fn reference(path: &std::path::Path) -> Option<Vec<f32>> {
    let img = image::open(path).ok()?.to_rgb8();
    Some(histogram(&img, |_, _, p| p.iter().min().copied().unwrap_or(0) < 235 && !skyish(p)))
}

fn fmt(h: &[f32]) -> String {
    let mut v: Vec<(usize, f32)> = h.iter().copied().enumerate().filter(|(_, s)| *s >= 0.02).collect();
    v.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
    v.iter().map(|(i, s)| format!("{} {:.0}%", NAMES[*i], s * 100.0)).collect::<Vec<_>>().join(", ")
}

/// Human-readable comparison for the model; empty if they already agree.
pub fn compare(reference: &[f32], build: &[f32]) -> String {
    let off: Vec<String> = (0..NAMES.len())
        .filter(|&i| (reference[i] - build[i]).abs() > 0.12)
        .map(|i| format!("{} is {:.0}% in the reference but {:.0}% in your build", NAMES[i], reference[i] * 100.0, build[i] * 100.0))
        .collect();
    format!(
        "COLOUR BALANCE of the object (share of its pixels). Reference: {}. Your render: {}.{}",
        fmt(reference),
        fmt(build),
        if off.is_empty() { String::new() } else { format!(" Mismatch: {}. Change which materials cover the big surfaces so the dominant colours match; keep accents as accents.", off.join("; ")) }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_basic_colours() {
        assert_eq!(classify([10, 10, 12]), 0);
        assert_eq!(classify([60, 60, 66]), 1);
        assert_eq!(classify([150, 150, 150]), 2);
        assert_eq!(classify([192, 107, 79]), 4);
        assert_eq!(classify([100, 60, 30]), 5);
        assert_eq!(classify([90, 160, 60]), 7);
    }
}
