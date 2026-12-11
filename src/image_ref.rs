//! Reference images: load, downscale (cheaper tokens, same detail for the model) and base64-encode.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use base64::Engine;
use image::{codecs::jpeg::JpegEncoder, imageops::FilterType, DynamicImage, ImageFormat};

/// Longest edge sent to the model; larger images are downscaled.
pub const MAX_EDGE: u32 = 1568;

#[derive(Clone, Debug)]
pub struct ImageData {
    pub path: PathBuf,
    pub media_type: &'static str,
    pub b64: String,
    pub width: u32,
    pub height: u32,
}

/// Cleans a path typed or drag-dropped into a terminal: quotes, `\ ` escapes, `file://`, `~/`.
pub fn clean_path(raw: &str) -> PathBuf {
    let mut s = raw.trim().trim_matches(|c| c == '\'' || c == '"').replace("\\ ", " ");
    if let Some(rest) = s.strip_prefix("file://") {
        s = rest.to_string();
    }
    if let Some(rest) = s.strip_prefix("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return Path::new(&home).join(rest);
        }
    }
    PathBuf::from(s)
}

pub fn load(path: &Path) -> Result<ImageData> {
    let img = image::open(path).with_context(|| format!("opening image {}", path.display()))?;
    let (w, h) = (img.width(), img.height());
    let img = if w.max(h) > MAX_EDGE {
        let s = MAX_EDGE as f32 / w.max(h) as f32;
        img.resize(((w as f32 * s) as u32).max(1), ((h as f32 * s) as u32).max(1), FilterType::Lanczos3)
    } else {
        img
    };
    let (width, height) = (img.width(), img.height());
    let mut buf = std::io::Cursor::new(Vec::new());
    let media_type = if img.color().has_alpha() {
        img.write_to(&mut buf, ImageFormat::Png)?;
        "image/png"
    } else {
        // Opaque photos/renders compress far better as JPEG with no visible loss for this purpose.
        let rgb = DynamicImage::ImageRgb8(img.to_rgb8());
        rgb.write_with_encoder(JpegEncoder::new_with_quality(&mut buf, 90))?;
        "image/jpeg"
    };
    Ok(ImageData {
        path: path.to_path_buf(),
        media_type,
        b64: base64::engine::general_purpose::STANDARD.encode(buf.into_inner()),
        width,
        height,
    })
}

/// Wraps already-encoded PNG bytes (e.g. a preview render) as an image attachment.
pub fn from_png(bytes: &[u8], label: &str, width: u32, height: u32) -> ImageData {
    ImageData {
        path: PathBuf::from(label),
        media_type: "image/png",
        b64: base64::engine::general_purpose::STANDARD.encode(bytes),
        width,
        height,
    }
}

/// Anthropic content blocks for images (shared by the API and Claude Code stream-json input).
pub fn content_blocks(images: &[ImageData]) -> Vec<serde_json::Value> {
    images
        .iter()
        .map(|i| serde_json::json!({"type": "image", "source": {"type": "base64", "media_type": i.media_type, "data": i.b64}}))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_dropped_paths() {
        assert_eq!(clean_path("'/tmp/a b.png'"), PathBuf::from("/tmp/a b.png"));
        assert_eq!(clean_path("/tmp/a\\ b.png"), PathBuf::from("/tmp/a b.png"));
        assert_eq!(clean_path("file:///tmp/x.png"), PathBuf::from("/tmp/x.png"));
    }

    #[test]
    fn downscales_large_images() {
        let p = std::env::temp_dir().join("sf-big.png");
        image::RgbImage::new(3200, 1600).save(&p).unwrap();
        let d = load(&p).unwrap();
        assert_eq!((d.width, d.height), (1568, 784));
        assert_eq!(d.media_type, "image/jpeg");
    }
}
