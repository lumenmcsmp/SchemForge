//! Isometric PNG preview (painter's algorithm over a pre-shaped cube sprite).

use image::{Rgb, RgbImage};

use crate::world::Grid;

fn hash(s: &str) -> u32 {
    s.bytes().fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619))
}

pub fn color(base: &str) -> [u8; 3] {
    let n = base.strip_prefix("minecraft:").unwrap_or(base);
    let table: &[(&str, [u8; 3])] = &[
        ("oxidized", [82, 162, 132]), ("weathered", [108, 153, 110]), ("exposed", [161, 125, 103]), ("copper", [192, 107, 79]),
        ("deepslate", [70, 70, 78]), ("blackstone", [48, 43, 50]), ("mossy", [96, 120, 80]), ("cobblestone", [125, 125, 125]),
        ("stone_brick", [118, 118, 118]), ("andesite", [135, 135, 135]), ("diorite", [190, 190, 190]),
        ("granite", [150, 100, 85]), ("calcite", [225, 224, 220]), ("stone", [128, 128, 128]), ("dark_oak", [66, 43, 20]),
        ("spruce", [104, 78, 47]), ("birch", [196, 179, 123]), ("jungle", [160, 115, 80]), ("acacia", [168, 90, 50]),
        ("cherry", [226, 178, 172]), ("mangrove", [117, 54, 48]), ("oak", [162, 130, 78]), ("bamboo", [193, 173, 80]),
        ("glass", [175, 213, 228]), ("sand", [219, 207, 163]), ("grass", [96, 150, 60]), ("moss", [89, 109, 45]),
        ("leaves", [60, 120, 40]), ("dirt", [134, 96, 67]), ("gravel", [131, 127, 126]), ("brick", [150, 97, 83]),
        ("quartz", [235, 229, 222]), ("white", [235, 235, 235]), ("terracotta", [152, 94, 67]), ("water", [60, 90, 200]),
        ("lava", [230, 100, 20]), ("lantern", [250, 200, 90]), ("campfire", [230, 130, 40]), ("planks", [162, 130, 78]),
        ("log", [102, 81, 49]), ("wool", [230, 230, 230]), ("snow", [245, 250, 250]), ("ice", [150, 190, 240]),
        ("iron", [200, 200, 200]),
    ];
    for (k, c) in table {
        if n.contains(k) {
            return *c;
        }
    }
    let h = hash(n);
    [90 + (h & 0x7F) as u8, 90 + ((h >> 8) & 0x7F) as u8, 90 + ((h >> 16) & 0x7F) as u8]
}

fn shade(c: [u8; 3], f: f32) -> Rgb<u8> {
    Rgb([(c[0] as f32 * f) as u8, (c[1] as f32 * f) as u8, (c[2] as f32 * f) as u8])
}

/// Renders an isometric view from the (+x, +y, +z) corner. `s` is the half-width of one block in pixels.
pub fn render(g: &Grid, s: i32) -> RgbImage {
    let [sx, sy, sz] = g.size.map(|v| v as i32);
    let w = (sx + sz) * s + 2 * s;
    let h = (sx + sz) * s / 2 + sy * s + 2 * s;
    let mut img = RgbImage::from_pixel(w as u32, h as u32, Rgb([24, 26, 33]));
    let colors: Vec<[u8; 3]> = g.palette.iter().map(|p| color(crate::block::base_id(p))).collect();
    // face id per sprite pixel: 0 none, 1 top, 2 left, 3 right
    let mut sprite = vec![0u8; (2 * s * 2 * s) as usize];
    for dy in 0..2 * s {
        for dx in 0..2 * s {
            let (fx, fy) = (dx as f32 + 0.5, dy as f32 + 0.5);
            let sf = s as f32;
            let top = (fx - sf).abs() / sf + (fy - sf / 2.0).abs() / (sf / 2.0) <= 1.0;
            let edge = sf / 2.0 + (if fx < sf { fx } else { 2.0 * sf - fx }) / 2.0;
            let side = fy >= edge && fy < edge + sf;
            sprite[(dy * 2 * s + dx) as usize] = if top { 1 } else if side { if fx < sf { 2 } else { 3 } } else { 0 };
        }
    }
    let (ox, oy) = (sz * s, sy * s);
    for y in 0..sy {
        for x in 0..sx {
            for z in 0..sz {
                let id = g.data[(y * sx * sz + z * sx + x) as usize];
                if id == 0 {
                    continue;
                }
                let c = colors[id as usize];
                let px = ox + (x - z) * s;
                let py = oy + (x + z) * s / 2 - y * s;
                for dy in 0..2 * s {
                    for dx in 0..2 * s {
                        let f = match sprite[(dy * 2 * s + dx) as usize] {
                            1 => 1.0,
                            2 => 0.62,
                            3 => 0.8,
                            _ => continue,
                        };
                        let (ix, iy) = (px + dx, py + dy);
                        if ix >= 0 && iy >= 0 && ix < w && iy < h {
                            img.put_pixel(ix as u32, iy as u32, shade(c, f));
                        }
                    }
                }
            }
        }
    }
    img
}

