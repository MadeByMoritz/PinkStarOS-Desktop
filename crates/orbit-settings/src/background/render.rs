// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Turning a [`Source`] into pixels for one output.
//!
//! The result is meant to be drawn stretched over the whole output. Pictures
//! come out in the output's exact pixel size; plain colours and gradients at
//! half the size, because stretching them costs nothing visible.
//!
//! Backgrounds are opaque: an alpha channel in a PNG is dropped.

use std::path::{Path, PathBuf};

use image::imageops::{self, FilterType};
use image::{Rgb as Px, RgbImage, Rgba, RgbaImage};

use super::{Fit, Source};
use crate::color::Rgb;

/// Plain colours and gradients are rendered at half the output size: when
/// stretched, renderers that filter bilinearly (Pixman) blend the outermost
/// texels with the transparent outside over half a source pixel. At half
/// size that seam is at most one output pixel, while the buffer needs only a
/// quarter of the memory.
fn plain_size(size: (u32, u32)) -> (u32, u32) {
    (size.0.div_ceil(2).max(1), size.1.div_ceil(2).max(1))
}

/// Decode a picture into 8 bit RGB.
pub fn decode(path: &Path) -> Result<RgbImage, String> {
    let reader = image::ImageReader::open(path)
        .and_then(|r| r.with_guessed_format())
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let decoded = reader
        .decode()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(decoded.into_rgb8())
}

/// Keeps the most recently decoded picture, so several outputs showing the
/// same file decode it only once.
#[derive(Default)]
pub struct DecodeCache {
    entry: Option<(PathBuf, RgbImage)>,
}

impl DecodeCache {
    /// The decoded picture at `path`, from the cache or freshly decoded.
    pub fn get(&mut self, path: &Path) -> Result<&RgbImage, String> {
        let hit = self.entry.as_ref().is_some_and(|(p, _)| p == path);
        if !hit {
            // Free the old picture before decoding the next one.
            self.entry = None;
            self.entry = Some((path.to_path_buf(), decode(path)?));
        }
        self.entry
            .as_ref()
            .map(|(_, img)| img)
            .ok_or_else(|| "decode cache empty".to_owned())
    }

    pub fn contains(&self, path: &Path) -> bool {
        self.entry.as_ref().is_some_and(|(p, _)| p == path)
    }

    /// Drop the picture; a 4K picture alone costs about 24 MiB.
    pub fn clear(&mut self) {
        self.entry = None;
    }
}

/// Pixels for an output of `size` physical pixels, to be stretched over it.
pub fn render(
    source: &Source,
    size: (u32, u32),
    cache: &mut DecodeCache,
) -> Result<RgbaImage, String> {
    match source {
        Source::Color(c) => {
            let (w, h) = plain_size(size);
            Ok(RgbaImage::from_pixel(w, h, rgba(*c)))
        }
        Source::Gradient { top, bottom } => Ok(gradient(*top, *bottom, plain_size(size))),
        Source::Image {
            path,
            fit,
            backdrop,
        } => {
            if size.0 == 0 || size.1 == 0 {
                return Err("output has no size".into());
            }
            let image = cache.get(path)?;
            Ok(compose(image, size, *fit, *backdrop))
        }
    }
}

fn rgba(c: Rgb) -> Rgba<u8> {
    Rgba([c.r, c.g, c.b, 255])
}

/// A vertical gradient of `size`.
pub fn gradient(top: Rgb, bottom: Rgb, size: (u32, u32)) -> RgbaImage {
    let (w, h) = (size.0.max(1), size.1.max(1));
    let rows: Vec<Rgba<u8>> = (0..h)
        .map(|y| rgba(top.mix(bottom, y as f32 / (h - 1).max(1) as f32)))
        .collect();
    RgbaImage::from_fn(w, h, |_, y| rows[y as usize])
}

/// Place `image` on a canvas of `size` according to `fit`.
pub fn compose(image: &RgbImage, size: (u32, u32), fit: Fit, backdrop: Rgb) -> RgbaImage {
    let (w, h) = (size.0.max(1), size.1.max(1));
    let (sw, sh) = (image.width().max(1), image.height().max(1));
    match fit {
        Fit::Stretch => opaque(&resize(image, w, h)),
        Fit::Cover => {
            let factor = (f64::from(w) / f64::from(sw)).max(f64::from(h) / f64::from(sh));
            let crop_w = (f64::from(w) / factor).round().clamp(1.0, f64::from(sw)) as u32;
            let crop_h = (f64::from(h) / factor).round().clamp(1.0, f64::from(sh)) as u32;
            let view =
                imageops::crop_imm(image, (sw - crop_w) / 2, (sh - crop_h) / 2, crop_w, crop_h);
            opaque(&resize(&view.to_image(), w, h))
        }
        Fit::Fit => {
            let factor = (f64::from(w) / f64::from(sw)).min(f64::from(h) / f64::from(sh));
            let fw = (f64::from(sw) * factor).round().clamp(1.0, f64::from(w)) as u32;
            let fh = (f64::from(sh) * factor).round().clamp(1.0, f64::from(h)) as u32;
            let scaled = resize(image, fw, fh);
            let mut canvas = RgbaImage::from_pixel(w, h, rgba(backdrop));
            blit(
                &mut canvas,
                &scaled,
                i64::from((w - fw) / 2),
                i64::from((h - fh) / 2),
            );
            canvas
        }
        Fit::Center => {
            let mut canvas = RgbaImage::from_pixel(w, h, rgba(backdrop));
            let x = (i64::from(w) - i64::from(sw)) / 2;
            let y = (i64::from(h) - i64::from(sh)) / 2;
            blit(&mut canvas, image, x, y);
            canvas
        }
        Fit::Tile => {
            let mut canvas = RgbaImage::new(w, h);
            for (x, y, px) in canvas.enumerate_pixels_mut() {
                let Px([r, g, b]) = *image.get_pixel(x % sw, y % sh);
                *px = Rgba([r, g, b, 255]);
            }
            canvas
        }
    }
}

