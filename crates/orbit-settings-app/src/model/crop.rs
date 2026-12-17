// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The square cut of a photo that becomes the user picture.

use image::{imageops, RgbaImage};

/// Edge length of the saved picture; AccountsService and the greeter
/// show it at up to 96 logical pixels on 2x screens.
pub const AVATAR_SIZE: u32 = 256;

/// Smallest cut in image pixels, so zooming in stays meaningful.
const MIN_SIDE: f64 = 32.0;

/// A square in image pixel coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Crop {
    pub x: f64,
    pub y: f64,
    pub side: f64,
}

impl Crop {
    /// The largest centred square.
    pub fn initial(w: u32, h: u32) -> Crop {
        let side = f64::from(w.min(h));
        Crop {
            x: (f64::from(w) - side) / 2.0,
            y: (f64::from(h) - side) / 2.0,
            side,
        }
    }

    /// Kept inside the image and no smaller than the minimum.
    pub fn clamped(self, w: u32, h: u32) -> Crop {
        let max = f64::from(w.min(h)).max(1.0);
        let side = self.side.clamp(MIN_SIDE.min(max), max);
        Crop {
            x: self.x.clamp(0.0, f64::from(w) - side),
            y: self.y.clamp(0.0, f64::from(h) - side),
            side,
        }
    }

    /// Moved by `dx`, `dy` image pixels.
    pub fn moved(self, dx: f64, dy: f64, w: u32, h: u32) -> Crop {
        Crop {
            x: self.x + dx,
            y: self.y + dy,
            ..self
        }
        .clamped(w, h)
    }

    /// Scaled around its centre; `factor` < 1 zooms in.
    pub fn zoomed(self, factor: f64, w: u32, h: u32) -> Crop {
        // Limit the side before placing it, or a zoom past the limit would
        // still shift the centre.
        let max = f64::from(w.min(h)).max(1.0);
        let side = (self.side * factor).clamp(MIN_SIDE.min(max), max);
        let c = (self.x + self.side / 2.0, self.y + self.side / 2.0);
        Crop {
            x: c.0 - side / 2.0,
            y: c.1 - side / 2.0,
            side,
        }
        .clamped(w, h)
    }
}

/// A corner of the cut, named by where it sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    pub const ALL: [Corner; 4] = [
        Corner::TopLeft,
        Corner::TopRight,
        Corner::BottomLeft,
        Corner::BottomRight,
    ];

    fn is_left(self) -> bool {
        matches!(self, Corner::TopLeft | Corner::BottomLeft)
    }

    fn is_top(self) -> bool {
        matches!(self, Corner::TopLeft | Corner::TopRight)
    }
}

impl Crop {
    /// Where `corner` is, in image pixels.
    pub fn corner(self, corner: Corner) -> (f64, f64) {
        (
            if corner.is_left() {
                self.x
            } else {
                self.x + self.side
            },
            if corner.is_top() {
                self.y
            } else {
                self.y + self.side
            },
        )
    }

    /// The cut after `corner` was dragged to `(px, py)`: the opposite
    /// corner stays where it is, the square follows the pointer as far as
    /// the image and the minimum size allow.
    pub fn with_corner(self, corner: Corner, px: f64, py: f64, w: u32, h: u32) -> Crop {
        let (w, h) = (f64::from(w), f64::from(h));
        // The fixed corner and the room from it towards the dragged one.
        let ax = if corner.is_left() {
            self.x + self.side
        } else {
            self.x
        };
        let ay = if corner.is_top() {
            self.y + self.side
        } else {
            self.y
        };
        let room_x = if corner.is_left() { ax } else { w - ax };
        let room_y = if corner.is_top() { ay } else { h - ay };
        let dx = if corner.is_left() { ax - px } else { px - ax };
        let dy = if corner.is_top() { ay - py } else { py - ay };
        let most = room_x.min(room_y).max(1.0);
        let side = dx.max(dy).clamp(MIN_SIDE.min(most), most);
        Crop {
            x: if corner.is_left() { ax - side } else { ax },
            y: if corner.is_top() { ay - side } else { ay },
            side,
        }
    }
}

