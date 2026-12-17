// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Geometry in logical pixels (`f32`) and device pixels (`i32`), plus the
//! damage accumulator that collects dirty device rectangles between frames.

/// A point in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// A size in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Size {
    pub w: f32,
    pub h: f32,
}

impl Size {
    pub const ZERO: Size = Size { w: 0.0, h: 0.0 };
    /// Stands in for "no limit" in max constraints.
    pub const INFINITE: Size = Size {
        w: f32::INFINITY,
        h: f32::INFINITY,
    };

    pub const fn new(w: f32, h: f32) -> Self {
        Self { w, h }
    }

    /// Component-wise clamp into `min..=max`; `min` wins if they cross.
    pub fn clamp(self, min: Size, max: Size) -> Size {
        Size {
            w: self.w.min(max.w).max(min.w),
            h: self.h.min(max.h).max(min.h),
        }
    }
}

/// Distances on the four sides of a rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Insets {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Insets {
    pub const ZERO: Insets = Insets::all(0.0);

    pub const fn all(v: f32) -> Self {
        Self {
            left: v,
            top: v,
            right: v,
            bottom: v,
        }
    }

    pub const fn xy(x: f32, y: f32) -> Self {
        Self {
            left: x,
            top: y,
            right: x,
            bottom: y,
        }
    }

    pub fn horizontal(&self) -> f32 {
        self.left + self.right
    }

    pub fn vertical(&self) -> f32 {
        self.top + self.bottom
    }
}

/// A rectangle in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const ZERO: Rect = Rect::new(0.0, 0.0, 0.0, 0.0);

    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn from_size(size: Size) -> Self {
        Self::new(0.0, 0.0, size.w, size.h)
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn size(&self) -> Size {
        Size::new(self.w, self.h)
    }

    pub fn center(&self) -> Point {
        Point::new(self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    pub fn is_empty(&self) -> bool {
        !(self.w > 0.0 && self.h > 0.0)
    }

    /// Half-open containment: the right and bottom edges belong to the
    /// neighbour, so adjacent widgets never both claim a pointer position.
    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.y >= self.y && p.x < self.right() && p.y < self.bottom()
    }

    pub fn intersect(&self, other: &Rect) -> Rect {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self.right().min(other.right());
        let y1 = self.bottom().min(other.bottom());
        Rect::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
    }

    pub fn intersects(&self, other: &Rect) -> bool {
        !self.intersect(other).is_empty()
    }

    pub fn inset(&self, i: Insets) -> Rect {
        Rect::new(
            self.x + i.left,
            self.y + i.top,
            (self.w - i.horizontal()).max(0.0),
            (self.h - i.vertical()).max(0.0),
        )
    }

    /// Grow by `d` on every side (shrink for negative `d`).
    pub fn inflate(&self, d: f32) -> Rect {
        Rect::new(
            self.x - d,
            self.y - d,
            (self.w + 2.0 * d).max(0.0),
            (self.h + 2.0 * d).max(0.0),
        )
    }

    pub fn translate(&self, dx: f32, dy: f32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, self.w, self.h)
    }

    /// Device rectangle covering this rectangle at `scale`. Each edge is
    /// rounded on its own so that neighbouring rectangles share an edge
    /// without gaps or overlaps at any fractional scale.
    pub fn to_device(&self, scale: f32) -> IRect {
        let x0 = (self.x * scale).round() as i32;
        let y0 = (self.y * scale).round() as i32;
        let x1 = (self.right() * scale).round() as i32;
        let y1 = (self.bottom() * scale).round() as i32;
        IRect::new(x0, y0, x1 - x0, y1 - y0)
    }

    /// Smallest device rectangle that fully contains this rectangle, for
    /// damage that must cover anti-aliased fringes.
    pub fn to_device_outer(&self, scale: f32) -> IRect {
        let x0 = (self.x * scale).floor() as i32;
        let y0 = (self.y * scale).floor() as i32;
        let x1 = (self.right() * scale).ceil() as i32;
        let y1 = (self.bottom() * scale).ceil() as i32;
        IRect::new(x0, y0, x1 - x0, y1 - y0)
    }
}

/// A rectangle in device pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct IRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl IRect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(&self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }

    pub fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }

    pub fn area(&self) -> i64 {
        if self.is_empty() {
            0
        } else {
            i64::from(self.w) * i64::from(self.h)
        }
    }

    pub fn intersect(&self, o: &IRect) -> IRect {
        let x0 = self.x.max(o.x);
        let y0 = self.y.max(o.y);
        let x1 = self.right().min(o.right());
        let y1 = self.bottom().min(o.bottom());
        IRect::new(x0, y0, (x1 - x0).max(0), (y1 - y0).max(0))
    }

    pub fn union(&self, o: &IRect) -> IRect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        let x0 = self.x.min(o.x);
        let y0 = self.y.min(o.y);
        let x1 = self.right().max(o.right());
        let y1 = self.bottom().max(o.bottom());
        IRect::new(x0, y0, x1 - x0, y1 - y0)
    }

    /// Shrink by `d` device pixels on every side.
    pub fn inset(&self, d: i32) -> IRect {
        IRect::new(
            self.x + d,
            self.y + d,
            (self.w - 2 * d).max(0),
            (self.h - 2 * d).max(0),
        )
    }

    pub fn contains_rect(&self, o: &IRect) -> bool {
        o.x >= self.x && o.y >= self.y && o.right() <= self.right() && o.bottom() <= self.bottom()
    }

    /// Logical rectangle covering this device rectangle.
    pub fn to_logical(&self, scale: f32) -> Rect {
        Rect::new(
            self.x as f32 / scale,
            self.y as f32 / scale,
            self.w as f32 / scale,
            self.h as f32 / scale,
        )
    }
}

