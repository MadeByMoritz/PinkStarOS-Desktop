// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The painter widgets draw with.
//!
//! Widgets think in logical pixels. The painter maps every rectangle to device
//! pixels by rounding each edge on its own and fills straight edges without
//! anti-aliasing, so outlines stay one crisp device pixel line at any scale.
//! Hairlines are `round(scale)` device pixels wide. Only curves (rounded
//! corners, check marks, stars) are anti-aliased.
//!
//! The painter draws into a layer pixmap that covers one damage rectangle of
//! the window; `origin` is the position of that layer in window device
//! pixels.

use tiny_skia::{
    FillRule, FilterQuality, GradientStop, LinearGradient, Mask, Paint, Path, PathBuilder, Pixmap,
    PixmapPaint, Point as SkPoint, Rect as SkRect, Shader, SpreadMode, Stroke, Transform,
};

use crate::geom::{IRect, Point, Rect};
use crate::icons::IconCache;
use crate::text::{FontSpec, TextRenderer, TextTarget};
use crate::theme::{Plastic, Rgba, RowSelection, Theme};

/// Shared resources every window needs: fonts, shaped text and icons.
#[derive(Default)]
pub struct Resources {
    pub text: TextRenderer,
    pub icons: IconCache,
}

impl Resources {
    pub fn new() -> Self {
        Self::default()
    }
}

/// How to fill a shape.
#[derive(Debug, Clone, Copy)]
pub enum Fill<'f> {
    Solid(Rgba),
    /// Vertical gradient over the shape's own height; stops at 0.0..=1.0.
    Vertical(&'f [(f32, Rgba)]),
}

/// Horizontal alignment of text in a box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
}

/// Direction of arrow glyphs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

pub struct Painter<'a> {
    pixmap: &'a mut Pixmap,
    origin: (i32, i32),
    scale: f32,
    clip: IRect,
    clips: Vec<IRect>,
    offset: Point,
    offsets: Vec<Point>,
    mask: Option<(IRect, Mask)>,
    theme: &'a Theme,
    res: &'a mut Resources,
}

impl<'a> Painter<'a> {
    /// A painter for a layer pixmap placed at `origin` in window device
    /// pixels.
    pub fn new(
        pixmap: &'a mut Pixmap,
        origin: (i32, i32),
        scale: f32,
        theme: &'a Theme,
        res: &'a mut Resources,
    ) -> Self {
        let clip = IRect::new(
            origin.0,
            origin.1,
            pixmap.width() as i32,
            pixmap.height() as i32,
        );
        Self {
            pixmap,
            origin,
            scale,
            clip,
            clips: Vec::new(),
            offset: Point::default(),
            offsets: Vec::new(),
            mask: None,
            theme,
            res,
        }
    }

    /// The theme; the reference outlives the borrow of the painter so
    /// widgets can keep it while drawing.
    pub fn theme(&self) -> &'a Theme {
        self.theme
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    pub fn resources(&mut self) -> &mut Resources {
        self.res
    }

    /// Device rectangle (window coordinates) of a logical rectangle.
    pub fn dev(&self, r: Rect) -> IRect {
        r.translate(self.offset.x, self.offset.y)
            .to_device(self.scale)
    }

    /// Width of a logical hairline in device pixels, never zero.
    pub fn hair(&self) -> i32 {
        (self.scale.round() as i32).max(1)
    }

    /// A logical length in whole device pixels, at least one if positive.
    pub fn px(&self, v: f32) -> i32 {
        let d = (v * self.scale).round() as i32;
        if v > 0.0 {
            d.max(1)
        } else {
            d
        }
    }

    /// Whether a logical rectangle touches the area being repainted.
    pub fn visible(&self, r: Rect) -> bool {
        !self.dev(r).intersect(&self.clip).is_empty()
    }

    /// The part of the window being repainted, in logical coordinates of
    /// the current offset; lists use it to paint only visible rows.
    pub fn visible_rect(&self) -> Rect {
        self.clip
            .to_logical(self.scale)
            .translate(-self.offset.x, -self.offset.y)
    }

    /// Restrict drawing to `r` (intersected with the current clip).
    pub fn push_clip(&mut self, r: Rect) {
        self.clips.push(self.clip);
        self.clip = self.clip.intersect(&self.dev(r));
    }

    pub fn pop_clip(&mut self) {
        if let Some(c) = self.clips.pop() {
            self.clip = c;
        }
    }

    /// Shift everything drawn afterwards.
    pub fn push_offset(&mut self, dx: f32, dy: f32) {
        self.offsets.push(self.offset);
        self.offset = Point::new(self.offset.x + dx, self.offset.y + dy);
    }

    pub fn pop_offset(&mut self) {
        if let Some(o) = self.offsets.pop() {
            self.offset = o;
        }
    }

    fn layer_bounds(&self) -> IRect {
        IRect::new(
            self.origin.0,
            self.origin.1,
            self.pixmap.width() as i32,
            self.pixmap.height() as i32,
        )
    }

    /// Build the clip mask when the clip is smaller than the layer, so
    /// anti-aliased shapes cannot bleed out of scrolled viewports.
    fn ensure_mask(&mut self) {
        if self.clip.contains_rect(&self.layer_bounds()) {
            return;
        }
        if self.mask.as_ref().is_some_and(|(r, _)| *r == self.clip) {
            return;
        }
        self.mask = None;
        let (w, h) = (self.pixmap.width(), self.pixmap.height());
        let Some(mut mask) = Mask::new(w, h) else {
            return;
        };
        let local = self.to_local(self.clip);
        if let Some(r) = sk_rect(local) {
            let path = PathBuilder::from_rect(r);
            mask.fill_path(&path, FillRule::Winding, false, Transform::identity());
        }
        self.mask = Some((self.clip, mask));
    }

