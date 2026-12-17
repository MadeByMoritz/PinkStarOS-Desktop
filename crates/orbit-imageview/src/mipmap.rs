// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Mipmap levels for zooming out of large images: each level halves the
//! previous one, so drawing at any zoom below 100 % samples from a level
//! at most twice the needed size, which keeps scaling fast and free of
//! aliasing. The levels add a third of the base image in memory.

use image::RgbaImage;

/// The base image and its halved levels down to `min_side`.
#[derive(Clone, Debug)]
pub struct Mipmaps {
    levels: Vec<RgbaImage>,
}

/// Halves an image with a 2×2 box filter. Colours are weighted by alpha
/// so transparent pixels do not darken their neighbours.
pub fn halve(src: &RgbaImage) -> RgbaImage {
    let (w, h) = src.dimensions();
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let raw = src.as_raw();
    let stride = w as usize * 4;
    let mut out = Vec::with_capacity(nw as usize * nh as usize * 4);
    for y in 0..nh as usize {
        // Odd sizes repeat the last row or column.
        let r0 = &raw[(2 * y).min(h as usize - 1) * stride..][..stride];
        let r1 = &raw[(2 * y + 1).min(h as usize - 1) * stride..][..stride];
        if w == 1 {
            out.extend_from_slice(&average([&r0[..4], &r0[..4], &r1[..4], &r1[..4]]));
            continue;
        }
        let pairs = (w / 2) as usize * 8;
        for (a, b) in r0[..pairs]
            .as_chunks::<8>()
            .0
            .iter()
            .zip(r1[..pairs].as_chunks::<8>().0)
        {
            out.extend_from_slice(&average([&a[..4], &a[4..], &b[..4], &b[4..]]));
        }
    }
    RgbaImage::from_raw(nw, nh, out).unwrap_or_else(|| RgbaImage::new(nw, nh))
}

/// Bilinear scaling for factors between 0.5 and 1 (after halving), where
/// four taps per pixel cover the source without aliasing. Alpha weights
/// the colours as in [`halve`]. Fixed point with 8 fractional bits.
pub fn scale_bilinear(src: &RgbaImage, nw: u32, nh: u32) -> RgbaImage {
    let (w, h) = src.dimensions();
    let (nw, nh) = (nw.max(1), nh.max(1));
    let raw = src.as_raw();
    let stride = w as usize * 4;
    // Source coordinate of an output pixel centre, in 1/256 pixels.
    let map = |o: u32, n: u32, s: u32| -> (usize, usize, u32) {
        let pos = ((u64::from(o) * 2 + 1) * u64::from(s) * 128 / u64::from(n)).saturating_sub(128);
        let i = (pos >> 8) as usize;
        let i0 = i.min(s as usize - 1);
        let i1 = (i + 1).min(s as usize - 1);
        (i0, i1, (pos & 255) as u32)
    };
    let xs: Vec<(usize, usize, u32)> = (0..nw).map(|x| map(x, nw, w)).collect();
    let mut out = Vec::with_capacity(nw as usize * nh as usize * 4);
    for y in 0..nh {
        let (y0, y1, fy) = map(y, nh, h);
        let r0 = &raw[y0 * stride..][..stride];
        let r1 = &raw[y1 * stride..][..stride];
        for &(x0, x1, fx) in &xs {
            let taps = [
                (&r0[x0 * 4..x0 * 4 + 4], (256 - fx) * (256 - fy)),
                (&r0[x1 * 4..x1 * 4 + 4], fx * (256 - fy)),
                (&r1[x0 * 4..x0 * 4 + 4], (256 - fx) * fy),
                (&r1[x1 * 4..x1 * 4 + 4], fx * fy),
            ];
            let mut acc = [0u64; 4];
            for (p, wgt) in taps {
                let aw = u64::from(p[3]) * u64::from(wgt);
                acc[0] += u64::from(p[0]) * aw;
                acc[1] += u64::from(p[1]) * aw;
                acc[2] += u64::from(p[2]) * aw;
                acc[3] += aw;
            }
            let c = |v: u64| (v + acc[3] / 2).checked_div(acc[3]).unwrap_or(0).min(255) as u8;
            out.extend_from_slice(&[
                c(acc[0]),
                c(acc[1]),
                c(acc[2]),
                ((acc[3] + 32768) >> 16).min(255) as u8,
            ]);
        }
    }
    RgbaImage::from_raw(nw, nh, out).unwrap_or_else(|| RgbaImage::new(nw, nh))
}

/// Average of four straight-alpha pixels.
#[inline]
fn average(px: [&[u8]; 4]) -> [u8; 4] {
    let alphas = [px[0][3], px[1][3], px[2][3], px[3][3]];
    if alphas == [255; 4] {
        // Opaque, the common case: a plain mean.
        let m = |c: usize| {
            ((u16::from(px[0][c])
                + u16::from(px[1][c])
                + u16::from(px[2][c])
                + u16::from(px[3][c])
                + 2)
                / 4) as u8
        };
        return [m(0), m(1), m(2), 255];
    }
    let mut acc = [0u32; 4];
    for p in px {
        let a = u32::from(p[3]);
        acc[0] += u32::from(p[0]) * a;
        acc[1] += u32::from(p[1]) * a;
        acc[2] += u32::from(p[2]) * a;
        acc[3] += a;
    }
    // Fully transparent blocks stay transparent black.
    let avg = |c: u32| (c + acc[3] / 2).checked_div(acc[3]).unwrap_or(0) as u8;
    [
        avg(acc[0]),
        avg(acc[1]),
        avg(acc[2]),
        ((acc[3] + 2) / 4) as u8,
    ]
}

