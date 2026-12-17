// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Saving a rotated or mirrored image.
//!
//! JPEG keeps its compressed data: only the EXIF orientation changes (or a
//! minimal EXIF segment is added), which every current viewer honours.
//! PNG, BMP, TIFF and WebP are decoded and written again without loss,
//! keeping 16-bit channels. Re-encoding a JPEG (when its EXIF lacks an
//! orientation tag) or a GIF (palette) loses quality and is only done with
//! the caller's permission. Animations and SVG are not changed in place.
//! The file is replaced atomically and keeps its permissions.

use std::{
    fs,
    io::{Cursor, Write},
    os::unix::fs::PermissionsExt,
    path::Path,
};

use image::{DynamicImage, ImageDecoder};

use crate::{
    error::{ImageError, LossReason, Result},
    exif::{self, OrientationEdit},
    format::{self, Format},
    transform::{Edit, Orientation},
};

/// How the file was written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveMethod {
    /// Only the EXIF orientation of a JPEG changed.
    ExifOrientation,
    /// The pixels were rotated and written again without loss.
    LosslessReencode,
    /// Written again with quality loss, as permitted.
    LossyReencode,
}

/// Applies `edit` to the file at `path`.
///
/// Without `allow_lossy`, an edit that would lose quality fails with
/// [`ImageError::NeedsConfirmation`] and leaves the file alone; ask the
/// user and call again with `allow_lossy = true`.
pub fn save_edit(path: &Path, edit: Edit, allow_lossy: bool) -> Result<SaveMethod> {
    let bytes = fs::read(path)?;
    let name = path.file_name().and_then(|n| n.to_str());
    let fmt = format::sniff(&bytes)
        .or_else(|| name.and_then(format::from_name))
        .ok_or(ImageError::Unsupported)?;
    let (out, method) = edit_bytes(&bytes, fmt, edit, allow_lossy)?;
    replace_file(path, &out)?;
    Ok(method)
}

/// The edited file contents.
pub fn edit_bytes(
    bytes: &[u8],
    fmt: Format,
    edit: Edit,
    allow_lossy: bool,
) -> Result<(Vec<u8>, SaveMethod)> {
    match fmt {
        Format::Jpeg => {
            let current = exif::jpeg_exif(bytes)
                .map(exif::parse)
                .and_then(|m| m.orientation)
                .unwrap_or_default();
            match exif::set_jpeg_orientation(bytes, current.edited(edit)) {
                OrientationEdit::Done(out) => Ok((out, SaveMethod::ExifOrientation)),
                OrientationEdit::NotJpeg => Err(ImageError::Decode("not a JPEG".into())),
                OrientationEdit::NoTag => {
                    if !allow_lossy {
                        return Err(ImageError::NeedsConfirmation(LossReason::JpegRecompression));
                    }
                    let img = load(bytes, fmt)?;
                    let rotated = rotate_dynamic(img, Orientation::Normal.edited(edit));
                    let mut out = Vec::new();
                    let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92);
                    rotated
                        .to_rgb8()
                        .write_with_encoder(enc)
                        .map_err(|e| ImageError::Encode(e.to_string()))?;
                    Ok((out, SaveMethod::LossyReencode))
                }
            }
        }
        Format::Gif => {
            if is_animated_gif(bytes) {
                return Err(ImageError::NotPossible(
                    "animations cannot be rotated in place",
                ));
            }
            if !allow_lossy {
                return Err(ImageError::NeedsConfirmation(LossReason::GifPalette));
            }
            let img = rotate_dynamic(load(bytes, fmt)?, Orientation::Normal.edited(edit));
            Ok((
                encode(&img, image::ImageFormat::Gif)?,
                SaveMethod::LossyReencode,
            ))
        }
        Format::WebP => {
            let d = image::codecs::webp::WebPDecoder::new(Cursor::new(bytes))?;
            if d.has_animation() {
                return Err(ImageError::NotPossible(
                    "animations cannot be rotated in place",
                ));
            }
            // The WebP encoder writes lossless files: no quality is lost
            // even if the original was lossy, the file only grows.
            let img = rotate_dynamic(load(bytes, fmt)?, Orientation::Normal.edited(edit));
            let img = DynamicImage::ImageRgba8(img.to_rgba8());
            Ok((
                encode(&img, image::ImageFormat::WebP)?,
                SaveMethod::LosslessReencode,
            ))
        }
        Format::Png | Format::Bmp | Format::Tiff => {
            let icc = icc_profile(bytes, fmt);
            let img = rotate_dynamic(load(bytes, fmt)?, Orientation::Normal.edited(edit));
            let out = if fmt == Format::Png {
                let mut out = Vec::new();
                let mut enc = image::codecs::png::PngEncoder::new(&mut out);
                if let Some(icc) = icc {
                    // An encoder that cannot embed it writes the pixels
                    // anyway; colours of profile-less viewers are unchanged.
                    let _ = image::ImageEncoder::set_icc_profile(&mut enc, icc);
                }
                img.write_with_encoder(enc)
                    .map_err(|e| ImageError::Encode(e.to_string()))?;
                out
            } else {
                encode(&img, fmt.to_image().ok_or(ImageError::Unsupported)?)?
            };
            Ok((out, SaveMethod::LosslessReencode))
        }
        Format::Ico => Err(ImageError::NotPossible("icons cannot be rotated in place")),
        Format::Svg => Err(ImageError::NotPossible(
            "vector images cannot be rotated in place",
        )),
    }
}

