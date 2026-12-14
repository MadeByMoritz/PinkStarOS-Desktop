// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Small pixel operations on premultiplied RGBA pixmaps.

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use resvg::tiny_skia::Pixmap;

use crate::{Context, Result};

/// An opaque or translucent color with straight (not premultiplied) alpha.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub alpha: u8,
}

impl Rgba {
    pub const fn opaque(red: u8, green: u8, blue: u8) -> Self {
        Self {
            red,
            green,
            blue,
            alpha: 255,
        }
    }

    /// Parses `#rrggbb`.
    pub fn parse_hex(text: &str) -> Option<Self> {
        let hex = text.strip_prefix('#')?;
        if hex.len() != 6 || !hex.is_ascii() {
            return None;
        }
        let channel = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        Some(Self::opaque(channel(0)?, channel(2)?, channel(4)?))
    }

    fn premultiplied(self) -> [u8; 4] {
        let scale = |c: u8| mul_div255(c, self.alpha);
        [
            scale(self.red),
            scale(self.green),
            scale(self.blue),
            self.alpha,
        ]
    }
}

/// `a * b / 255`, rounded.
fn mul_div255(a: u8, b: u8) -> u8 {
    let product = u32::from(a) * u32::from(b) + 128;
    ((product + (product >> 8)) >> 8) as u8
}

/// Composites a premultiplied pixel over another one.
fn over(dst: &mut [u8], src: [u8; 4]) {
    let keep = 255 - src[3];
    for (d, s) in dst.iter_mut().zip(src) {
        *d = s.saturating_add(mul_div255(*d, keep));
    }
}

/// Fills a rectangle, clipped to the pixmap, blending with source-over.
pub fn fill_rect(dst: &mut Pixmap, x: i32, y: i32, width: u32, height: u32, color: Rgba) {
    let src = color.premultiplied();
    let dst_width = dst.width() as i32;
    let dst_height = dst.height() as i32;
    let data = dst.data_mut();
    for py in y.max(0)..(y + height as i32).min(dst_height) {
        for px in x.max(0)..(x + width as i32).min(dst_width) {
            let at = 4 * (py * dst_width + px) as usize;
            over(&mut data[at..at + 4], src);
        }
    }
}

/// Draws `src` onto `dst` at `x`,`y`, enlarging every pixel to a
/// `zoom` x `zoom` block (nearest neighbour), blending with source-over.
pub fn blit(dst: &mut Pixmap, src: &Pixmap, x: i32, y: i32, zoom: u32) {
    let dst_width = dst.width() as i32;
    let dst_height = dst.height() as i32;
    let src_width = src.width() as usize;
    let zoom = zoom.max(1) as i32;
    let src_data = src.data();
    let data = dst.data_mut();
    for sy in 0..src.height() as i32 {
        for sx in 0..src.width() as i32 {
            let at = 4 * (sy as usize * src_width + sx as usize);
            let mut pixel = [0; 4];
            pixel.copy_from_slice(&src_data[at..at + 4]);
            if pixel[3] == 0 {
                continue;
            }
            for dy in 0..zoom {
                for dx in 0..zoom {
                    let px = x + sx * zoom + dx;
                    let py = y + sy * zoom + dy;
                    if px < 0 || py < 0 || px >= dst_width || py >= dst_height {
                        continue;
                    }
                    let to = 4 * (py * dst_width + px) as usize;
                    over(&mut data[to..to + 4], pixel);
                }
            }
        }
    }
}

/// Blurs a single channel in place with a Gaussian of the given standard
/// deviation in pixels. Values outside the image count as zero.
pub fn gaussian_blur(values: &mut [f32], width: usize, height: usize, sigma: f32) {
    if sigma <= 0.0 || width == 0 || height == 0 {
        return;
    }
    let radius = (3.0 * sigma).ceil() as isize;
    let mut kernel: Vec<f32> = (-radius..=radius)
        .map(|i| (-((i * i) as f32) / (2.0 * sigma * sigma)).exp())
        .collect();
    let sum: f32 = kernel.iter().sum();
    kernel.iter_mut().for_each(|k| *k /= sum);

    let mut scratch = vec![0.0; values.len()];
    let convolve =
        |src: &[f32], dst: &mut [f32], stride: usize, len: usize, lines: usize, step: usize| {
            for line in 0..lines {
                for i in 0..len as isize {
                    let mut acc = 0.0;
                    for (k, weight) in kernel.iter().enumerate() {
                        let j = i + k as isize - radius;
                        if j >= 0 && (j as usize) < len {
                            acc += weight * src[line * step + j as usize * stride];
                        }
                    }
                    dst[line * step + i as usize * stride] = acc;
                }
            }
        };
    convolve(values, &mut scratch, 1, width, height, width);
    convolve(&scratch, values, width, height, width, 1);
}

