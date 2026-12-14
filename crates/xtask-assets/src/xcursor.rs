// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Encoder for the Xcursor file format as read by libXcursor and
//! wayland-cursor.
//!
//! Layout (all fields little-endian `u32`):
//!
//! ```text
//! file header   magic "Xcur", header size (16), version, toc entry count
//! toc entry     chunk type, subtype (nominal size), absolute file offset
//! image chunk   header size (36), type, nominal size, version (1),
//!               width, height, xhot, yhot, delay in ms,
//!               width * height pixels as premultiplied ARGB
//! ```
//!
//! Loaders pick the nominal size closest to the requested one and use all
//! images of that size, in file order, as animation frames.

use crate::{Error, Result};

const MAGIC: &[u8; 4] = b"Xcur";
const FILE_HEADER_LEN: u32 = 16;
const FILE_VERSION: u32 = 0x0001_0000;
const TOC_ENTRY_LEN: u32 = 12;
const IMAGE_TYPE: u32 = 0xfffd_0002;
const IMAGE_HEADER_LEN: u32 = 36;
const IMAGE_VERSION: u32 = 1;
/// libXcursor rejects images with a larger width or height.
const MAX_DIMENSION: u32 = 0x7fff;

/// One image of a cursor: a single size of a static cursor or one frame of
/// an animated one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub nominal_size: u32,
    pub width: u32,
    pub height: u32,
    pub xhot: u32,
    pub yhot: u32,
    /// Display time of this frame in milliseconds, 0 for static cursors.
    pub delay: u32,
    /// Row-major premultiplied ARGB pixels, `width * height` entries.
    pub pixels: Vec<u32>,
}

impl Image {
    fn validate(&self) -> Result<()> {
        if self.width == 0 || self.height == 0 {
            return Err(Error::new("xcursor image has zero width or height"));
        }
        if self.width > MAX_DIMENSION || self.height > MAX_DIMENSION {
            return Err(Error::new(format!(
                "xcursor image {}x{} exceeds {MAX_DIMENSION} pixels",
                self.width, self.height
            )));
        }
        if self.xhot >= self.width || self.yhot >= self.height {
            return Err(Error::new(format!(
                "hotspot {},{} lies outside the {}x{} image",
                self.xhot, self.yhot, self.width, self.height
            )));
        }
        let expected = u64::from(self.width) * u64::from(self.height);
        if self.pixels.len() as u64 != expected {
            return Err(Error::new(format!(
                "xcursor image has {} pixels, expected {expected}",
                self.pixels.len()
            )));
        }
        Ok(())
    }
}

/// Encodes the images into one Xcursor file, keeping their order.
pub fn encode(images: &[Image]) -> Result<Vec<u8>> {
    if images.is_empty() {
        return Err(Error::new("an xcursor file needs at least one image"));
    }
    for image in images {
        image.validate()?;
    }
    let count = u32::try_from(images.len()).map_err(|_| Error::new("too many xcursor images"))?;

    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    put(&mut out, FILE_HEADER_LEN);
    put(&mut out, FILE_VERSION);
    put(&mut out, count);

    let mut offset = u64::from(FILE_HEADER_LEN) + u64::from(TOC_ENTRY_LEN) * u64::from(count);
    for image in images {
        let position =
            u32::try_from(offset).map_err(|_| Error::new("xcursor file exceeds 4 GiB"))?;
        put(&mut out, IMAGE_TYPE);
        put(&mut out, image.nominal_size);
        put(&mut out, position);
        offset += u64::from(IMAGE_HEADER_LEN) + 4 * image.pixels.len() as u64;
    }

    for image in images {
        put(&mut out, IMAGE_HEADER_LEN);
        put(&mut out, IMAGE_TYPE);
        put(&mut out, image.nominal_size);
        put(&mut out, IMAGE_VERSION);
        put(&mut out, image.width);
        put(&mut out, image.height);
        put(&mut out, image.xhot);
        put(&mut out, image.yhot);
        put(&mut out, image.delay);
        for &pixel in &image.pixels {
            put(&mut out, pixel);
        }
    }
    Ok(out)
}

