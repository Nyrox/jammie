//! Cover art processing: format detection, dimensions, dominant colour, thumbnails.

use std::io::Cursor;

use image::{DynamicImage, GenericImageView, ImageFormat, imageops::FilterType};
use jammie_core::{Error, Result};

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Artwork {
    pub ext: String,
    pub mime: String,
    pub width: u32,
    pub height: u32,
    /// UI accent colour `#rrggbb` derived from the image.
    pub color: Option<String>,
}

fn load(bytes: &[u8]) -> Result<(DynamicImage, ImageFormat)> {
    let fmt = image::guess_format(bytes).map_err(|e| Error::invalid(format!("unrecognised image: {e}")))?;
    let img = image::load_from_memory_with_format(bytes, fmt).map_err(|e| Error::invalid(format!("bad image: {e}")))?;
    Ok((img, fmt))
}

fn ext_mime(fmt: ImageFormat) -> (&'static str, &'static str) {
    match fmt {
        ImageFormat::Png => ("png", "image/png"),
        ImageFormat::WebP => ("webp", "image/webp"),
        ImageFormat::Gif => ("gif", "image/gif"),
        ImageFormat::Bmp => ("bmp", "image/bmp"),
        _ => ("jpg", "image/jpeg"),
    }
}

/// Inspect an image (blocking; call from `spawn_blocking` for large images).
pub fn process(bytes: &[u8]) -> Result<Artwork> {
    let (img, fmt) = load(bytes)?;
    let (w, h) = img.dimensions();
    let (ext, mime) = ext_mime(fmt);
    Ok(Artwork { ext: ext.into(), mime: mime.into(), width: w, height: h, color: dominant_color(&img) })
}

/// Resize to fit `max_px` (never upscales) and encode as JPEG (q85). Returns the JPEG bytes.
pub fn resize_jpeg(bytes: &[u8], max_px: u32) -> Result<Vec<u8>> {
    let (img, _) = load(bytes)?;
    let (w, h) = img.dimensions();
    let img = if w > max_px || h > max_px { img.resize(max_px, max_px, FilterType::CatmullRom) } else { img };
    let rgb = img.to_rgb8();
    let mut out = Cursor::new(Vec::new());
    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85);
    rgb.write_with_encoder(enc).map_err(|e| Error::other(format!("jpeg encode: {e}")))?;
    Ok(out.into_inner())
}

/// Pick a pleasant, reasonably saturated colour that is representative of the image.
/// Buckets hues of a downscaled copy and weights by saturation, then normalises lightness so the
/// colour works as a dark-theme accent.
pub fn dominant_color(img: &DynamicImage) -> Option<String> {
    let small = img.resize_exact(48, 48, FilterType::Triangle).to_rgb8();
    let mut buckets = [(0f32, 0f32, 0f32, 0f32); 36]; // weight, r, g, b
    let mut avg = (0f32, 0f32, 0f32);
    let n = (small.width() * small.height()) as f32;
    for p in small.pixels() {
        let [r, g, b] = p.0.map(|c| c as f32 / 255.0);
        avg.0 += r / n;
        avg.1 += g / n;
        avg.2 += b / n;
        let (h, s, l) = rgb_to_hsl(r, g, b);
        if l < 0.08 || l > 0.95 {
            continue;
        }
        let w = s * s * (1.0 - (l - 0.5).abs());
        let i = ((h / 10.0) as usize).min(35);
        buckets[i].0 += w;
        buckets[i].1 += r * w;
        buckets[i].2 += g * w;
        buckets[i].3 += b * w;
    }
    let best = buckets.iter().copied().max_by(|a, b| a.0.total_cmp(&b.0))?;
    let (r, g, b) = if best.0 > 1.5 {
        (best.1 / best.0, best.2 / best.0, best.3 / best.0)
    } else {
        avg // greyscale-ish image: use the average
    };
    let (h, s, l) = rgb_to_hsl(r, g, b);
    let (r, g, b) = hsl_to_rgb(h, s.min(0.75), l.clamp(0.35, 0.6));
    Some(format!("#{:02x}{:02x}{:02x}", (r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8))
}

fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    if (max - min).abs() < f32::EPSILON {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0, s, l)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    if s == 0.0 {
        return (l, l, l);
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let hk = h / 360.0;
    let t = |mut t: f32| {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    (t(hk + 1.0 / 3.0), t(hk), t(hk - 1.0 / 3.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    #[test]
    fn colour_and_resize() {
        let mut img = RgbImage::new(200, 100);
        for (x, _, p) in img.enumerate_pixels_mut() {
            *p = if x < 150 { Rgb([200, 30, 30]) } else { Rgb([20, 20, 20]) };
        }
        let mut png = Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(img).write_to(&mut png, ImageFormat::Png).unwrap();
        let bytes = png.into_inner();
        let art = process(&bytes).unwrap();
        assert_eq!((art.width, art.height, art.ext.as_str()), (200, 100, "png"));
        let c = art.color.unwrap();
        assert!(c.starts_with("#") && &c[1..3] > "80", "expected a red accent, got {c}");
        let thumb = resize_jpeg(&bytes, 64).unwrap();
        let t = process(&thumb).unwrap();
        assert_eq!((t.width, t.height), (64, 32));
    }
}