pub fn render_png(g: &Grid) -> anyhow::Result<Vec<u8>> {
    render_png_sized(g, 1400).map(|(b, _)| b)
}

/// Like [`render_png`] with a target size for the longest axis; also returns the (width, height).
pub fn render_png_sized(g: &Grid, target: i32) -> anyhow::Result<(Vec<u8>, (u32, u32))> {
    render_png_stats(g, target).map(|(b, d, _)| (b, d))
}

/// PNG bytes, (width, height) and the colour-balance histogram of the painted pixels.
pub fn render_png_stats(g: &Grid, target: i32) -> anyhow::Result<(Vec<u8>, (u32, u32), Vec<f32>)> {
    let (img, stats) = if crate::render3d::available() {
        crate::render3d::render_stats(g, crate::render3d::scale_for(g, target), crate::textures::auto())
    } else {
        let longest = g.size[0].max(g.size[2]).max(g.size[1]) as i32;
        let img = render(g, (target / longest.max(1)).clamp(3, 12));
        let stats = crate::colorstat::histogram(&img, |_, _, p| p != [24, 26, 33]);
        (img, stats)
    };
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)?;
    Ok((out.into_inner(), (img.width(), img.height()), stats))
}

/// Renders an image as truecolor ANSI half-blocks, at most `cols` characters wide.
pub fn to_ansi(img: &RgbImage, cols: u32) -> String {
    let (w, h) = img.dimensions();
    let cols = cols.min(w).max(1);
    let scale = w as f32 / cols as f32;
    let rows = ((h as f32 / scale) / 2.0).ceil() as u32;
    let avg = |cx: u32, cy: u32| -> [u8; 3] {
        let (x0, y0) = ((cx as f32 * scale) as u32, (cy as f32 * scale / 2.0 * 2.0) as u32);
        let (x1, y1) = ((((cx + 1) as f32 * scale) as u32).min(w).max(x0 + 1), (((cy as f32 + 1.0) * scale) as u32).min(h).max(y0 + 1));
        let (mut sum, mut n) = ([0u32; 3], 0u32);
        for y in y0..y1.min(h) {
            for x in x0..x1.min(w) {
                let p = img.get_pixel(x, y).0;
                for i in 0..3 {
                    sum[i] += p[i] as u32;
                }
                n += 1;
            }
        }
        let n = n.max(1);
        [(sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8]
    };
    let mut out = String::new();
    for r in 0..rows {
        let mut prev: Option<([u8; 3], [u8; 3])> = None;
        for c in 0..cols {
            let (top, bot) = (avg(c, r * 2), avg(c, r * 2 + 1));
            // Only emit colour codes when they change (keeps output ~10x smaller on flat backgrounds).
            if prev != Some((top, bot)) {
                out += &format!("\x1b[38;2;{};{};{};48;2;{};{};{}m", top[0], top[1], top[2], bot[0], bot[1], bot[2]);
                prev = Some((top, bot));
            }
            out.push('▀');
        }
        out += "\x1b[0m\n";
    }
    out
}