/// Collects dirty device rectangles between two frames.
///
/// Overlapping rectangles are merged when that does not add much area, and the
/// list is capped so that a busy frame degrades into one bounding box instead
/// of hundreds of tiny repaints.
#[derive(Debug, Clone, Default)]
pub struct Damage {
    rects: Vec<IRect>,
    bounds: IRect,
}

/// More rectangles than this are collapsed into their bounding box.
const MAX_DAMAGE_RECTS: usize = 16;

impl Damage {
    /// A damage accumulator clipped to a surface of `bounds`.
    pub fn new(bounds: IRect) -> Self {
        Self {
            rects: Vec::new(),
            bounds,
        }
    }

    pub fn set_bounds(&mut self, bounds: IRect) {
        self.bounds = bounds;
        self.rects.retain_mut(|r| {
            *r = r.intersect(&bounds);
            !r.is_empty()
        });
    }

    pub fn is_empty(&self) -> bool {
        self.rects.is_empty()
    }

    pub fn rects(&self) -> &[IRect] {
        &self.rects
    }

    pub fn add_all(&mut self) {
        self.rects.clear();
        if !self.bounds.is_empty() {
            self.rects.push(self.bounds);
        }
    }

    pub fn add(&mut self, rect: IRect) {
        let mut rect = rect.intersect(&self.bounds);
        if rect.is_empty() {
            return;
        }
        // Absorb every existing rectangle whose merge with the new one is not
        // much larger than the two separately; repeat because a grown
        // rectangle may now touch others.
        loop {
            let before = self.rects.len();
            self.rects.retain(|r| {
                if r.contains_rect(&rect) {
                    rect = *r;
                    return false;
                }
                let merged = r.union(&rect);
                let worth = merged.area() <= (r.area() + rect.area()) * 5 / 4;
                if worth || rect.contains_rect(r) {
                    rect = merged;
                    false
                } else {
                    true
                }
            });
            if self.rects.len() == before {
                break;
            }
        }
        self.rects.push(rect);
        if self.rects.len() > MAX_DAMAGE_RECTS {
            let all = self
                .rects
                .iter()
                .fold(IRect::default(), |acc, r| acc.union(r));
            self.rects.clear();
            self.rects.push(all);
        }
    }

    /// Hand out the collected rectangles and start over.
    pub fn take(&mut self) -> Vec<IRect> {
        std::mem::take(&mut self.rects)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_open_containment() {
        let r = Rect::new(10.0, 10.0, 10.0, 10.0);
        assert!(r.contains(Point::new(10.0, 10.0)));
        assert!(r.contains(Point::new(19.9, 19.9)));
        assert!(!r.contains(Point::new(20.0, 15.0)));
        assert!(!r.contains(Point::new(9.9, 15.0)));
    }

    #[test]
    fn neighbours_share_edges_at_fractional_scale() {
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            let a = Rect::new(3.0, 0.0, 13.0, 7.0).to_device(scale);
            let b = Rect::new(16.0, 0.0, 9.0, 7.0).to_device(scale);
            assert_eq!(a.right(), b.x, "scale {scale}");
        }
    }

    #[test]
    fn outer_device_rect_covers_fraction() {
        let r = Rect::new(0.5, 0.5, 1.0, 1.0).to_device_outer(1.5);
        assert_eq!(r, IRect::new(0, 0, 3, 3));
    }

    #[test]
    fn intersect_and_inset() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        let b = Rect::new(5.0, 5.0, 10.0, 10.0);
        assert_eq!(a.intersect(&b), Rect::new(5.0, 5.0, 5.0, 5.0));
        assert!(a.intersect(&Rect::new(20.0, 0.0, 1.0, 1.0)).is_empty());
        assert_eq!(a.inset(Insets::all(2.0)), Rect::new(2.0, 2.0, 6.0, 6.0));
        assert_eq!(a.inset(Insets::all(8.0)).w, 0.0);
    }

    #[test]
    fn damage_merges_overlapping_and_keeps_distant() {
        let mut d = Damage::new(IRect::new(0, 0, 1000, 1000));
        d.add(IRect::new(0, 0, 10, 10));
        d.add(IRect::new(5, 0, 10, 10));
        assert_eq!(d.rects(), &[IRect::new(0, 0, 15, 10)]);
        d.add(IRect::new(500, 500, 10, 10));
        assert_eq!(d.rects().len(), 2);
        d.add(IRect::new(2, 2, 3, 3));
        assert_eq!(d.rects().len(), 2);
    }

    #[test]
    fn damage_is_clipped_and_capped() {
        let mut d = Damage::new(IRect::new(0, 0, 100, 100));
        d.add(IRect::new(-10, -10, 20, 20));
        assert_eq!(d.rects(), &[IRect::new(0, 0, 10, 10)]);
        d.add(IRect::new(200, 200, 5, 5));
        assert_eq!(d.rects().len(), 1);
        let mut d = Damage::new(IRect::new(0, 0, 10_000, 10_000));
        for i in 0..40 {
            d.add(IRect::new(i * 200, i * 200, 4, 4));
        }
        assert!(d.rects().len() <= MAX_DAMAGE_RECTS);
        let total = d.rects().iter().fold(IRect::default(), |a, r| a.union(r));
        assert!(total.contains_rect(&IRect::new(0, 0, 4, 4)));
        assert!(total.contains_rect(&IRect::new(7800, 7800, 4, 4)));
        assert!(!d.take().is_empty());
        assert!(d.is_empty());
    }

    #[test]
    fn size_clamp_prefers_min() {
        let s = Size::new(50.0, 5.0).clamp(Size::new(10.0, 10.0), Size::new(40.0, 40.0));
        assert_eq!(s, Size::new(40.0, 10.0));
    }
}