    fn to_local(&self, r: IRect) -> IRect {
        IRect::new(r.x - self.origin.0, r.y - self.origin.1, r.w, r.h)
    }

    fn fill_local_path(&mut self, path: &Path, paint: &Paint<'_>, rule: FillRule, t: Transform) {
        self.ensure_mask();
        let bounds = self.layer_bounds();
        let mask = mask_ref(&self.mask, self.clip, bounds);
        self.pixmap.fill_path(path, paint, rule, t, mask);
    }

    // --- device space primitives -------------------------------------

    /// Fill a device rectangle (window coordinates) without anti-aliasing.
    pub fn fill_dev(&mut self, r: IRect, color: Rgba) {
        let r = r.intersect(&self.clip);
        if r.is_empty() || color.a == 0 {
            return;
        }
        if let Some(rect) = sk_rect(self.to_local(r)) {
            let mut paint = Paint::default();
            paint.set_color(color.to_skia());
            paint.anti_alias = false;
            self.pixmap
                .fill_rect(rect, &paint, Transform::identity(), None);
        }
    }

    /// Fill a device rectangle with a vertical gradient spanning `r`.
    pub fn fill_dev_gradient(&mut self, r: IRect, stops: &[(f32, Rgba)]) {
        let visible = r.intersect(&self.clip);
        if visible.is_empty() {
            return;
        }
        let local = self.to_local(r);
        let paint = gradient_paint(local.y as f32, local.bottom() as f32, stops, false);
        if let Some(rect) = sk_rect(self.to_local(visible)) {
            self.pixmap
                .fill_rect(rect, &paint, Transform::identity(), None);
        }
    }

    /// Fill a rounded device rectangle; `radius` in device pixels.
    pub fn round_dev(&mut self, r: IRect, radius: f32, fill: Fill<'_>) {
        if r.is_empty() || r.intersect(&self.clip).is_empty() {
            return;
        }
        if radius < 0.5 {
            match fill {
                Fill::Solid(c) => self.fill_dev(r, c),
                Fill::Vertical(stops) => self.fill_dev_gradient(r, stops),
            }
            return;
        }
        let l = self.to_local(r);
        let Some(path) = rounded_rect(l.x as f32, l.y as f32, l.w as f32, l.h as f32, radius)
        else {
            return;
        };
        let paint = match fill {
            Fill::Solid(c) => solid_paint(c),
            Fill::Vertical(stops) => gradient_paint(l.y as f32, l.bottom() as f32, stops, true),
        };
        self.fill_local_path(&path, &paint, FillRule::Winding, Transform::identity());
    }

    /// A ring between two rounded device rectangles.
    fn ring_dev(&mut self, outer: IRect, radius: f32, width: i32, color: Rgba) {
        if outer.intersect(&self.clip).is_empty() {
            return;
        }
        let inner = outer.inset(width);
        let l = self.to_local(outer);
        let li = self.to_local(inner);
        let mut pb = PathBuilder::new();
        push_round_rect(&mut pb, l, radius);
        push_round_rect(&mut pb, li, (radius - width as f32).max(0.0));
        let Some(path) = pb.finish() else {
            return;
        };
        self.fill_local_path(
            &path,
            &solid_paint(color),
            FillRule::EvenOdd,
            Transform::identity(),
        );
    }

    // --- logical primitives ------------------------------------------

    pub fn fill_rect(&mut self, r: Rect, color: Rgba) {
        let d = self.dev(r);
        self.fill_dev(d, color);
    }

    pub fn fill_gradient(&mut self, r: Rect, stops: &[(f32, Rgba)]) {
        let d = self.dev(r);
        self.fill_dev_gradient(d, stops);
    }

    pub fn round_rect(&mut self, r: Rect, radius: f32, fill: Fill<'_>) {
        let d = self.dev(r);
        self.round_dev(d, radius * self.scale, fill);
    }

    /// One hairline outline along the inside of `r`.
    pub fn outline(&mut self, r: Rect, radius: f32, color: Rgba) {
        let d = self.dev(r);
        let h = self.hair();
        self.ring_dev(d, radius * self.scale, h, color);
    }

    /// The shared desktop and login panel with a glossy upper edge.
    pub fn panel_bar(&mut self, r: Rect) {
        let theme = self.theme();
        let pal = &theme.palette;
        let stops = [
            (0.0, theme.shade(Rgba::rgb(0x3A, 0x3A, 0x44))),
            (0.5, theme.shade(Rgba::rgb(0x1C, 0x1C, 0x22))),
            (1.0, pal.ink),
        ];
        self.round_rect(r, 0.0, Fill::Vertical(&stops));
        let d = self.dev(r);
        let h = self.hair();
        // Soft sheen on the upper half, like the title bars.
        self.fill_dev_gradient(
            IRect::new(d.x, d.y + h, d.w, d.h / 2),
            &[
                (0.0, pal.white.with_alpha(26)),
                (1.0, pal.white.with_alpha(0)),
            ],
        );
        self.fill_dev(IRect::new(d.x, d.y, d.w, h), pal.ink);
        self.fill_dev(IRect::new(d.x, d.y + h, d.w, h), pal.white.with_alpha(110));
    }

