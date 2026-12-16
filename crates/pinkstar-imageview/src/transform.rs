// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Orientations: the eight EXIF values as elements of the symmetry group of
//! the rectangle, with composition, so a rotation by the user combines
//! exactly with the orientation stored in the file.

use image::RgbaImage;

/// An orientation: first an optional horizontal mirror, then a clockwise
/// rotation by a number of quarter turns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Orientation {
    /// EXIF 1.
    #[default]
    Normal,
    /// EXIF 2: mirrored left to right.
    FlipHorizontal,
    /// EXIF 3.
    Rotate180,
    /// EXIF 4: mirrored top to bottom.
    FlipVertical,
    /// EXIF 5: mirrored along the main diagonal.
    Transpose,
    /// EXIF 6: turned 90° clockwise.
    Rotate90,
    /// EXIF 7: mirrored along the other diagonal.
    Transverse,
    /// EXIF 8: turned 270° clockwise.
    Rotate270,
}

/// What the user asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Edit {
    /// 90° clockwise.
    RotateClockwise,
    /// 90° counter-clockwise.
    RotateCounterClockwise,
    /// 180°.
    Rotate180,
    /// Mirror left to right.
    FlipHorizontal,
    /// Mirror top to bottom.
    FlipVertical,
    /// Combined rotation and reflection, saved in a single pass.
    Transpose,
    Transverse,
}

impl Orientation {
    /// From the EXIF value 1–8.
    pub fn from_exif(v: u8) -> Option<Self> {
        Some(match v {
            1 => Self::Normal,
            2 => Self::FlipHorizontal,
            3 => Self::Rotate180,
            4 => Self::FlipVertical,
            5 => Self::Transpose,
            6 => Self::Rotate90,
            7 => Self::Transverse,
            8 => Self::Rotate270,
            _ => return None,
        })
    }

    /// The EXIF value 1–8.
    pub fn to_exif(self) -> u8 {
        match self {
            Self::Normal => 1,
            Self::FlipHorizontal => 2,
            Self::Rotate180 => 3,
            Self::FlipVertical => 4,
            Self::Transpose => 5,
            Self::Rotate90 => 6,
            Self::Transverse => 7,
            Self::Rotate270 => 8,
        }
    }

    /// (quarter turns clockwise, mirrored first).
    fn parts(self) -> (u8, bool) {
        match self {
            Self::Normal => (0, false),
            Self::FlipHorizontal => (0, true),
            Self::Rotate180 => (2, false),
            Self::FlipVertical => (2, true),
            Self::Transpose => (3, true),
            Self::Rotate90 => (1, false),
            Self::Transverse => (1, true),
            Self::Rotate270 => (3, false),
        }
    }

    fn from_parts(turns: u8, flip: bool) -> Self {
        match (turns % 4, flip) {
            (0, false) => Self::Normal,
            (0, true) => Self::FlipHorizontal,
            (2, false) => Self::Rotate180,
            (2, true) => Self::FlipVertical,
            (3, true) => Self::Transpose,
            (1, false) => Self::Rotate90,
            (1, true) => Self::Transverse,
            _ => Self::Rotate270,
        }
    }

    /// `then` applied after `self`.
    pub fn then(self, then: Self) -> Self {
        let (r1, f1) = self.parts();
        let (r2, f2) = then.parts();
        // A mirror reverses the direction of an earlier rotation.
        let r1 = if f2 { (4 - r1) % 4 } else { r1 };
        Self::from_parts(r2 + r1, f1 ^ f2)
    }

    /// The orientation after a user edit.
    pub fn edited(self, edit: Edit) -> Self {
        self.then(match edit {
            Edit::RotateClockwise => Self::Rotate90,
            Edit::RotateCounterClockwise => Self::Rotate270,
            Edit::Rotate180 => Self::Rotate180,
            Edit::FlipHorizontal => Self::FlipHorizontal,
            Edit::FlipVertical => Self::FlipVertical,
            Edit::Transpose => Self::Transpose,
            Edit::Transverse => Self::Transverse,
        })
    }