fn load(bytes: &[u8], fmt: Format) -> Result<DynamicImage> {
    let f = fmt.to_image().ok_or(ImageError::Unsupported)?;
    Ok(image::load_from_memory_with_format(bytes, f)?)
}

fn icc_profile(bytes: &[u8], fmt: Format) -> Option<Vec<u8>> {
    let f = fmt.to_image()?;
    let mut d = image::ImageReader::with_format(Cursor::new(bytes), f)
        .into_decoder()
        .ok()?;
    d.icc_profile().ok().flatten()
}

fn is_animated_gif(bytes: &[u8]) -> bool {
    use image::AnimationDecoder;
    image::codecs::gif::GifDecoder::new(Cursor::new(bytes))
        .map(|d| d.into_frames().take(2).count() > 1)
        .unwrap_or(false)
}

fn rotate_dynamic(mut img: DynamicImage, o: Orientation) -> DynamicImage {
    // Both types use the EXIF numbering.
    if let Some(o) = image::metadata::Orientation::from_exif(o.to_exif()) {
        img.apply_orientation(o);
    }
    img
}

fn encode(img: &DynamicImage, f: image::ImageFormat) -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, f)
        .map_err(|e| ImageError::Encode(e.to_string()))?;
    Ok(out.into_inner())
}