    /// The plastic look of the window frames: outline, three stop body, a
    /// soft sheen on the upper half, a crisp gloss line inside the top edge
    /// and a dark line inside the bottom edge. Pressed plastic gets an inner
    /// shadow along the top instead, so it looks sunk in.
    pub fn plastic(&mut self, r: Rect, radius: f32, p: &Plastic) {
        let o = self.dev(r);
        if o.intersect(&self.clip).is_empty() {
            return;
        }
        let h = self.hair();
        let rad = radius * self.scale;
        self.round_dev(o, rad, Fill::Solid(p.outline));
        let inner = o.inset(h);
        let irad = (rad - h as f32).max(0.0);
        self.round_dev(
            inner,
            irad,
            Fill::Vertical(&[(0.0, p.top), (0.5, p.mid), (1.0, p.bottom)]),
        );
        let white = self.theme.palette.white;
        if p.sheen_top > 0 {
            let sheen = IRect::new(inner.x, inner.y, inner.w, inner.h / 2);
            self.round_top_dev(
                sheen,
                irad,
                &[
                    (0.0, white.with_alpha(p.sheen_top)),
                    (1.0, white.with_alpha(p.sheen_bottom)),
                ],
            );
        }
        // Straight edge lines stop where the corner curve begins.
        let corner = irad.ceil() as i32;
        let line = |y| IRect::new(inner.x + corner, y, inner.w - 2 * corner, h);
        if p.gloss_line > 0 {
            self.fill_dev(line(inner.y), white.with_alpha(p.gloss_line));
        }
        if p.shade_line.a > 0 {
            self.fill_dev(line(inner.bottom() - h), p.shade_line);
        }
        if p.sunk {
            let ink = self.theme.palette.ink;
            self.fill_dev(line(inner.y), ink.with_alpha(150));
            self.fill_dev(line(inner.y + h), ink.with_alpha(60));
        }
    }

    /// A selected row of a list or tree. Neighbouring selected rows join
    /// into one pane: `joined_top` and `joined_bottom` leave out the rim
    /// and the rounded corners on that side, the gloss line only runs along
    /// the top of a run.
    pub fn row_selection(
        &mut self,
        r: Rect,
        radius: f32,
        look: &RowSelection,
        joined_top: bool,
        joined_bottom: bool,
    ) {
        let o = self.dev(r);
        if o.intersect(&self.clip).is_empty() {
            return;
        }
        let h = self.hair();
        let rad = radius * self.scale;
        let (rt, rb) = (
            if joined_top { 0.0 } else { rad },
            if joined_bottom { 0.0 } else { rad },
        );
        // A joined edge has no rim: the body runs on into the next row.
        let inner = IRect::new(
            o.x + h,
            if joined_top { o.y } else { o.y + h },
            o.w - 2 * h,
            o.h - if joined_top { 0 } else { h } - if joined_bottom { 0 } else { h },
        );
        let irad = |r: f32| (r - h as f32).max(0.0);
        let l = self.to_local(o);
        let li = self.to_local(inner);
        let mut pb = PathBuilder::new();
        push_ends_rect(&mut pb, l, rt, rb);
        push_ends_rect(&mut pb, li, irad(rt), irad(rb));
        if let Some(path) = pb.finish() {
            self.fill_local_path(
                &path,
                &solid_paint(look.rim),
                FillRule::EvenOdd,
                Transform::identity(),
            );
        }
        let mut pb = PathBuilder::new();
        push_ends_rect(&mut pb, li, irad(rt), irad(rb));
        if let Some(path) = pb.finish() {
            self.fill_local_path(
                &path,
                &solid_paint(look.fill),
                FillRule::Winding,
                Transform::identity(),
            );
        }
        if !joined_top {
            let corner = irad(rad).ceil() as i32;
            self.fill_dev(
                IRect::new(inner.x + corner, inner.y, inner.w - 2 * corner, h),
                look.gloss,
            );
            self.fill_dev(
                IRect::new(inner.x + h, inner.y + h, inner.w - 2 * h, h),
                look.gloss.fade(0.35),
            );
        }
    }

    /// Rounded top corners, square bottom, filled with a vertical gradient.
    fn round_top_dev(&mut self, r: IRect, radius: f32, stops: &[(f32, Rgba)]) {
        if r.is_empty() || r.intersect(&self.clip).is_empty() {
            return;
        }
        let l = self.to_local(r);
        let Some(path) = rounded_top_rect(l.x as f32, l.y as f32, l.w as f32, l.h as f32, radius)
        else {
            return;
        };
        let paint = gradient_paint(l.y as f32, l.bottom() as f32, stops, true);
        self.fill_local_path(&path, &paint, FillRule::Winding, Transform::identity());
    }

    /// A sunken well (fields, lists, tracks): ink outline, dark face, an
    /// inner shadow along the top and left edge and a faint light line
    /// along the bottom, so the face sits below the window surface.
    pub fn sunken(&mut self, r: Rect, radius: f32, face: Rgba) {
        let o = self.dev(r);
        if o.intersect(&self.clip).is_empty() {
            return;
        }
        let h = self.hair();
        let rad = radius * self.scale;
        let p = &self.theme.palette;
        let (outline, ink, light) = (p.outline, p.ink, p.bevel_light);
        self.round_dev(o, rad, Fill::Solid(outline));
        let inner = o.inset(h);
        let irad = (rad - h as f32).max(0.0);
        self.round_dev(inner, irad, Fill::Solid(face));
        let corner = irad.ceil() as i32;
        self.fill_dev(
            IRect::new(inner.x + corner, inner.y, inner.w - 2 * corner, h),
            ink.with_alpha(200),
        );
        self.fill_dev(
            IRect::new(inner.x + corner, inner.y + h, inner.w - 2 * corner, h),
            ink.with_alpha(70),
        );
        self.fill_dev(
            IRect::new(
                inner.x,
                inner.y + corner.max(h),
                h,
                inner.h - 2 * corner.max(h),
            ),
            ink.with_alpha(90),
        );
        self.fill_dev(
            IRect::new(
                inner.x + corner,
                inner.bottom() - h,
                inner.w - 2 * corner,
                h,
            ),
            light.with_alpha(110),
        );
    }