    /// Whether width and height trade places.
    pub fn swaps_axes(self) -> bool {
        self.parts().0 % 2 == 1
    }

    /// Size after applying the orientation to an image of `(w, h)`.
    pub fn apply_size(self, (w, h): (u32, u32)) -> (u32, u32) {
        if self.swaps_axes() {
            (h, w)
        } else {
            (w, h)
        }
    }

    /// Applies the orientation to pixels.
    pub fn apply(self, img: RgbaImage) -> RgbaImage {
        let (turns, flip) = self.parts();
        let img = if flip {
            image::imageops::flip_horizontal(&img)
        } else {
            img
        };
        match turns {
            1 => image::imageops::rotate90(&img),
            2 => image::imageops::rotate180(&img),
            3 => image::imageops::rotate270(&img),
            _ => img,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Orientation; 8] = [
        Orientation::Normal,
        Orientation::FlipHorizontal,
        Orientation::Rotate180,
        Orientation::FlipVertical,
        Orientation::Transpose,
        Orientation::Rotate90,
        Orientation::Transverse,
        Orientation::Rotate270,
    ];

    /// A 3×2 image whose pixels are all different.
    fn sample() -> RgbaImage {
        RgbaImage::from_fn(3, 2, |x, y| {
            image::Rgba([x as u8, y as u8, (x + 3 * y) as u8, 255])
        })
    }

    #[test]
    fn exif_round_trip() {
        for o in ALL {
            assert_eq!(Orientation::from_exif(o.to_exif()), Some(o));
        }
        assert_eq!(Orientation::from_exif(0), None);
        assert_eq!(Orientation::from_exif(9), None);
    }

    #[test]
    fn composition_matches_pixels() {
        // Applying a then b to pixels equals applying a.then(b).
        for a in ALL {
            for b in ALL {
                let step = b.apply(a.apply(sample()));
                let combined = a.then(b).apply(sample());
                assert_eq!(step, combined, "{a:?} then {b:?}");
            }
        }
    }

    #[test]
    fn exif_meanings() {
        let img = sample();
        // 6 = rotate 90° clockwise: the bottom-left pixel ends top-left.
        let r = Orientation::Rotate90.apply(img.clone());
        assert_eq!(r.dimensions(), (2, 3));
        assert_eq!(r.get_pixel(0, 0), img.get_pixel(0, 1));
        // 5 = transpose: (x, y) -> (y, x).
        let t = Orientation::Transpose.apply(img.clone());
        for y in 0..2 {
            for x in 0..3 {
                assert_eq!(t.get_pixel(y, x), img.get_pixel(x, y));
            }
        }
        // 4 = vertical mirror.
        let v = Orientation::FlipVertical.apply(img.clone());
        assert_eq!(v.get_pixel(0, 0), img.get_pixel(0, 1));
        assert_eq!(Orientation::Rotate90.apply_size((3, 2)), (2, 3));
    }

    #[test]
    fn user_edits() {
        let o = Orientation::Normal
            .edited(Edit::RotateClockwise)
            .edited(Edit::RotateClockwise);
        assert_eq!(o, Orientation::Rotate180);
        assert_eq!(
            Orientation::Rotate90.edited(Edit::RotateCounterClockwise),
            Orientation::Normal
        );
        assert_eq!(
            Orientation::Normal
                .edited(Edit::FlipHorizontal)
                .edited(Edit::FlipHorizontal),
            Orientation::Normal
        );
        assert_eq!(
            Orientation::Normal.edited(Edit::FlipVertical),
            Orientation::FlipVertical
        );
        for o in ALL {
            let back = o
                .edited(Edit::RotateClockwise)
                .edited(Edit::RotateCounterClockwise);
            assert_eq!(back, o);
        }
    }
}