/// The cut, resampled to `size` × `size`.
pub fn render(image: &RgbaImage, crop: Crop, size: u32) -> RgbaImage {
    let c = crop.clamped(image.width(), image.height());
    let side = (c.side.round() as u32).max(1);
    let view = imageops::crop_imm(image, c.x.round() as u32, c.y.round() as u32, side, side);
    imageops::resize(
        &view.to_image(),
        size,
        size,
        imageops::FilterType::CatmullRom,
    )
}

/// PNG bytes of an RGBA image.
pub fn encode_png(image: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, image.width(), image.height());
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
    writer
        .write_image_data(image.as_raw())
        .map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_a_corner_keeps_the_opposite_one() {
        let c = Crop {
            x: 100.0,
            y: 50.0,
            side: 100.0,
        };
        // Bottom right outwards: the larger distance wins, top left stays.
        let d = c.with_corner(Corner::BottomRight, 260.0, 180.0, 400, 300);
        assert_eq!((d.x, d.y, d.side), (100.0, 50.0, 160.0));
        // Top left inwards.
        let d = c.with_corner(Corner::TopLeft, 150.0, 120.0, 400, 300);
        assert_eq!(d.corner(Corner::BottomRight), (200.0, 150.0));
        assert_eq!(d.side, 50.0);
        // Never beyond the image: from (100, 150) upwards there are 150 px.
        let d = c.with_corner(Corner::TopRight, 900.0, -500.0, 400, 300);
        assert_eq!((d.x, d.y, d.side), (100.0, 0.0, 150.0));
        // Never smaller than the minimum, even past the fixed corner.
        let d = c.with_corner(Corner::BottomLeft, 500.0, 0.0, 400, 300);
        assert_eq!(d.side, MIN_SIDE);
        assert_eq!(d.corner(Corner::TopRight), (200.0, 50.0));
    }

    #[test]
    fn initial_cut_is_the_centred_square() {
        assert_eq!(
            Crop::initial(400, 300),
            Crop {
                x: 50.0,
                y: 0.0,
                side: 300.0
            }
        );
        assert_eq!(
            Crop::initial(200, 500),
            Crop {
                x: 0.0,
                y: 150.0,
                side: 200.0
            }
        );
    }

    #[test]
    fn cuts_stay_inside() {
        let c = Crop::initial(400, 300).moved(500.0, -20.0, 400, 300);
        assert_eq!((c.x, c.y), (100.0, 0.0));
        let z = c.zoomed(0.01, 400, 300);
        assert_eq!(z.side, 32.0);
        let big = z.zoomed(100.0, 400, 300);
        assert_eq!(big.side, 300.0);
        assert!(big.x >= 0.0 && big.x + big.side <= 400.0);
    }

    #[test]
    fn zoom_keeps_the_centre() {
        let c = Crop {
            x: 100.0,
            y: 50.0,
            side: 200.0,
        }
        .zoomed(0.5, 1000, 1000);
        assert_eq!(
            c,
            Crop {
                x: 150.0,
                y: 100.0,
                side: 100.0
            }
        );
    }

    #[test]
    fn zooming_out_past_the_limit_keeps_the_centre() {
        let c = Crop {
            x: 100.0,
            y: 0.0,
            side: 200.0,
        };
        assert_eq!(c.zoomed(1.5, 400, 200), c);
    }

    #[test]
    fn renders_the_requested_size() {
        let mut img = RgbaImage::new(40, 20);
        for (x, _, p) in img.enumerate_pixels_mut() {
            *p = if x < 20 {
                image::Rgba([255, 0, 0, 255])
            } else {
                image::Rgba([0, 0, 255, 255])
            };
        }
        let out = render(
            &img,
            Crop {
                x: 0.0,
                y: 0.0,
                side: 20.0,
            },
            8,
        );
        assert_eq!(out.dimensions(), (8, 8));
        assert_eq!(out.get_pixel(4, 4).0, [255, 0, 0, 255]);
        let png = encode_png(&out).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(&png[1..4], b"PNG");
    }
}