    /// A raised flat panel (menus, popups, tooltips, group frames): outline,
    /// light line along the top and left, dark line along the bottom and
    /// right, like the bevel of the window frames.
    pub fn raised(&mut self, r: Rect, face: Rgba) {
        let o = self.dev(r);
        if o.intersect(&self.clip).is_empty() {
            return;
        }
        let h = self.hair();
        let p = &self.theme.palette;
        let (outline, light, dark) = (p.outline, p.bevel_light, p.bevel_dark);
        self.fill_dev(o, outline);
        let i = o.inset(h);
        self.fill_dev(i, face);
        self.fill_dev(IRect::new(i.x, i.y, i.w, h), light);
        self.fill_dev(IRect::new(i.x, i.y, h, i.h), light);
        self.fill_dev(IRect::new(i.x + h, i.bottom() - h, i.w - h, h), dark);
        self.fill_dev(IRect::new(i.right() - h, i.y + h, h, i.h - h), dark);
    }

    /// A tab of a tab strip: an outline over the top and the sides, rounded
    /// top corners, a vertical gradient face with a gloss line along the
    /// top, a light bevel down the left and a dark one down the right side.
    /// A `joined` tab reaches two hairlines further down over the outline
    /// and the top bevel of a [`Self::raised`] page right below it, so tab
    /// and page read as one surface.
    pub fn tab(&mut self, r: Rect, radius: f32, stops: &[(f32, Rgba)], joined: bool) {
        let mut o = self.dev(r);
        let h = self.hair();
        if joined {
            o.h += 2 * h;
        }
        if o.is_empty() || o.intersect(&self.clip).is_empty() {
            return;
        }
        let p = &self.theme.palette;
        let (outline, light, dark, white) = (p.outline, p.bevel_light, p.bevel_dark, p.white);
        let rad = radius * self.scale;
        // The side outlines stop above the bevel line of the page, which
        // runs on under the edges of a joined tab.
        let side = if joined { o.h - h } else { o.h };
        self.round_top_dev(
            IRect::new(o.x, o.y, o.w, side),
            rad,
            &[(0.0, outline), (1.0, outline)],
        );
        let inner = IRect::new(o.x + h, o.y + h, o.w - 2 * h, o.h - h);
        let irad = (rad - h as f32).max(0.0);
        self.round_top_dev(inner, irad, stops);
        let corner = irad.ceil() as i32;
        self.fill_dev(
            IRect::new(inner.x + corner, inner.y, inner.w - 2 * corner, h),
            white.with_alpha(60),
        );
        let down = inner.h - corner;
        self.fill_dev(IRect::new(inner.x, inner.y + corner, h, down), light);
        let right = if joined { down - h } else { down };
        self.fill_dev(
            IRect::new(inner.right() - h, inner.y + corner, h, right),
            dark,
        );
    }

    /// A hairline ring `inset` hairlines inside the edge of `r`, for
    /// accents within an outline (default buttons).
    pub fn outline_inset(&mut self, r: Rect, radius: f32, inset: i32, color: Rgba) {
        let h = self.hair();
        let o = self.dev(r).inset(inset * h);
        let rad = (radius * self.scale - (inset * h) as f32).max(0.0);
        self.ring_dev(o, rad, h, color);
    }

    /// The keyboard focus ring around `r`.
    pub fn focus_ring(&mut self, r: Rect, radius: f32) {
        let m = &self.theme.metrics;
        let out = m.focus_gap + m.focus_width;
        let o = self.dev(r.inflate(out));
        let w = self.px(m.focus_width);
        let color = self.theme.palette.focus.with_alpha(230);
        self.ring_dev(o, (radius + out) * self.scale, w, color);
    }

    /// Feedback around a drop target while something is dragged over it.
    pub fn drop_highlight(&mut self, r: Rect, radius: f32) {
        let o = self.dev(r);
        let w = self.px(self.theme.metrics.focus_width);
        let p = &self.theme.palette;
        let (fill, ring) = (p.pink.with_alpha(40), p.pink);
        self.round_dev(o, radius * self.scale, Fill::Solid(fill));
        self.ring_dev(o, radius * self.scale, w, ring);
    }

    /// Soft drop shadow around and below a floating rectangle (menus,
    /// tooltips); it extends `metrics.shadow` beyond `r`.
    pub fn shadow(&mut self, r: Rect, radius: f32) {
        let steps = self.px(self.theme.metrics.shadow);
        let base = self.dev(r);
        let drop = self.hair();
        let color = self.theme.palette.shadow;
        for i in (1..=steps).rev() {
            let alpha = (110 / steps.max(1)) as u8;
            let o = IRect::new(
                base.x - i + drop,
                base.y - i + 2 * drop,
                base.w + 2 * i - 2 * drop,
                base.h + 2 * i - drop,
            );
            self.round_dev(
                o,
                radius * self.scale + i as f32,
                Fill::Solid(color.with_alpha(alpha)),
            );
        }
    }

    /// Horizontal etched line: a dark line with a light line below.
    pub fn etched_h(&mut self, x: f32, y: f32, w: f32) {
        let d = self.dev(Rect::new(x, y, w, 1.0));
        let h = self.hair();
        let p = &self.theme.palette;
        let (dark, light) = (p.bevel_dark, p.bevel_light);
        self.fill_dev(IRect::new(d.x, d.y, d.w, h), dark);
        self.fill_dev(IRect::new(d.x, d.y + h, d.w, h), light);
    }

    /// Vertical etched line: a dark line with a light line right of it.
    pub fn etched_v(&mut self, x: f32, y: f32, h: f32) {
        let d = self.dev(Rect::new(x, y, 1.0, h));
        let w = self.hair();
        let p = &self.theme.palette;
        let (dark, light) = (p.bevel_dark, p.bevel_light);
        self.fill_dev(IRect::new(d.x, d.y, w, d.h), dark);
        self.fill_dev(IRect::new(d.x + w, d.y, w, d.h), light);
    }

