// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Decoding with a target size and a hard memory limit.
//!
//! The header is read first; an image whose pixels would exceed the limit
//! is refused with [`ImageError::TooLarge`] before any pixel buffer is
//! allocated, and the limit is also handed to the decoders, so a file that
//! lies in its header cannot get past it either. With a target size JPEG
//! is decoded at 1/2, 1/4 or 1/8 scale directly from the DCT coefficients
//! (a 24 MP photo fits a screen at 1/4 scale with a sixteenth of the
//! memory), SVG is rendered at the target size, and other formats are
//! scaled down after decoding.

use std::{io::Cursor, path::Path, time::Duration};

use image::{AnimationDecoder, ImageDecoder, RgbaImage};

use crate::{
    error::{ImageError, Result},
    exif::{self, Metadata},
    format::{self, Format},
    transform::Orientation,
};

/// Memory limits for one image.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Limits {
    /// Most bytes of decoded RGBA pixels (all frames of an animation
    /// together).
    pub max_bytes: u64,
    /// Largest width or height accepted.
    pub max_dimension: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_bytes: 512 << 20,
            max_dimension: 65_535,
        }
    }
}

/// What to decode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct DecodeOptions {
    /// Box the result has to fit into (after orientation). `None` decodes
    /// at full size. Raster images are never enlarged; SVG is rendered to
    /// fill the box.
    pub target: Option<(u32, u32)>,
    /// Memory limits.
    pub limits: Limits,
    /// Decode all frames of animated GIF and WebP.
    pub animate: bool,
}

/// One frame of an animation.
#[derive(Clone, Debug, PartialEq)]
pub struct AnimationFrame {
    /// Pixels, the full canvas.
    pub image: RgbaImage,
    /// How long it stays.
    pub delay: Duration,
}

/// A decoded image.
#[derive(Clone, Debug, PartialEq)]
pub struct Decoded {
    /// Detected format.
    pub format: Format,
    /// Pixels (straight RGBA) with the orientation applied; for an
    /// animation the first frame.
    pub image: RgbaImage,
    /// Natural size with the orientation applied: what 100 % zoom means.
    /// Larger than `image` when decoded for a target size.
    pub full_size: (u32, u32),
    /// The orientation that was applied.
    pub orientation: Orientation,
    /// EXIF metadata.
    pub metadata: Metadata,
    /// All frames when the file is animated and animation was requested.
    pub frames: Vec<AnimationFrame>,
}

impl Decoded {
    /// Bytes of pixel memory held.
    pub fn memory(&self) -> u64 {
        let px = |i: &RgbaImage| u64::from(i.width()) * u64::from(i.height()) * 4;
        px(&self.image) + self.frames.iter().map(|f| px(&f.image)).sum::<u64>()
    }

    /// Whether this is an animation with more than one frame.
    pub fn is_animated(&self) -> bool {
        self.frames.len() > 1
    }
}

/// Reads and decodes a file.
pub fn decode_file(path: &Path, options: &DecodeOptions) -> Result<Decoded> {
    let bytes = std::fs::read(path)?;
    let name = path.file_name().and_then(|n| n.to_str());
    decode_bytes(&bytes, name, options)
}

/// Decodes file contents; `name` helps when the content is ambiguous.
pub fn decode_bytes(bytes: &[u8], name: Option<&str>, options: &DecodeOptions) -> Result<Decoded> {
    let fmt = format::sniff(bytes)
        .or_else(|| name.and_then(format::from_name))
        .ok_or(ImageError::Unsupported)?;
    if !fmt.supported() {
        return Err(ImageError::Unsupported);
    }
    if fmt == Format::Svg {
        return decode_svg(bytes, options);
    }
    decode_raster(bytes, fmt, options)
}