/// Scale to `w`×`h`. Shrinking by two or more first averages whole blocks
/// of pixels, which is exact for the common case (a 4K picture on a Full
/// HD screen) and many times faster than filtering every source pixel; the
/// bicubic filter only does what is left.
fn resize(image: &RgbImage, w: u32, h: u32) -> RgbImage {
    if image.dimensions() == (w, h) {
        return image.clone();
    }
    let block = (image.width() / w.max(1)).min(image.height() / h.max(1));
    if block >= 2 {
        let shrunk = box_shrink(image, block);
        if shrunk.dimensions() == (w, h) {
            return shrunk;
        }
        return imageops::resize(&shrunk, w, h, FilterType::CatmullRom);
    }
    imageops::resize(image, w, h, FilterType::CatmullRom)
}

/// Average blocks of `block`×`block` pixels; pixels left over at the right
/// and bottom edge (less than one block) are dropped.
fn box_shrink(image: &RgbImage, block: u32) -> RgbImage {
    let k = block.max(1) as usize;
    let (sw, sh) = (image.width() as usize, image.height() as usize);
    let (w, h) = ((sw / k).max(1), (sh / k).max(1));
    let src = image.as_raw();
    let mut out = vec![0u8; w * h * 3];
    let mut sums = vec![0u32; w * 3];
    let area = (k * k) as u32;
    for y in 0..h {
        sums.fill(0);
        for row in 0..k.min(sh) {
            let line = &src[(y * k + row) * sw * 3..][..sw * 3];
            for (x, sum) in sums.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                for px in line[x * k * 3..].as_chunks::<3>().0.iter().take(k) {
                    sum[0] += u32::from(px[0]);
                    sum[1] += u32::from(px[1]);
                    sum[2] += u32::from(px[2]);
                }
            }
        }
        for (dst, sum) in out[y * w * 3..][..w * 3].iter_mut().zip(&sums) {
            *dst = ((sum + area / 2) / area) as u8;
        }
    }
    RgbImage::from_raw(w as u32, h as u32, out).unwrap_or_else(|| image.clone())
}

fn opaque(image: &RgbImage) -> RgbaImage {
    let mut out = RgbaImage::new(image.width(), image.height());
    for (dst, src) in out.pixels_mut().zip(image.pixels()) {
        let Px([r, g, b]) = *src;
        *dst = Rgba([r, g, b, 255]);
    }
    out
}