    /// A rounded etched frame (group boxes): a dark ring with a light ring
    /// one hairline lower right, so the frame looks cut into the surface.
    pub fn etched_frame(&mut self, r: Rect, radius: f32) {
        let o = self.dev(r);
        let h = self.hair();
        let rad = radius * self.scale;
        let p = &self.theme.palette;
        let (dark, light) = (p.bevel_dark, p.bevel_light.with_alpha(160));
        self.ring_dev(
            IRect::new(o.x + h, o.y + h, o.w - h, o.h - h),
            rad,
            h,
            light,
        );
        self.ring_dev(IRect::new(o.x, o.y, o.w - h, o.h - h), rad, h, dark);
    }

    /// Three short grip ridges centred in `r` (splitters, scroll thumbs),
    /// each a light line over a dark one.
    pub fn grip(&mut self, r: Rect, vertical_ridges: bool) {
        let c = self.dev(r);
        let h = self.hair();
        let gap = 3 * h;
        let len = self.px(6.0);
        let p = &self.theme.palette;
        let (light, dark) = (p.white.with_alpha(70), p.ink.with_alpha(180));
        for k in -1..=1 {
            if vertical_ridges {
                let x = c.x + c.w / 2 + k * gap - h;
                let y = c.y + (c.h - len) / 2;
                self.fill_dev(IRect::new(x, y, h, len), light);
                self.fill_dev(IRect::new(x + h, y, h, len), dark);
            } else {
                let y = c.y + c.h / 2 + k * gap - h;
                let x = c.x + (c.w - len) / 2;
                self.fill_dev(IRect::new(x, y, len, h), light);
                self.fill_dev(IRect::new(x, y + h, len, h), dark);
            }
        }
    }

    /// Fill an arbitrary path given in logical coordinates.
    pub fn fill_path(&mut self, path: &Path, fill: Fill<'_>) {
        let t = self.path_transform();
        let paint = match fill {
            Fill::Solid(c) => solid_paint(c),
            Fill::Vertical(stops) => {
                let b = path.bounds();
                gradient_paint(b.top(), b.bottom(), stops, true)
            }
        };
        self.ensure_mask();
        let bounds = self.layer_bounds();
        let mask = mask_ref(&self.mask, self.clip, bounds);
        self.pixmap
            .fill_path(path, &paint, FillRule::Winding, t, mask);
    }

    /// Stroke a path given in logical coordinates; `width` is logical.
    pub fn stroke_path(&mut self, path: &Path, width: f32, color: Rgba) {
        let t = self.path_transform();
        let stroke = Stroke {
            width,
            line_cap: tiny_skia::LineCap::Round,
            line_join: tiny_skia::LineJoin::Round,
            ..Stroke::default()
        };
        self.ensure_mask();
        let bounds = self.layer_bounds();
        let mask = mask_ref(&self.mask, self.clip, bounds);
        self.pixmap
            .stroke_path(path, &solid_paint(color), &stroke, t, mask);
    }

    fn path_transform(&self) -> Transform {
        let s = self.scale;
        Transform::from_row(
            s,
            0.0,
            0.0,
            s,
            self.offset.x * s - self.origin.0 as f32,
            self.offset.y * s - self.origin.1 as f32,
        )
    }

    /// A solid triangle pointing in `dir`, centred in `r`, `size` logical
    /// pixels from base to tip. Snapped so the base is a crisp edge.
    pub fn arrow(&mut self, r: Rect, dir: Direction, size: f32, color: Rgba) {
        let d = self.dev(r);
        let tip = self.px(size) as f32;
        let half = tip;
        let cx = (d.x + d.w / 2) as f32 - self.origin.0 as f32;
        let cy = (d.y + d.h / 2) as f32 - self.origin.1 as f32;
        let mut pb = PathBuilder::new();
        match dir {
            Direction::Down => {
                let y0 = cy - (tip / 2.0).floor();
                pb.move_to(cx - half, y0);
                pb.line_to(cx + half, y0);
                pb.line_to(cx, y0 + tip);
            }
            Direction::Up => {
                let y0 = cy + (tip / 2.0).ceil();
                pb.move_to(cx - half, y0);
                pb.line_to(cx + half, y0);
                pb.line_to(cx, y0 - tip);
            }
            Direction::Right => {
                let x0 = cx - (tip / 2.0).floor();
                pb.move_to(x0, cy - half);
                pb.line_to(x0, cy + half);
                pb.line_to(x0 + tip, cy);
            }
            Direction::Left => {
                let x0 = cx + (tip / 2.0).ceil();
                pb.move_to(x0, cy - half);
                pb.line_to(x0, cy + half);
                pb.line_to(x0 - tip, cy);
            }
        }
        pb.close();
        if let Some(path) = pb.finish() {
            self.ensure_mask();
            let bounds = self.layer_bounds();
            let mask = mask_ref(&self.mask, self.clip, bounds);
            self.pixmap.fill_path(
                &path,
                &solid_paint(color),
                FillRule::Winding,
                Transform::identity(),
                mask,
            );
        }
    }

    /// A check mark filling `r`.
    pub fn check_mark(&mut self, r: Rect, color: Rgba) {
        let mut pb = PathBuilder::new();
        pb.move_to(r.x + r.w * 0.2, r.y + r.h * 0.52);
        pb.line_to(r.x + r.w * 0.42, r.y + r.h * 0.74);
        pb.line_to(r.x + r.w * 0.8, r.y + r.h * 0.26);
        if let Some(path) = pb.finish() {
            self.stroke_path(&path, r.w * 0.16, color);
        }
    }