impl Mipmaps {
    /// Builds the levels down to a longest side of `min_side` pixels.
    pub fn new(base: RgbaImage, min_side: u32) -> Self {
        let mut levels = vec![base];
        while let Some(last) = levels.last() {
            let (w, h) = last.dimensions();
            if w.max(h) / 2 < min_side.max(1) || (w == 1 && h == 1) {
                break;
            }
            let next = halve(last);
            levels.push(next);
        }
        Self { levels }
    }

    /// Number of levels including the base.
    pub fn len(&self) -> usize {
        self.levels.len()
    }

    /// Always false: there is at least the base level.
    pub fn is_empty(&self) -> bool {
        self.levels.is_empty()
    }

    /// The full-resolution image.
    pub fn base(&self) -> &RgbaImage {
        &self.levels[0]
    }

    /// The level to draw from for a scale of `scale` (output pixels per
    /// base pixel), and the scale relative to that level. Picks the
    /// smallest level that is still at least as large as needed.
    pub fn for_scale(&self, scale: f64) -> (&RgbaImage, f64) {
        let mut idx = 0;
        if scale > 0.0 && scale.is_finite() {
            while idx + 1 < self.levels.len() {
                let next_w = f64::from(self.levels[idx + 1].width());
                let base_w = f64::from(self.levels[0].width());
                if next_w / base_w >= scale {
                    idx += 1;
                } else {
                    break;
                }
            }
        }
        let level = &self.levels[idx];
        let level_scale = f64::from(level.width()) / f64::from(self.levels[0].width());
        (level, scale / level_scale)
    }

    /// Bytes held by all levels.
    pub fn memory(&self) -> u64 {
        self.levels
            .iter()
            .map(|l| u64::from(l.width()) * u64::from(l.height()) * 4)
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halving_averages_with_alpha() {
        let mut img = RgbaImage::new(2, 2);
        img.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
        img.put_pixel(1, 0, image::Rgba([0, 0, 0, 0]));
        img.put_pixel(0, 1, image::Rgba([255, 0, 0, 255]));
        img.put_pixel(1, 1, image::Rgba([0, 0, 0, 0]));
        let h = halve(&img);
        assert_eq!(h.dimensions(), (1, 1));
        // Pure red at half coverage, not a darkened red.
        assert_eq!(h.get_pixel(0, 0), &image::Rgba([255, 0, 0, 128]));
        let odd = halve(&RgbaImage::new(5, 3));
        assert_eq!(odd.dimensions(), (2, 1));
        let column = halve(&RgbaImage::from_pixel(1, 4, image::Rgba([10, 20, 30, 255])));
        assert_eq!(column.dimensions(), (1, 2));
        assert_eq!(column.get_pixel(0, 1), &image::Rgba([10, 20, 30, 255]));
        let mut opaque = RgbaImage::from_pixel(2, 2, image::Rgba([0, 0, 0, 255]));
        opaque.put_pixel(1, 1, image::Rgba([255, 255, 255, 255]));
        assert_eq!(
            halve(&opaque).get_pixel(0, 0),
            &image::Rgba([64, 64, 64, 255])
        );
    }

    #[test]
    fn bilinear_keeps_flat_colours_and_edges() {
        let flat = RgbaImage::from_pixel(30, 20, image::Rgba([200, 100, 50, 255]));
        let s = scale_bilinear(&flat, 17, 11);
        assert_eq!(s.dimensions(), (17, 11));
        assert!(s.pixels().all(|p| p == &image::Rgba([200, 100, 50, 255])));
        let ramp = RgbaImage::from_fn(4, 1, |x, _| image::Rgba([(x * 80) as u8, 0, 0, 255]));
        let r = scale_bilinear(&ramp, 2, 1);
        assert!(r.get_pixel(0, 0)[0] < r.get_pixel(1, 0)[0]);
        let same = scale_bilinear(&ramp, 4, 1);
        assert_eq!(same, ramp);
    }

    #[test]
    fn levels_and_selection() {
        let m = Mipmaps::new(RgbaImage::new(4096, 2048), 256);
        assert_eq!(m.len(), 5); // 4096, 2048, 1024, 512, 256
        assert_eq!(m.base().width(), 4096);
        let (l, s) = m.for_scale(1.0);
        assert_eq!((l.width(), s), (4096, 1.0));
        let (l, s) = m.for_scale(0.3);
        assert_eq!(l.width(), 2048);
        assert!((s - 0.6).abs() < 1e-12);
        let (l, _) = m.for_scale(0.25);
        assert_eq!(l.width(), 1024);
        let (l, _) = m.for_scale(0.01);
        assert_eq!(l.width(), 256);
        let (l, _) = m.for_scale(4.0);
        assert_eq!(l.width(), 4096);
        assert_eq!(m.memory(), (4096 * 2048 * 4) * 341 / 256);
        let tiny = Mipmaps::new(RgbaImage::new(10, 10), 256);
        assert_eq!(tiny.len(), 1);
        assert!(!tiny.is_empty());
    }
}
