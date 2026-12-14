// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Integer rectangles in logical pixels.

/// An axis aligned rectangle. `w` and `h` are never negative after
/// construction through [`Rect::new`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self {
            x,
            y,
            w: if w < 0 { 0 } else { w },
            h: if h < 0 { 0 } else { h },
        }
    }

    pub const fn right(&self) -> i32 {
        self.x + self.w
    }

    pub const fn bottom(&self) -> i32 {
        self.y + self.h
    }

    pub const fn center(&self) -> (i32, i32) {
        (self.x + self.w / 2, self.y + self.h / 2)
    }

    pub const fn is_empty(&self) -> bool {
        self.w == 0 || self.h == 0
    }

    /// Shrink by `by` on every side; never below zero size.
    pub const fn inset(&self, by: i32) -> Self {
        Self::new(self.x + by, self.y + by, self.w - 2 * by, self.h - 2 * by)
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= f64::from(self.x)
            && y >= f64::from(self.y)
            && x < f64::from(self.right())
            && y < f64::from(self.bottom())
    }

    pub const fn overlaps_x(&self, other: &Rect) -> bool {
        self.x < other.right() && other.x < self.right()
    }

    pub const fn overlaps_y(&self, other: &Rect) -> bool {
        self.y < other.bottom() && other.y < self.bottom()
    }

    /// Move the rectangle so that it lies inside `area` as far as possible.
    /// Rectangles larger than `area` are shrunk to fit.
    pub fn clamp_into(&self, area: Rect) -> Rect {
        let w = self.w.min(area.w);
        let h = self.h.min(area.h);
        let x = self.x.clamp(area.x, area.right() - w);
        let y = self.y.clamp(area.y, area.bottom() - h);
        Rect::new(x, y, w, h)
    }

    /// A rectangle of `w`×`h` with the same centre as `self`, not clamped.
    pub fn centered_on(&self, w: i32, h: i32) -> Rect {
        Rect::new(self.x + (self.w - w) / 2, self.y + (self.h - h) / 2, w, h)
    }

    /// A rectangle of `w`×`h` centred in `self`.
    pub fn centered(&self, w: i32, h: i32) -> Rect {
        let w = w.min(self.w);
        let h = h.min(self.h);
        Rect::new(self.x + (self.w - w) / 2, self.y + (self.h - h) / 2, w, h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negative_sizes_are_clamped() {
        assert_eq!(Rect::new(0, 0, -5, 3), Rect::new(0, 0, 0, 3));
        assert!(Rect::new(1, 1, 10, 10).inset(6).is_empty());
    }

    #[test]
    fn clamp_moves_and_shrinks() {
        let area = Rect::new(0, 0, 100, 100);
        assert_eq!(
            Rect::new(90, -10, 20, 20).clamp_into(area),
            Rect::new(80, 0, 20, 20)
        );
        assert_eq!(
            Rect::new(10, 10, 200, 50).clamp_into(area),
            Rect::new(0, 10, 100, 50)
        );
    }

    #[test]
    fn centered_rect() {
        assert_eq!(
            Rect::new(0, 0, 100, 50).centered(40, 20),
            Rect::new(30, 15, 40, 20)
        );
    }

    #[test]
    fn contains_is_half_open() {
        let r = Rect::new(0, 0, 10, 10);
        assert!(r.contains(0.0, 9.99));
        assert!(!r.contains(10.0, 5.0));
    }
}