    /// The PinkStarOS star: wine outline, white rim, gradient body.
    pub fn star(&mut self, center: Point, radius: f32, rotation: f32) {
        let Some(path) = star_path(center, radius, rotation) else {
            return;
        };
        let p = &self.theme.palette;
        let (wine, white) = (p.wine, p.white);
        let stops = [(0.0, p.pink_light), (0.45, p.pink), (1.0, p.pink_dark)];
        self.stroke_path(&path, radius * 0.16, wine);
        self.stroke_path(&path, radius * 0.06, white);
        let t = self.path_transform();
        let paint = gradient_paint(center.y - radius, center.y + radius, &stops, true);
        self.ensure_mask();
        let bounds = self.layer_bounds();
        let mask = mask_ref(&self.mask, self.clip, bounds);
        self.pixmap
            .fill_path(&path, &paint, FillRule::Winding, t, mask);
    }

    // --- text and images ---------------------------------------------

    pub fn measure(&mut self, text: &str, font: FontSpec) -> f32 {
        self.res.text.measure(text, font)
    }

    pub fn text_renderer(&mut self) -> &mut TextRenderer {
        &mut self.res.text
    }

    /// Logical top of a line box vertically centred in `r`, on the same
    /// device pixel as [`Self::text`] puts it.
    pub fn line_top(&self, r: Rect, font: FontSpec) -> f32 {
        self.centered_line_y(r, font) as f32 / self.scale - self.offset.y
    }

    /// Device y of a line box vertically centred in `r`.
    fn centered_line_y(&self, r: Rect, font: FontSpec) -> i32 {
        let d = self.dev(r);
        let lh = (font.size * self.scale * 1.25).ceil() as i32;
        d.y + (d.h - lh) / 2
    }

    /// One line of text vertically centred in `r`, aligned horizontally and
    /// shortened with an ellipsis when it does not fit.
    pub fn text(&mut self, r: Rect, text: &str, font: FontSpec, color: Rgba, align: Align) {
        if text.is_empty() {
            return;
        }
        let width = self.res.text.measure(text, font);
        let d = self.dev(r);
        let x = match align {
            Align::Start => d.x,
            Align::Center => {
                d.x + ((d.w as f32 - width * self.scale) / 2.0).round().max(0.0) as i32
            }
            Align::End => d.right() - (width * self.scale).ceil() as i32,
        };
        let y = self.centered_line_y(r, font);
        let max = (width > r.w + 0.5).then_some(r.w);
        let clip = self.to_local(self.clip.intersect(&d));
        let target = TextTarget {
            x: x.max(d.x) - self.origin.0,
            y: y - self.origin.1,
            clip,
        };
        self.res
            .text
            .draw(self.pixmap, target, text, max, font, color, self.scale);
    }

    /// One line of text whose line box starts at `x`, `y` (logical), never
    /// shortened, drawn only inside `clip`. Editors scroll text this way.
    #[allow(clippy::too_many_arguments)]
    pub fn text_at(&mut self, x: f32, y: f32, clip: Rect, text: &str, font: FontSpec, color: Rgba) {
        if text.is_empty() {
            return;
        }
        let d = self.dev(clip);
        let clip = self.to_local(self.clip.intersect(&d));
        if clip.is_empty() {
            return;
        }
        let at = self.dev(Rect::new(x, y, 0.0, 0.0));
        let target = TextTarget {
            x: at.x - self.origin.0,
            y: at.y - self.origin.1,
            clip,
        };
        self.res
            .text
            .draw(self.pixmap, target, text, None, font, color, self.scale);
    }

    /// Text with a one device pixel shadow below it, for plastic surfaces.
    pub fn text_shadowed(
        &mut self,
        r: Rect,
        text: &str,
        font: FontSpec,
        color: Rgba,
        shadow: Option<Rgba>,
        align: Align,
    ) {
        if let Some(s) = shadow {
            let dy = self.hair() as f32 / self.scale;
            self.text(r.translate(0.0, dy), text, font, s, align);
        }
        self.text(r, text, font, color, align);
    }

    /// Underline the byte range `range` of `text` drawn with [`Self::text`]
    /// at `Align::Start` in `r` (mnemonics, links).
    pub fn underline(
        &mut self,
        r: Rect,
        text: &str,
        range: (usize, usize),
        font: FontSpec,
        color: Rgba,
    ) {
        let scale = self.scale;
        let x0 = self.res.text.caret_x(text, font, range.0, scale);
        let x1 = self.res.text.caret_x(text, font, range.1, scale);
        let d = self.dev(r);
        let y = self.centered_line_y(r, font) + (font.size * scale * 1.12).round() as i32;
        let line = IRect::new(
            d.x + (x0 * scale).round() as i32,
            y,
            ((x1 - x0) * scale).round().max(1.0) as i32,
            self.hair(),
        );
        self.fill_dev(line.intersect(&d), color);
    }

    /// An icon from the icon cache, centred in `r` at the largest whole
    /// device size that fits.
    pub fn icon(&mut self, r: Rect, name: &str, opacity: f32) {
        let d = self.dev(r);
        let size = d.w.min(d.h);
        if size <= 0 {
            return;
        }
        let x = d.x + (d.w - size) / 2 - self.origin.0;
        let y = d.y + (d.h - size) / 2 - self.origin.1;
        self.ensure_mask();
        let bounds = self.layer_bounds();
        let mask = mask_ref(&self.mask, self.clip, bounds);
        let Some(icon) = self.res.icons.get(name, size as u32) else {
            return;
        };
        let paint = PixmapPaint {
            opacity: opacity.clamp(0.0, 1.0),
            ..PixmapPaint::default()
        };
        self.pixmap
            .draw_pixmap(x, y, icon.as_ref(), &paint, Transform::identity(), mask);
    }

    /// A raster image scaled into `r`.
    pub fn image(&mut self, r: Rect, image: &Pixmap, opacity: f32) {
        self.image_filtered(r, image, opacity, None);
    }