fn put(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

/// Packs a premultiplied RGBA pixel into the ARGB word Xcursor expects.
pub fn argb(red: u8, green: u8, blue: u8, alpha: u8) -> u32 {
    u32::from(alpha) << 24 | u32::from(red) << 16 | u32::from(green) << 8 | u32::from(blue)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// Independent reader following libXcursor's rules, used to check the
    /// encoder.
    fn decode(data: &[u8]) -> std::result::Result<Vec<Image>, String> {
        let word = |pos: usize| -> std::result::Result<u32, String> {
            let bytes = data
                .get(pos..pos + 4)
                .ok_or(format!("truncated at {pos}"))?;
            let mut buf = [0; 4];
            buf.copy_from_slice(bytes);
            Ok(u32::from_le_bytes(buf))
        };
        if data.get(0..4) != Some(MAGIC.as_slice()) {
            return Err("bad magic".into());
        }
        let header_len = word(4)? as usize;
        if word(8)? != FILE_VERSION {
            return Err("bad version".into());
        }
        let count = word(12)? as usize;
        let mut images = Vec::new();
        for entry in 0..count {
            let toc = header_len + entry * TOC_ENTRY_LEN as usize;
            if word(toc)? != IMAGE_TYPE {
                return Err("unexpected chunk type".into());
            }
            let subtype = word(toc + 4)?;
            let pos = word(toc + 8)? as usize;
            if word(pos)? != IMAGE_HEADER_LEN
                || word(pos + 4)? != IMAGE_TYPE
                || word(pos + 8)? != subtype
                || word(pos + 12)? != IMAGE_VERSION
            {
                return Err("bad chunk header".into());
            }
            let width = word(pos + 16)?;
            let height = word(pos + 20)?;
            let pixels = (0..(width * height) as usize)
                .map(|i| word(pos + IMAGE_HEADER_LEN as usize + 4 * i))
                .collect::<std::result::Result<Vec<_>, _>>()?;
            images.push(Image {
                nominal_size: subtype,
                width,
                height,
                xhot: word(pos + 24)?,
                yhot: word(pos + 28)?,
                delay: word(pos + 32)?,
                pixels,
            });
        }
        Ok(images)
    }

    fn image(size: u32, delay: u32, seed: u32) -> Image {
        Image {
            nominal_size: size,
            width: size,
            height: size,
            xhot: size / 3,
            yhot: size - 1,
            delay,
            pixels: (0..size * size)
                .map(|i| i.wrapping_mul(2_654_435_761) ^ seed)
                .collect(),
        }
    }

    #[test]
    fn roundtrip_static_and_animated() {
        let images = vec![
            image(24, 33, 1),
            image(24, 33, 2),
            image(32, 33, 3),
            image(32, 33, 4),
            image(48, 0, 5),
        ];
        let data = encode(&images).unwrap();
        assert_eq!(decode(&data).unwrap(), images);
    }

    #[test]
    fn header_and_toc_layout() {
        let images = vec![image(2, 0, 0), image(3, 0, 0)];
        let data = encode(&images).unwrap();
        assert_eq!(&data[0..4], b"Xcur");
        assert_eq!(data[4..8], 16u32.to_le_bytes());
        assert_eq!(data[8..12], 0x0001_0000u32.to_le_bytes());
        assert_eq!(data[12..16], 2u32.to_le_bytes());
        // First chunk follows the two toc entries, the second follows the
        // first chunk's 36 byte header and 2x2 pixels.
        assert_eq!(data[24..28], 40u32.to_le_bytes());
        assert_eq!(data[36..40], (40u32 + 36 + 16).to_le_bytes());
        assert_eq!(data.len(), 40 + 36 + 16 + 36 + 36);
    }

    #[test]
    fn pixels_are_little_endian_argb() {
        let pixel = argb(0x11, 0x22, 0x33, 0x44);
        assert_eq!(pixel, 0x4411_2233);
        let mut img = image(1, 0, 0);
        img.xhot = 0;
        img.yhot = 0;
        img.pixels = vec![pixel];
        let data = encode(&[img]).unwrap();
        assert_eq!(data[data.len() - 4..], [0x33, 0x22, 0x11, 0x44]);
    }

    #[test]
    fn rejects_invalid_images() {
        assert!(encode(&[]).is_err());
        let mut hot = image(4, 0, 0);
        hot.xhot = 4;
        assert!(encode(&[hot]).is_err());
        let mut short = image(4, 0, 0);
        short.pixels.pop();
        assert!(encode(&[short]).is_err());
        let mut empty = image(4, 0, 0);
        empty.width = 0;
        empty.pixels.clear();
        assert!(encode(&[empty]).is_err());
    }
}
