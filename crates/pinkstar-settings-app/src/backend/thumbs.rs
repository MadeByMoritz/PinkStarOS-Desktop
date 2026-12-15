// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Small previews of background pictures and of the user picture.
//!
//! Decoding a 6 megapixel JPEG takes longer than a frame, so previews are
//! made on a worker thread and kept as PNG in the cache directory; the key
//! holds path, size and modification time, so a replaced picture gets a new
//! preview.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use image::{imageops, RgbaImage};
use pinkstar_settings::background::{render, Fit};
use pinkstar_settings::Rgb;

/// Pixel size of a background preview: its cell at scale 2.
pub const SIZE: (u32, u32) = (240, 150);

/// Pixel edge of the user picture preview: 96 logical pixels at scale 2.
pub const AVATAR_PREVIEW: u32 = 192;

/// FNV-1a over the bytes, stable across runs unlike `std::hash`.
fn fnv(bytes: impl IntoIterator<Item = u8>) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Cache file name for a picture with the given facts.
pub fn cache_name(path: &Path, len: u64, mtime: u64) -> String {
    let text = format!("{}\n{len}\n{mtime}\n{}x{}", path.display(), SIZE.0, SIZE.1);
    format!("{:016x}.png", fnv(text.bytes()))
}

fn cache_path(dir: &Path, path: &Path) -> Option<PathBuf> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    Some(dir.join(cache_name(path, meta.len(), mtime)))
}

fn read_png(path: &Path) -> Option<RgbaImage> {
    let img = image::open(path).ok()?.into_rgba8();
    (img.dimensions() == SIZE).then_some(img)
}

/// The preview of a background picture, from the cache when possible.
pub fn background(path: &Path, cache: Option<&Path>) -> Result<RgbaImage, String> {
    let cached = cache.and_then(|dir| cache_path(dir, path));
    if let Some(img) = cached.as_deref().and_then(read_png) {
        return Ok(img);
    }
    let full = render::decode(path)?;
    let thumb = render::compose(&full, SIZE, Fit::Cover, Rgb::new(0, 0, 0));
    if let Some(file) = cached {
        // A cache that cannot be written only costs time on the next start.
        let saved = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .map_err(|e| e.to_string())
            .and_then(|()| thumb.save(&file).map_err(|e| e.to_string()));
        if let Err(e) = saved {
            tracing::debug!("preview cache {}: {e}", file.display());
        }
    }
    Ok(thumb)
}

/// A user picture file (AccountsService stores them without extension)
/// scaled to the preview size, cut to a centred square.
pub fn avatar(path: &Path) -> Result<RgbaImage, String> {
    let reader = image::ImageReader::open(path)
        .and_then(|r| r.with_guessed_format())
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let img = reader
        .decode()
        .map_err(|e| format!("{}: {e}", path.display()))?
        .into_rgba8();
    Ok(square(&img, AVATAR_PREVIEW))
}

/// The largest centred square of `img`, scaled to `side`.
pub fn square(img: &RgbaImage, side: u32) -> RgbaImage {
    let (w, h) = img.dimensions();
    let s = w.min(h).max(1);
    let view = imageops::crop_imm(img, (w - s.min(w)) / 2, (h - s.min(h)) / 2, s, s);
    imageops::resize(&*view, side, side, imageops::FilterType::CatmullRom)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_names_change_with_the_file() {
        let p = Path::new("/a/b.jpg");
        let a = cache_name(p, 10, 100);
        assert_eq!(a, cache_name(p, 10, 100));
        assert_ne!(a, cache_name(p, 11, 100));
        assert_ne!(a, cache_name(p, 10, 101));
        assert_ne!(a, cache_name(Path::new("/a/c.jpg"), 10, 100));
        assert!(a.ends_with(".png") && a.len() == 20);
    }

    #[test]
    fn previews_are_made_once_and_cached() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let src = dir.path().join("motiv-800x600.png");
        RgbaImage::from_pixel(80, 60, image::Rgba([200, 10, 90, 255]))
            .save(&src)
            .unwrap_or_else(|e| panic!("{e}"));
        let cache = dir.path().join("cache");
        let a = background(&src, Some(&cache)).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(a.dimensions(), SIZE);
        assert_eq!(std::fs::read_dir(&cache).map(|d| d.count()).unwrap_or(0), 1);
        let b = background(&src, Some(&cache)).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(a, b);
        assert!(background(&dir.path().join("fehlt.jpg"), None).is_err());
    }

    #[test]
    fn avatars_are_square() {
        let img = RgbaImage::from_pixel(300, 200, image::Rgba([1, 2, 3, 255]));
        assert_eq!(square(&img, 64).dimensions(), (64, 64));
    }
}