    /// Draw `image` stretched over `r` with a chosen filter: `Nearest`
    /// shows single pixels when zoomed in, `Bicubic` stays smooth. `None`
    /// takes nearest at 1:1 and bilinear otherwise, like [`Self::image`].
    pub fn image_filtered(
        &mut self,
        r: Rect,
        image: &Pixmap,
        opacity: f32,
        quality: Option<FilterQuality>,
    ) {
        let d = self.to_local(self.dev(r));
        if d.is_empty() || image.width() == 0 || image.height() == 0 {
            return;
        }
        let sx = d.w as f32 / image.width() as f32;
        let sy = d.h as f32 / image.height() as f32;
        let quality = quality.unwrap_or(
            if (sx - 1.0).abs() < f32::EPSILON && (sy - 1.0).abs() < f32::EPSILON {
                FilterQuality::Nearest
            } else {
                FilterQuality::Bilinear
            },
        );
        let paint = PixmapPaint {
            opacity: opacity.clamp(0.0, 1.0),
            quality,
            ..PixmapPaint::default()
        };
        self.ensure_mask();
        let bounds = self.layer_bounds();
        let mask = mask_ref(&self.mask, self.clip, bounds);
        self.pixmap.draw_pixmap(
            0,
            0,
            image.as_ref(),
            &paint,
            Transform::from_row(sx, 0.0, 0.0, sy, d.x as f32, d.y as f32),
            mask,
        );
    }
}

/// Five pointed star path around `center`.
pub fn star_path(center: Point, radius: f32, rotation: f32) -> Option<Path> {
    // Inner radius ratio of the PinkStarOS star.
    const INNER: f32 = 0.41;
    let mut pb = PathBuilder::new();
    for i in 0..10 {
        let a = rotation - std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
        let r = if i % 2 == 0 { radius } else { radius * INNER };
        let (x, y) = (center.x + r * a.cos(), center.y + r * a.sin());
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    pb.close();
    pb.finish()
}

/// The clip mask, if the clip is smaller than the layer.
fn mask_ref(mask: &Option<(IRect, Mask)>, clip: IRect, bounds: IRect) -> Option<&Mask> {
    if clip.contains_rect(&bounds) {
        None
    } else {
        mask.as_ref().filter(|(r, _)| *r == clip).map(|(_, m)| m)
    }
}

fn push_round_rect(pb: &mut PathBuilder, r: IRect, radius: f32) {
    let (x, y, w, h) = (r.x as f32, r.y as f32, r.w as f32, r.h as f32);
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    if let Some(path) = rounded_rect(x, y, w, h, radius.max(0.0)) {
        pb.push_path(&path);
    }
}

fn sk_rect(r: IRect) -> Option<SkRect> {
    SkRect::from_xywh(r.x as f32, r.y as f32, r.w as f32, r.h as f32)
}

fn solid_paint(color: Rgba) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color(color.to_skia());
    paint.anti_alias = true;
    paint
}

fn gradient_paint(y0: f32, y1: f32, stops: &[(f32, Rgba)], anti_alias: bool) -> Paint<'static> {
    let fallback = stops
        .first()
        .map_or(Rgba::rgb(0, 0, 0).with_alpha(0), |s| s.1);
    let shader = LinearGradient::new(
        SkPoint::from_xy(0.0, y0),
        SkPoint::from_xy(0.0, y1.max(y0 + 1.0)),
        stops
            .iter()
            .map(|(p, c)| GradientStop::new(*p, c.to_skia()))
            .collect(),
        SpreadMode::Pad,
        Transform::identity(),
    )
    .unwrap_or(Shader::SolidColor(fallback.to_skia()));
    Paint {
        shader,
        anti_alias,
        ..Paint::default()
    }
}

/// Path of a rectangle with all corners rounded with radius `r`.
pub fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    // Control point distance that approximates a quarter circle with a cubic.
    let k = r * 0.552_284_8;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

/// Add a rectangle with the top corners rounded by `top` and the bottom
/// corners by `bottom` to a path.
fn push_ends_rect(pb: &mut PathBuilder, r: IRect, top: f32, bottom: f32) {
    let (x, y, w, h) = (r.x as f32, r.y as f32, r.w as f32, r.h as f32);
    let t = top.min(w / 2.0).min(h / 2.0).max(0.0);
    let b = bottom.min(w / 2.0).min(h / 2.0).max(0.0);
    let (kt, kb) = (t * 0.552_284_8, b * 0.552_284_8);
    pb.move_to(x + t, y);
    pb.line_to(x + w - t, y);
    pb.cubic_to(x + w - t + kt, y, x + w, y + t - kt, x + w, y + t);
    pb.line_to(x + w, y + h - b);
    pb.cubic_to(
        x + w,
        y + h - b + kb,
        x + w - b + kb,
        y + h,
        x + w - b,
        y + h,
    );
    pb.line_to(x + b, y + h);
    pb.cubic_to(x + b - kb, y + h, x, y + h - b + kb, x, y + h - b);
    pb.line_to(x, y + t);
    pb.cubic_to(x, y + t - kt, x + t - kt, y, x + t, y);
    pb.close();
}