/// How blurry the edges of an image are: 0 when every pixel is either fully
/// transparent or fully opaque and either as dark as `dark_luma` or white,
/// growing with every pixel in between. Comparing renderings of the same
/// shape at different sub-pixel offsets finds the one that hits the pixel
/// grid best.
pub fn edge_blur(pixmap: &Pixmap, dark_luma: f32) -> f32 {
    pixmap
        .pixels()
        .iter()
        .filter(|pixel| pixel.alpha() > 0)
        .map(|pixel| {
            let alpha = f32::from(pixel.alpha()) / 255.0;
            let color = pixel.demultiply();
            let luma = (0.2126 * f32::from(color.red())
                + 0.7152 * f32::from(color.green())
                + 0.0722 * f32::from(color.blue()))
                / 255.0;
            let tone = ((luma - dark_luma) / (1.0 - dark_luma)).clamp(0.0, 1.0);
            alpha * (1.0 - alpha) + alpha * tone * (1.0 - tone)
        })
        .sum()
}

/// Brightens the pixels just inside the top left edge of every shape, like
/// light catching a bevel. Works on the rendered image, so it suits small
/// sizes where a drawn highlight would be lost.
pub fn light_edge(pixmap: &mut Pixmap, strength: f32) {
    let width = pixmap.width() as i32;
    let height = pixmap.height() as i32;
    let solid: Vec<bool> = pixmap.pixels().iter().map(|p| p.alpha() >= 160).collect();
    let at = |x: i32, y: i32| {
        x >= 0 && y >= 0 && x < width && y < height && solid[(y * width + x) as usize]
    };
    let alpha = (strength.clamp(0.0, 1.0) * 255.0).round() as u8;
    for y in 0..height {
        for x in 0..width {
            // Second pixel in from an edge that faces up or left: the first
            // one is the contour.
            let inside = at(x, y) && at(x - 1, y - 1) && at(x, y - 1) && at(x - 1, y);
            let edge = !at(x - 2, y - 2) || !at(x, y - 2) || !at(x - 2, y);
            if inside && edge {
                fill_rect(
                    pixmap,
                    x,
                    y,
                    1,
                    1,
                    Rgba {
                        red: 255,
                        green: 255,
                        blue: 255,
                        alpha,
                    },
                );
            }
        }
    }
}

/// Writes the pixmap as an 8-bit RGBA PNG.
pub fn write_png(pixmap: &Pixmap, path: &Path) -> Result<()> {
    let file = File::create(path).context(|| format!("cannot create {}", path.display()))?;
    let mut encoder = png::Encoder::new(BufWriter::new(file), pixmap.width(), pixmap.height());
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .context(|| format!("cannot write {}", path.display()))?;
    let straight: Vec<u8> = pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        })
        .collect();
    writer
        .write_image_data(&straight)
        .context(|| format!("cannot write {}", path.display()))?;
    writer
        .finish()
        .context(|| format!("cannot finish {}", path.display()))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_colors() {
        assert_eq!(
            Rgba::parse_hex("#7A1535"),
            Some(Rgba::opaque(0x7a, 0x15, 0x35))
        );
        assert_eq!(Rgba::parse_hex("7A1535"), None);
        assert_eq!(Rgba::parse_hex("#7A15"), None);
        assert_eq!(Rgba::parse_hex("#7A153G"), None);
    }

    #[test]
    fn blur_keeps_mass_and_spreads() {
        let mut values = vec![0.0; 81];
        values[40] = 1.0;
        gaussian_blur(&mut values, 9, 9, 1.0);
        let total: f32 = values.iter().sum();
        assert!((total - 1.0).abs() < 1e-3);
        assert!(values[40] < 0.2 && values[41] > 0.05 && values[31] > 0.05);
        assert!((values[39] - values[41]).abs() < 1e-6);
    }

    #[test]
    fn edge_blur_prefers_crisp_images() {
        let mut crisp = Pixmap::new(4, 4).unwrap();
        fill_rect(&mut crisp, 0, 0, 2, 4, Rgba::opaque(255, 255, 255));
        let mut soft = Pixmap::new(4, 4).unwrap();
        fill_rect(
            &mut soft,
            0,
            0,
            2,
            4,
            Rgba {
                red: 255,
                green: 255,
                blue: 255,
                alpha: 128,
            },
        );
        assert_eq!(edge_blur(&crisp, 0.2), 0.0);
        assert!(edge_blur(&soft, 0.2) > 1.0);
    }

    #[test]
    fn blit_zooms_and_blends() {
        let mut src = Pixmap::new(1, 1).unwrap();
        fill_rect(
            &mut src,
            0,
            0,
            1,
            1,
            Rgba {
                red: 255,
                green: 0,
                blue: 0,
                alpha: 128,
            },
        );
        let mut dst = Pixmap::new(4, 4).unwrap();
        fill_rect(&mut dst, 0, 0, 4, 4, Rgba::opaque(0, 0, 255));
        blit(&mut dst, &src, 1, 1, 2);
        let blended = dst.pixel(2, 2).unwrap();
        assert_eq!(
            (blended.red(), blended.blue(), blended.alpha()),
            (128, 127, 255)
        );
        assert_eq!(dst.pixel(0, 0).unwrap().red(), 0);
        assert_eq!(dst.pixel(3, 3).unwrap().red(), 0);
    }
}