fn too_large(w: u32, h: u32, limits: &Limits) -> Option<ImageError> {
    let bytes = u64::from(w) * u64::from(h) * 4;
    (w > limits.max_dimension || h > limits.max_dimension || bytes > limits.max_bytes).then_some(
        ImageError::TooLarge {
            width: w,
            height: h,
            limit: limits.max_bytes,
        },
    )
}

/// Size that fits `(w, h)` into `target` keeping the aspect ratio, never
/// larger than the original unless `enlarge`.
pub fn fit_size((w, h): (u32, u32), (tw, th): (u32, u32), enlarge: bool) -> (u32, u32) {
    if w == 0 || h == 0 || tw == 0 || th == 0 {
        return (w.max(1), h.max(1));
    }
    let scale = (f64::from(tw) / f64::from(w)).min(f64::from(th) / f64::from(h));
    let scale = if enlarge { scale } else { scale.min(1.0) };
    (
        ((f64::from(w) * scale).round() as u32).max(1),
        ((f64::from(h) * scale).round() as u32).max(1),
    )
}

fn image_limits(limits: &Limits) -> image::Limits {
    let mut l = image::Limits::default();
    l.max_image_width = Some(limits.max_dimension);
    l.max_image_height = Some(limits.max_dimension);
    // Decoders may need some working memory besides the output.
    l.max_alloc = Some(limits.max_bytes.saturating_add(limits.max_bytes / 4));
    l
}

fn decode_raster(bytes: &[u8], fmt: Format, options: &DecodeOptions) -> Result<Decoded> {
    let image_format = fmt.to_image().ok_or(ImageError::Unsupported)?;
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), image_format);
    reader.limits(image_limits(&options.limits));
    let mut decoder = reader.into_decoder()?;
    let (w, h) = decoder.dimensions();

    let raw_exif = if fmt == Format::Jpeg {
        exif::jpeg_exif(bytes).map(<[u8]>::to_vec)
    } else {
        decoder.exif_metadata().ok().flatten()
    };
    let metadata = raw_exif.as_deref().map(exif::parse).unwrap_or_default();
    let orientation = if fmt == Format::Jpeg {
        metadata.orientation.unwrap_or_default()
    } else {
        decoder
            .orientation()
            .ok()
            .and_then(|o| Orientation::from_exif(o.to_exif()))
            .unwrap_or_default()
    };
    let full_size = orientation.apply_size((w, h));
    // The target box in stored (unrotated) coordinates.
    let stored_target = options.target.map(|t| {
        if orientation.swaps_axes() {
            (t.1, t.0)
        } else {
            t
        }
    });

    // DCT scaling pays off from a quarter of the size on; above that the
    // faster full decoder plus halving wins.
    if let (Format::Jpeg, Some(t)) = (fmt, stored_target) {
        let fitted = fit_size((w, h), t, false);
        if fitted.0 <= w / 4 && fitted.1 <= h / 4 {
            let img = decode_jpeg_scaled(bytes, fitted, &options.limits)?;
            return Ok(Decoded {
                format: fmt,
                image: orientation.apply(img),
                full_size,
                orientation,
                metadata,
                frames: Vec::new(),
            });
        }
    }
    if let Some(e) = too_large(w, h, &options.limits) {
        return Err(e);
    }

    let animated = options.animate
        && match fmt {
            Format::Gif => true,
            Format::WebP => image::codecs::webp::WebPDecoder::new(Cursor::new(bytes))
                .map(|d| d.has_animation())
                .unwrap_or(false),
            _ => false,
        };
    if animated {
        drop(decoder);
        let frames = decode_frames(bytes, fmt, options, orientation, stored_target)?;
        if let Some(first) = frames.first() {
            return Ok(Decoded {
                format: fmt,
                image: first.image.clone(),
                full_size,
                orientation,
                metadata,
                frames,
            });
        }
        return Err(ImageError::Decode("animation without frames".into()));
    }

    let img = image::DynamicImage::from_decoder(decoder)?;
    let mut rgba = img.to_rgba8();
    if let Some(t) = stored_target {
        rgba = shrink(rgba, t);
    }
    Ok(Decoded {
        format: fmt,
        image: orientation.apply(rgba),
        full_size,
        orientation,
        metadata,
        frames: Vec::new(),
    })
}