/// Writes `data` to a temporary file next to `path` and renames it over
/// the original, so a crash never leaves a half-written image.
fn replace_file(path: &Path, data: &[u8]) -> Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let perms = fs::metadata(path)?.permissions();
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    let result = (|| -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(data)?;
        f.set_permissions(fs::Permissions::from_mode(perms.mode()))?;
        f.sync_all()?;
        fs::rename(&tmp, path)?;
        fs::File::open(dir)?.sync_all()
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    Ok(result?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> image::RgbaImage {
        image::RgbaImage::from_fn(4, 2, |x, y| {
            image::Rgba([x as u8 * 60, y as u8 * 100, 7, 255])
        })
    }

    fn write(dir: &Path, name: &str, f: image::ImageFormat) -> Result<std::path::PathBuf> {
        let p = dir.join(name);
        let img = DynamicImage::ImageRgba8(sample());
        let img = if f == image::ImageFormat::Jpeg {
            DynamicImage::ImageRgb8(img.to_rgb8())
        } else {
            img
        };
        img.save_with_format(&p, f).map_err(ImageError::from)?;
        Ok(p)
    }

    #[test]
    fn jpeg_rotation_is_lossless() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let p = write(dir.path(), "a.jpg", image::ImageFormat::Jpeg)?;
        let before = fs::read(&p)?;
        assert_eq!(
            save_edit(&p, Edit::RotateClockwise, false)?,
            SaveMethod::ExifOrientation
        );
        assert_eq!(
            save_edit(&p, Edit::RotateClockwise, false)?,
            SaveMethod::ExifOrientation
        );
        let after = fs::read(&p)?;
        let o = exif::jpeg_exif(&after)
            .map(exif::parse)
            .and_then(|m| m.orientation);
        assert_eq!(o, Some(Orientation::Rotate180));
        // The compressed image data is byte for byte the same.
        assert!(after.ends_with(&before[before.len() - 100..]));
        let d = crate::decode::decode_file(&p, &crate::decode::DecodeOptions::default())?;
        assert_eq!(d.orientation, Orientation::Rotate180);
        assert_eq!(d.image.dimensions(), (4, 2));
        Ok(())
    }

    #[test]
    fn png_is_reencoded_losslessly() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let p = write(dir.path(), "a.png", image::ImageFormat::Png)?;
        fs::set_permissions(&p, fs::Permissions::from_mode(0o640))?;
        assert_eq!(
            save_edit(&p, Edit::RotateClockwise, false)?,
            SaveMethod::LosslessReencode
        );
        let img = image::open(&p)?.to_rgba8();
        assert_eq!(img, Orientation::Rotate90.apply(sample()));
        assert_eq!(fs::metadata(&p)?.permissions().mode() & 0o777, 0o640);
        assert_eq!(
            save_edit(&p, Edit::FlipHorizontal, false)?,
            SaveMethod::LosslessReencode
        );
        let img = image::open(&p)?.to_rgba8();
        assert_eq!(
            img,
            Orientation::Rotate90
                .then(Orientation::FlipHorizontal)
                .apply(sample())
        );
        // No temporary file is left behind.
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        Ok(())
    }

    #[test]
    fn lossy_cases_ask_first() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let p = write(dir.path(), "a.gif", image::ImageFormat::Gif)?;
        let before = fs::read(&p)?;
        assert!(matches!(
            save_edit(&p, Edit::Rotate180, false),
            Err(ImageError::NeedsConfirmation(LossReason::GifPalette))
        ));
        assert_eq!(fs::read(&p)?, before);
        assert_eq!(
            save_edit(&p, Edit::Rotate180, true)?,
            SaveMethod::LossyReencode
        );
        // A JPEG whose EXIF has no orientation tag needs recompression.
        let mut jpeg = fs::read(write(dir.path(), "b.jpg", image::ImageFormat::Jpeg)?)?;
        let tiff: &[u8] = b"MM\0*\0\0\0\x08\0\0\0\0\0\0";
        let mut seg = vec![0xFF, 0xE1];
        seg.extend_from_slice(&((tiff.len() + 8) as u16).to_be_bytes());
        seg.extend_from_slice(b"Exif\0\0");
        seg.extend_from_slice(tiff);
        jpeg.splice(2..2, seg);
        let q = dir.path().join("c.jpg");
        fs::write(&q, &jpeg)?;
        assert!(matches!(
            save_edit(&q, Edit::RotateClockwise, false),
            Err(ImageError::NeedsConfirmation(LossReason::JpegRecompression))
        ));
        assert_eq!(
            save_edit(&q, Edit::RotateClockwise, true)?,
            SaveMethod::LossyReencode
        );
        let r = image::open(&q)?;
        assert_eq!((r.width(), r.height()), (2, 4));
        let svg = dir.path().join("d.svg");
        fs::write(
            &svg,
            b"<svg xmlns='http://www.w3.org/2000/svg' width='4' height='2'/>",
        )?;
        assert!(matches!(
            save_edit(&svg, Edit::RotateClockwise, true),
            Err(ImageError::NotPossible(_))
        ));
        Ok(())
    }
}
