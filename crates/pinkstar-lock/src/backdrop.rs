// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The background behind the card: the desktop's current background,
//! blurred and darkened once when it is loaded, so text stays readable.
//!
//! The picture is composed at a quarter of the output size with the same
//! settings and rotation state as the compositor
//! (`pinkstar_settings::background`), blurred with three box passes (close
//! to a Gaussian) and darkened. Drawing it stretched over the output costs
//! nothing visible after the blur and needs a sixteenth of the memory.

use image::RgbaImage;
use pinkstar_kit::tiny_skia::{IntSize, Pixmap};
use pinkstar_settings::background::render::{render, DecodeCache};
use pinkstar_settings::background::Source;

/// Output pixels per backdrop pixel along each axis.
pub const DOWNSCALE: u32 = 4;
/// Box radius in backdrop pixels; three passes give a soft Gaussian.
const BLUR_RADIUS: usize = 5;
/// Brightness kept, so white text and the card stand out.
const DARKEN: f32 = 0.62;

/// The backdrop size for an output of `size` device pixels.
pub fn backdrop_size(size: (u32, u32)) -> (u32, u32) {
    (
        size.0.div_ceil(DOWNSCALE).max(1),
        size.1.div_ceil(DOWNSCALE).max(1),
    )
}

/// Load the background for an output of `size` device pixels as a soft,
/// dark backdrop. Slow (decoding a 4K picture); run it on a worker thread.
pub fn load(source: &Source, size: (u32, u32)) -> Result<Pixmap, String> {
    let small = backdrop_size(size);
    let mut cache = DecodeCache::default();
    let mut image = render(source, small, &mut cache)?;
    soften(&mut image);
    to_pixmap(image)
}

/// Blur and darken in place.
pub fn soften(image: &mut RgbaImage) {
    let (w, h) = (image.width() as usize, image.height() as usize);
    if w == 0 || h == 0 {
        return;
    }
    let buf: &mut [u8] = image;
    let mut tmp = vec![0u8; buf.len()];
    for _ in 0..3 {
        box_pass(buf, &mut tmp, w, h, BLUR_RADIUS, true);
        box_pass(&tmp, buf, w, h, BLUR_RADIUS, false);
    }
    for px in buf.as_chunks_mut::<4>().0 {
        for c in &mut px[..3] {
            *c = (f32::from(*c) * DARKEN).round() as u8;
        }
        px[3] = 255;
    }
}

/// One box blur pass along rows (`horizontal`) or columns, edges clamped.
fn box_pass(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize, horizontal: bool) {
    let (len, lines) = if horizontal { (w, h) } else { (h, w) };
    let at = |line: usize, i: usize| -> usize {
        if horizontal {
            (line * w + i) * 4
        } else {
            (i * w + line) * 4
        }
    };
    let window = (2 * r + 1) as u32;
    for line in 0..lines {
        let mut sum = [0u32; 3];
        for k in 0..window as usize {
            let i = k.saturating_sub(r).min(len - 1);
            let p = at(line, i);
            for c in 0..3 {
                sum[c] += u32::from(src[p + c]);
            }
        }
        for i in 0..len {
            let o = at(line, i);
            for c in 0..3 {
                dst[o + c] = ((sum[c] + window / 2) / window) as u8;
            }
            dst[o + 3] = 255;
            let out = at(line, i.saturating_sub(r));
            let inn = at(line, (i + r + 1).min(len - 1));
            for c in 0..3 {
                sum[c] = sum[c] + u32::from(src[inn + c]) - u32::from(src[out + c]);
            }
        }
    }
}

/// An opaque RGBA image as a pixmap (opaque pixels need no premultiply).
fn to_pixmap(image: RgbaImage) -> Result<Pixmap, String> {
    let size = IntSize::from_wh(image.width(), image.height()).ok_or("empty backdrop")?;
    Pixmap::from_vec(image.into_raw(), size).ok_or_else(|| "backdrop too large".to_owned())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use pinkstar_settings::Rgb;

    #[test]
    fn quarter_size_rounded_up() {
        assert_eq!(backdrop_size((1920, 1080)), (480, 270));
        assert_eq!(backdrop_size((1366, 768)), (342, 192));
        assert_eq!(backdrop_size((0, 0)), (1, 1));
    }

    #[test]
    fn blur_spreads_and_darkens() {
        let mut img = RgbaImage::from_pixel(40, 20, image::Rgba([0, 0, 0, 255]));
        img.put_pixel(20, 10, image::Rgba([255, 255, 255, 255]));
        soften(&mut img);
        let center = img.get_pixel(20, 10)[0];
        let near = img.get_pixel(23, 10)[0];
        assert!(center < 255 / 4, "the spike is spread out");
        assert!(near > 0, "light reaches the neighbours");
        assert!(img.pixels().all(|p| p[3] == 255));
    }

    #[test]
    fn flat_colours_only_darken() {
        let mut img = RgbaImage::from_pixel(16, 16, image::Rgba([200, 100, 50, 255]));
        soften(&mut img);
        let p = img.get_pixel(3, 12);
        assert_eq!((p[0], p[1], p[2]), (124, 62, 31));
    }

    #[test]
    fn loads_a_gradient() {
        let source = Source::Gradient {
            top: Rgb::new(0, 0, 0),
            bottom: Rgb::new(255, 255, 255),
        };
        let pm = load(&source, (1600, 900)).unwrap();
        assert_eq!((pm.width(), pm.height()), (200, 113));
    }
}