/// Scales down to fit `target`; smaller images stay as they are. Halving
/// with a box filter does the bulk cheaply, a final bilinear step (a
/// factor between 0.5 and 1) reaches the exact size.
fn shrink(mut img: RgbaImage, target: (u32, u32)) -> RgbaImage {
    let (nw, nh) = fit_size(img.dimensions(), target, false);
    if (nw, nh) == img.dimensions() {
        return img;
    }
    while img.width() / 2 >= nw && img.height() / 2 >= nh {
        img = crate::mipmap::halve(&img);
    }
    if (nw, nh) == img.dimensions() {
        return img;
    }
    crate::mipmap::scale_bilinear(&img, nw, nh)
}

fn decode_jpeg_scaled(bytes: &[u8], target: (u32, u32), limits: &Limits) -> Result<RgbaImage> {
    let mut d = jpeg_decoder::Decoder::new(Cursor::new(bytes));
    d.set_max_decoding_buffer_size(usize::try_from(limits.max_bytes).unwrap_or(usize::MAX));
    let clamp = |v: u32| u16::try_from(v.max(1)).unwrap_or(u16::MAX);
    let (sw, sh) = d
        .scale(clamp(target.0), clamp(target.1))
        .map_err(|e| ImageError::Decode(e.to_string()))?;
    let (sw, sh) = (u32::from(sw), u32::from(sh));
    if let Some(e) = too_large(sw, sh, limits) {
        return Err(e);
    }
    let pixels = d.decode().map_err(|e| ImageError::Decode(e.to_string()))?;
    let info = d
        .info()
        .ok_or_else(|| ImageError::Decode("missing JPEG header".into()))?;
    let n = (sw as usize) * (sh as usize);
    let mut rgba = Vec::with_capacity(n * 4);
    match info.pixel_format {
        jpeg_decoder::PixelFormat::L8 => {
            for &l in pixels.iter().take(n) {
                rgba.extend_from_slice(&[l, l, l, 255]);
            }
        }
        jpeg_decoder::PixelFormat::L16 => {
            for c in pixels.as_chunks::<2>().0.iter().take(n) {
                // Big-endian samples; the high byte is the 8-bit value.
                rgba.extend_from_slice(&[c[0], c[0], c[0], 255]);
            }
        }
        jpeg_decoder::PixelFormat::RGB24 => {
            for c in pixels.as_chunks::<3>().0.iter().take(n) {
                rgba.extend_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
        jpeg_decoder::PixelFormat::CMYK32 => {
            // Adobe CMYK JPEGs store inverted values, which the decoder
            // passes through; multiplying by K then gives RGB.
            for c in pixels.as_chunks::<4>().0.iter().take(n) {
                let k = u16::from(c[3]);
                let ch = |v: u8| ((u16::from(v) * k + 127) / 255) as u8;
                rgba.extend_from_slice(&[ch(c[0]), ch(c[1]), ch(c[2]), 255]);
            }
        }
    }
    let img = RgbaImage::from_raw(sw, sh, rgba)
        .ok_or_else(|| ImageError::Decode("short JPEG data".into()))?;
    Ok(shrink(img, target))
}

/// GIFs and WebPs that ask for no delay are shown at 10 frames per second,
/// as browsers do; many old GIFs rely on it.
fn frame_delay(d: image::Delay) -> Duration {
    let (num, den) = d.numer_denom_ms();
    let ms = num.checked_div(den).unwrap_or(0);
    if ms < 20 {
        Duration::from_millis(100)
    } else {
        Duration::from_millis(u64::from(ms))
    }
}

fn decode_frames(
    bytes: &[u8],
    fmt: Format,
    options: &DecodeOptions,
    orientation: Orientation,
    target: Option<(u32, u32)>,
) -> Result<Vec<AnimationFrame>> {
    let frames: image::Frames<'_> = match fmt {
        Format::Gif => {
            let mut d = image::codecs::gif::GifDecoder::new(Cursor::new(bytes))?;
            d.set_limits(image_limits(&options.limits))?;
            d.into_frames()
        }
        _ => {
            let mut d = image::codecs::webp::WebPDecoder::new(Cursor::new(bytes))?;
            d.set_limits(image_limits(&options.limits))?;
            d.into_frames()
        }
    };
    let mut out = Vec::new();
    let mut total: u64 = 0;
    for frame in frames {
        let frame = frame?;
        let delay = frame_delay(frame.delay());
        let mut img = frame.into_buffer();
        if let Some(t) = target {
            img = shrink(img, t);
        }
        total += u64::from(img.width()) * u64::from(img.height()) * 4;
        if total > options.limits.max_bytes {
            // An animation over the limit is shown as a still image rather
            // than not at all.
            tracing::warn!(
                frames = out.len(),
                "animation exceeds the memory limit, showing its first frame"
            );
            out.truncate(1);
            break;
        }
        out.push(AnimationFrame {
            image: orientation.apply(img),
            delay,
        });
    }
    Ok(out)
}

fn decode_svg(bytes: &[u8], options: &DecodeOptions) -> Result<Decoded> {
    use resvg::tiny_skia::{Pixmap, Transform};
    let tree = resvg::usvg::Tree::from_data(
        bytes,
        &resvg::usvg::Options::default(),
        &resvg::usvg::Resolvers::default(),
    )
    .map_err(|e| ImageError::Decode(e.to_string()))?;
    let size = tree.size();
    let (vw, vh) = (size.width(), size.height());
    if !(vw > 0.0 && vh > 0.0 && vw.is_finite() && vh.is_finite()) {
        return Err(ImageError::Decode("SVG without a size".into()));
    }
    let natural = (vw.ceil() as u32, vh.ceil() as u32);
    let (w, h) = match options.target {
        Some(t) => fit_size(natural, t, true),
        None => natural,
    };
    if let Some(e) = too_large(w, h, &options.limits) {
        return Err(e);
    }
    let mut pixmap = Pixmap::new(w, h).ok_or_else(|| ImageError::Decode("empty SVG".into()))?;
    let scale = (w as f32 / vw).min(h as f32 / vh);
    resvg::render(
        &tree,
        Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for p in pixmap.pixels() {
        let c = p.demultiply();
        rgba.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    let image =
        RgbaImage::from_raw(w, h, rgba).ok_or_else(|| ImageError::Decode("SVG render".into()))?;
    Ok(Decoded {
        format: Format::Svg,
        image,
        full_size: natural,
        orientation: Orientation::Normal,
        metadata: Metadata::default(),
        frames: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fitting() {
        assert_eq!(fit_size((4000, 3000), (800, 800), false), (800, 600));
        assert_eq!(fit_size((100, 50), (800, 800), false), (100, 50));
        assert_eq!(fit_size((100, 50), (800, 800), true), (800, 400));
        assert_eq!(fit_size((1, 10000), (100, 100), false), (1, 100));
        assert_eq!(fit_size((0, 0), (100, 100), false), (1, 1));
    }

    #[test]
    fn limit_check() {
        let l = Limits {
            max_bytes: 400,
            max_dimension: 50,
        };
        assert!(too_large(10, 10, &l).is_none());
        assert!(too_large(11, 10, &l).is_some());
        assert!(too_large(51, 1, &l).is_some());
    }

    #[test]
    fn frame_delays() {
        assert_eq!(
            frame_delay(image::Delay::from_numer_denom_ms(0, 1)),
            Duration::from_millis(100)
        );
        assert_eq!(
            frame_delay(image::Delay::from_numer_denom_ms(40, 1)),
            Duration::from_millis(40)
        );
    }
}