/// Copy `src` into `canvas` at `(x, y)`, clipped to the canvas.
fn blit(canvas: &mut RgbaImage, src: &RgbImage, x: i64, y: i64) {
    let (cw, ch) = (i64::from(canvas.width()), i64::from(canvas.height()));
    for (sx, sy, px) in src.enumerate_pixels() {
        let (dx, dy) = (x + i64::from(sx), y + i64::from(sy));
        if dx < 0 || dy < 0 || dx >= cw || dy >= ch {
            continue;
        }
        let Px([r, g, b]) = *px;
        canvas.put_pixel(dx as u32, dy as u32, Rgba([r, g, b, 255]));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    const RED: Px<u8> = Px([255, 0, 0]);
    const BACK: Rgb = Rgb::new(1, 2, 3);

    /// 40 x 10 picture: left half red, right half blue.
    fn wide() -> RgbImage {
        RgbImage::from_fn(40, 10, |x, _| if x < 20 { RED } else { Px([0, 0, 255]) })
    }

    fn at(img: &RgbaImage, x: u32, y: u32) -> [u8; 4] {
        img.get_pixel(x, y).0
    }

    #[test]
    fn shrinking_averages_blocks() {
        let mut image = RgbImage::new(4, 4);
        for (x, y, px) in image.enumerate_pixels_mut() {
            *px = Px([if x < 2 { 10 } else { 200 }, (y * 40) as u8, 7]);
        }
        let half = box_shrink(&image, 2);
        assert_eq!(half.dimensions(), (2, 2));
        assert_eq!(*half.get_pixel(0, 0), Px([10, 20, 7]));
        assert_eq!(*half.get_pixel(1, 1), Px([200, 100, 7]));
        // The fast path and the filter agree on the size.
        assert_eq!(resize(&image, 2, 2), half);
        let big = RgbImage::from_pixel(700, 500, Px([9, 9, 9]));
        let small = resize(&big, 300, 200);
        assert_eq!(small.dimensions(), (300, 200));
        assert_eq!(*small.get_pixel(150, 100), Px([9, 9, 9]));
    }

    #[test]
    fn cover_fills_and_centres() {
        let out = compose(&wide(), (20, 20), Fit::Cover, BACK);
        assert_eq!(out.dimensions(), (20, 20));
        // The middle 10 columns of the source fill the output.
        assert_eq!(at(&out, 0, 10), [255, 0, 0, 255]);
        assert_eq!(at(&out, 19, 10), [0, 0, 255, 255]);
        let same = compose(&wide(), (40, 10), Fit::Cover, BACK);
        assert_eq!(same.dimensions(), (40, 10));
        assert_eq!(at(&same, 0, 0), [255, 0, 0, 255]);
        let big = compose(&wide(), (400, 50), Fit::Cover, BACK);
        assert_eq!(big.dimensions(), (400, 50));
        assert!(big.pixels().all(|p| p.0[3] == 255));
    }

    #[test]
    fn fit_letterboxes() {
        let out = compose(&wide(), (40, 40), Fit::Fit, BACK);
        assert_eq!(out.dimensions(), (40, 40));
        assert_eq!(at(&out, 0, 0), [1, 2, 3, 255]);
        assert_eq!(at(&out, 0, 20), [255, 0, 0, 255]);
        assert_eq!(at(&out, 39, 20), [0, 0, 255, 255]);
        assert_eq!(at(&out, 39, 39), [1, 2, 3, 255]);
    }

    #[test]
    fn stretch_center_tile() {
        let out = compose(&wide(), (10, 30), Fit::Stretch, BACK);
        assert_eq!(out.dimensions(), (10, 30));
        assert_eq!(at(&out, 0, 0), [255, 0, 0, 255]);

        let out = compose(&wide(), (60, 20), Fit::Center, BACK);
        assert_eq!(at(&out, 0, 0), [1, 2, 3, 255]);
        assert_eq!(at(&out, 10, 5), [255, 0, 0, 255]);
        assert_eq!(at(&out, 49, 14), [0, 0, 255, 255]);
        assert_eq!(at(&out, 50, 14), [1, 2, 3, 255]);
        // Larger than the output: the middle is cut out.
        let out = compose(&wide(), (20, 4), Fit::Center, BACK);
        assert_eq!(at(&out, 9, 0), [255, 0, 0, 255]);
        assert_eq!(at(&out, 10, 0), [0, 0, 255, 255]);

        let out = compose(&wide(), (100, 25), Fit::Tile, BACK);
        assert_eq!(at(&out, 40, 0), [255, 0, 0, 255]);
        assert_eq!(at(&out, 79, 24), [0, 0, 255, 255]);
    }

    #[test]
    fn plain_sources_are_half_size() {
        let mut cache = DecodeCache::default();
        let c = render(&Source::Color(BACK), (1919, 1080), &mut cache).unwrap();
        assert_eq!(c.dimensions(), (960, 540));
        assert!(c.pixels().all(|p| p.0 == [1, 2, 3, 255]));
        let top = Rgb::new(0, 0, 0);
        let bottom = Rgb::new(255, 255, 255);
        let g = render(&Source::Gradient { top, bottom }, (1920, 1080), &mut cache).unwrap();
        assert_eq!(g.dimensions(), (960, 540));
        assert_eq!(at(&g, 0, 0), [0, 0, 0, 255]);
        assert_eq!(at(&g, 959, 539), [255, 255, 255, 255]);
        assert_eq!(gradient(top, bottom, (0, 0)).dimensions(), (1, 1));
    }

    #[test]
    fn pictures_decode_once_and_errors_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        wide().save(&path).unwrap();
        let mut cache = DecodeCache::default();
        let source = Source::Image {
            path: path.clone(),
            fit: Fit::Cover,
            backdrop: BACK,
        };
        let out = render(&source, (16, 9), &mut cache).unwrap();
        assert_eq!(out.dimensions(), (16, 9));
        assert!(cache.contains(&path));
        std::fs::remove_file(&path).unwrap();
        // Served from the cache although the file is gone.
        assert!(render(&source, (8, 8), &mut cache).is_ok());
        cache.clear();
        assert!(render(&source, (8, 8), &mut cache).is_err());
        assert!(render(&source, (0, 8), &mut cache).is_err());
        std::fs::write(&path, b"not a picture").unwrap();
        assert!(render(&source, (8, 8), &mut cache).is_err());
    }
}