/// Path of a rectangle whose top two corners are rounded with radius `r`.
pub fn rounded_top_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w / 2.0).min(h).max(0.0);
    let k = r * 0.552_284_8;
    let mut pb = PathBuilder::new();
    pb.move_to(x, y + h);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h);
    pb.close();
    pb.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_painter(w: u32, h: u32, scale: f32, f: impl FnOnce(&mut Painter<'_>)) -> Pixmap {
        let Some(mut pixmap) = Pixmap::new(w, h) else {
            panic!("pixmap");
        };
        let theme = Theme::default();
        let mut res = Resources::new();
        let mut p = Painter::new(&mut pixmap, (0, 0), scale, &theme, &mut res);
        f(&mut p);
        pixmap
    }

    fn alpha(p: &Pixmap, x: u32, y: u32) -> u8 {
        p.pixel(x, y).map_or(0, |c| c.alpha())
    }

    #[test]
    fn rect_edges_are_crisp_at_fractional_scale() {
        let red = Rgba::rgb(255, 0, 0);
        let p = with_painter(20, 20, 1.5, |p| {
            p.fill_rect(Rect::new(1.0, 1.0, 5.0, 5.0), red)
        });
        // 1.5..9.0 rounds to 2..9: fully opaque inside, untouched outside.
        assert_eq!(alpha(&p, 2, 2), 255);
        assert_eq!(alpha(&p, 8, 8), 255);
        assert_eq!(alpha(&p, 1, 1), 0);
        assert_eq!(alpha(&p, 9, 9), 0);
    }

    #[test]
    fn hairline_is_whole_pixels() {
        for (scale, expect) in [(1.0, 1), (1.25, 1), (1.5, 2), (2.0, 2)] {
            let mut hair = 0;
            with_painter(4, 4, scale, |p| hair = p.hair());
            assert_eq!(hair, expect, "scale {scale}");
        }
    }

    #[test]
    fn clip_limits_all_primitives() {
        let red = Rgba::rgb(255, 0, 0);
        let p = with_painter(40, 40, 1.0, |p| {
            p.push_clip(Rect::new(0.0, 0.0, 10.0, 10.0));
            p.fill_rect(Rect::new(0.0, 0.0, 40.0, 40.0), red);
            p.round_rect(Rect::new(0.0, 0.0, 40.0, 40.0), 4.0, Fill::Solid(red));
            p.star(Point::new(20.0, 20.0), 15.0, 0.0);
            p.icon(Rect::new(0.0, 0.0, 40.0, 40.0), "folder", 1.0);
            p.pop_clip();
        });
        for y in 0..40 {
            for x in 0..40 {
                if x >= 10 || y >= 10 {
                    assert_eq!(alpha(&p, x, y), 0, "{x},{y}");
                }
            }
        }
        assert_eq!(alpha(&p, 5, 5), 255);
    }

    #[test]
    fn offset_moves_drawing() {
        let red = Rgba::rgb(255, 0, 0);
        let p = with_painter(20, 20, 2.0, |p| {
            p.push_offset(3.0, 0.0);
            p.fill_rect(Rect::new(0.0, 0.0, 1.0, 1.0), red);
            p.pop_offset();
        });
        assert_eq!(alpha(&p, 6, 0), 255);
        assert_eq!(alpha(&p, 5, 0), 0);
    }

    #[test]
    fn layer_origin_is_subtracted() {
        let Some(mut pixmap) = Pixmap::new(10, 10) else {
            panic!("pixmap");
        };
        let theme = Theme::default();
        let mut res = Resources::new();
        let mut p = Painter::new(&mut pixmap, (100, 100), 1.0, &theme, &mut res);
        p.fill_rect(Rect::new(100.0, 100.0, 2.0, 2.0), Rgba::rgb(0, 0, 255));
        p.fill_rect(Rect::new(0.0, 0.0, 50.0, 50.0), Rgba::rgb(255, 0, 0));
        assert_eq!(alpha(&pixmap, 0, 0), 255);
        assert_eq!(pixmap.pixel(0, 0).map(|c| c.blue()), Some(255));
        assert_eq!(alpha(&pixmap, 5, 5), 0);
    }

    #[test]
    fn plastic_has_outline_and_lighter_top() {
        let theme = Theme::default();
        let style = theme.plastic(crate::theme::PlasticKind::Accent, Default::default());
        let p = with_painter(40, 24, 1.0, |p| {
            p.plastic(Rect::new(0.0, 0.0, 40.0, 24.0), 4.0, &style)
        });
        let px = |x, y| {
            p.pixel(x, y)
                .map_or((0, 0, 0), |c| (c.red(), c.green(), c.blue()))
        };
        assert_eq!(
            px(20, 0),
            (style.outline.r, style.outline.g, style.outline.b)
        );
        let top = px(20, 3);
        let bottom = px(20, 21);
        assert!(top.1 > bottom.1, "{top:?} {bottom:?}");
    }

    #[test]
    fn joined_tab_opens_the_page_edge() {
        let theme = Theme::default();
        let pal = &theme.palette;
        let face = Rgba::rgb(0x50, 0x20, 0x20);
        for scale in [1.0, 2.0] {
            let pix = with_painter(80, 80, scale, |p| {
                p.raised(Rect::new(0.0, 20.0, 40.0, 20.0), pal.panel);
                p.tab(
                    Rect::new(4.0, 4.0, 24.0, 16.0),
                    4.0,
                    &[(0.0, face), (1.0, face)],
                    true,
                );
            });
            let px = |x: f32, y: f32| {
                pix.pixel((x * scale) as u32, (y * scale) as u32)
                    .map_or((0, 0, 0), |c| (c.red(), c.green(), c.blue()))
            };
            let rgb = |c: Rgba| (c.r, c.g, c.b);
            // Under the tab the page outline and bevel give way to the face,
            // beside it they run on.
            assert_eq!(px(16.0, 20.0), rgb(face), "scale {scale}");
            assert_eq!(px(16.0, 20.0 + 1.0 / scale), rgb(face), "scale {scale}");
            assert_eq!(px(32.0, 20.0), rgb(pal.outline), "scale {scale}");
            // The tab's own outline closes it at the top and the sides.
            assert_eq!(px(16.0, 4.0), rgb(pal.outline), "scale {scale}");
            assert_eq!(px(4.0, 12.0), rgb(pal.outline), "scale {scale}");
        }
    }
}
