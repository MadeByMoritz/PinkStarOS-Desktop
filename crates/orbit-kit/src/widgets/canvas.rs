// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! An image surface with zoom and pan, for image viewers and previews.

use std::sync::Arc;

use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

use crate::app::Cx;
use crate::event::{MouseButton, ScrollDelta};
use crate::geom::{Point, Rect, Size};
use crate::painter::Painter;
use crate::widget::{ActionKind, CursorShape, PaintCx, Response, Widget, WidgetEvent};

/// Zoom factor of one wheel step or one zoom key press.
pub const ZOOM_STEP: f32 = 1.25;
pub const MIN_ZOOM: f32 = 0.01;
pub const MAX_ZOOM: f32 = 64.0;

/// Where an image sits in a view, in device pixels; the logic of
/// [`ImageCanvas`].
///
/// A zoom of 1.0 shows one image pixel on one screen pixel. In fit mode
/// the zoom follows the view so the whole image shows, never enlarged.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZoomPan {
    pub image: Size,
    pub view: Size,
    pub fit: bool,
    zoom: f32,
    /// Image point at the centre of the view.
    center: Point,
}

impl ZoomPan {
    pub fn new(image: Size, view: Size) -> Self {
        let mut z = Self {
            image,
            view,
            fit: true,
            zoom: 1.0,
            center: Point::new(image.w / 2.0, image.h / 2.0),
        };
        z.refit();
        z
    }

    pub fn fit_zoom(&self) -> f32 {
        if self.image.w <= 0.0 || self.image.h <= 0.0 {
            return 1.0;
        }
        (self.view.w / self.image.w)
            .min(self.view.h / self.image.h)
            .min(1.0)
    }

    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    fn refit(&mut self) {
        if self.fit {
            self.zoom = self.fit_zoom();
            self.center = Point::new(self.image.w / 2.0, self.image.h / 2.0);
        }
        self.clamp_center();
    }

    pub fn set_view(&mut self, view: Size) {
        self.view = view;
        self.refit();
    }

    pub fn set_image(&mut self, image: Size) {
        self.image = image;
        self.fit = true;
        self.refit();
    }

    /// Back to the whole image.
    pub fn set_fit(&mut self) {
        self.fit = true;
        self.refit();
    }

    /// Set the zoom keeping the image point under `at` (view coordinates)
    /// where it is; `None` zooms around the view centre.
    pub fn zoom_to(&mut self, zoom: f32, at: Option<Point>) {
        let zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        let at = at.unwrap_or(Point::new(self.view.w / 2.0, self.view.h / 2.0));
        let before = self.to_image(at);
        self.zoom = zoom;
        self.fit = false;
        // Put `before` back under `at`.
        self.center = Point::new(
            before.x - (at.x - self.view.w / 2.0) / zoom,
            before.y - (at.y - self.view.h / 2.0) / zoom,
        );
        self.clamp_center();
    }

    pub fn zoom_by(&mut self, factor: f32, at: Option<Point>) {
        self.zoom_to(self.zoom * factor, at);
    }

    /// Move the image by a pointer travel in view pixels.
    pub fn pan(&mut self, dx: f32, dy: f32) {
        self.center = Point::new(
            self.center.x - dx / self.zoom,
            self.center.y - dy / self.zoom,
        );
        self.clamp_center();
    }

    /// Whether the image is larger than the view, so panning moves it.
    pub fn can_pan(&self) -> bool {
        self.image.w * self.zoom > self.view.w + 0.5 || self.image.h * self.zoom > self.view.h + 0.5
    }

    fn clamp_center(&mut self) {
        let clamp = |c: f32, img: f32, view: f32, zoom: f32| {
            let half = view / 2.0 / zoom;
            if img * zoom <= view {
                img / 2.0
            } else {
                c.clamp(half, img - half)
            }
        };
        self.center = Point::new(
            clamp(self.center.x, self.image.w, self.view.w, self.zoom),
            clamp(self.center.y, self.image.h, self.view.h, self.zoom),
        );
    }

    /// The image point shown at a view point.
    pub fn to_image(&self, at: Point) -> Point {
        Point::new(
            self.center.x + (at.x - self.view.w / 2.0) / self.zoom,
            self.center.y + (at.y - self.view.h / 2.0) / self.zoom,
        )
    }

    /// The image rectangle in view coordinates.
    pub fn image_rect(&self) -> Rect {
        let w = self.image.w * self.zoom;
        let h = self.image.h * self.zoom;
        Rect::new(
            self.view.w / 2.0 - self.center.x * self.zoom,
            self.view.h / 2.0 - self.center.y * self.zoom,
            w,
            h,
        )
    }
}

/// Halved copies of an image down to about `min_side` pixels, each the box
/// filtered average of the one before. Drawing a large photo small from
/// the nearest level keeps it free of aliasing; build them on a worker.
pub fn mip_chain(image: &Pixmap, min_side: u32) -> Vec<Arc<Pixmap>> {
    let mut out: Vec<Arc<Pixmap>> = Vec::new();
    let mut src = image.clone();
    while src.width().min(src.height()) / 2 >= min_side.max(1) {
        let (w, h) = (src.width() / 2, src.height() / 2);
        let Some(mut dst) = Pixmap::new(w, h) else {
            break;
        };
        let sw = src.width() as usize;
        let s = src.data();
        let d = dst.data_mut();
        for y in 0..h as usize {
            for x in 0..w as usize {
                for c in 0..4 {
                    let at = |xx: usize, yy: usize| u32::from(s[(yy * sw + xx) * 4 + c]);
                    let sum = at(2 * x, 2 * y)
                        + at(2 * x + 1, 2 * y)
                        + at(2 * x, 2 * y + 1)
                        + at(2 * x + 1, 2 * y + 1);
                    d[(y * w as usize + x) * 4 + c] = ((sum + 2) / 4) as u8;
                }
            }
        }
        out.push(Arc::new(dst.clone()));
        src = dst;
    }
    out
}

/// Shows an image fitted into the view or zoomed. The wheel zooms around
/// the pointer, dragging pans, a double click switches between fit and
/// 100 %. Zoom changes report [`ActionKind::ValueChanged`] with the zoom.
/// Applications bind keys to [`Self::zoom_by`], [`Self::set_fit`] and
/// [`Self::set_zoom`].
pub struct ImageCanvas {
    image: Option<Arc<Pixmap>>,
    mips: Vec<Arc<Pixmap>>,
    zp: ZoomPan,
    /// Last pointer position while panning.
    grab: Option<Point>,
    scale: f32,
    /// Checkerboard behind transparent images.
    checker: bool,
    /// The image has no transparent pixels.
    opaque: bool,
}

impl Default for ImageCanvas {
    fn default() -> Self {
        Self::new()
    }
}

impl ImageCanvas {
    pub fn new() -> Self {
        Self {
            image: None,
            mips: Vec::new(),
            zp: ZoomPan::new(Size::ZERO, Size::ZERO),
            grab: None,
            scale: 1.0,
            checker: true,
            opaque: true,
        }
    }

    pub fn checker(mut self, checker: bool) -> Self {
        self.checker = checker;
        self
    }

    /// Show an image fitted; `mips` from [`mip_chain`] may be empty.
    pub fn set_image(
        &mut self,
        cx: &mut Cx<'_>,
        image: Option<Arc<Pixmap>>,
        mips: Vec<Arc<Pixmap>>,
    ) {
        let size = image.as_ref().map_or(Size::ZERO, |p| {
            Size::new(p.width() as f32, p.height() as f32)
        });
        self.opaque = image.as_ref().is_none_or(|p| is_opaque(p));
        self.image = image;
        self.mips = mips;
        self.zp.set_image(size);
        cx.request_paint();
        cx.emit(ActionKind::ValueChanged(f64::from(self.zp.zoom())));
    }

    /// Swap the pixels of an image of the same size, keeping zoom and
    /// position (frames of an animation).
    pub fn replace_pixels(&mut self, cx: &mut Cx<'_>, image: Arc<Pixmap>) {
        if self
            .image
            .as_ref()
            .is_some_and(|i| i.width() == image.width() && i.height() == image.height())
        {
            self.opaque = is_opaque(&image);
            self.image = Some(image);
            self.mips.clear();
            cx.request_paint();
        } else {
            self.set_image(cx, Some(image), Vec::new());
        }
    }

    pub fn image(&self) -> Option<&Arc<Pixmap>> {
        self.image.as_ref()
    }

    pub fn zoom_pan(&self) -> &ZoomPan {
        &self.zp
    }

    pub fn zoom(&self) -> f32 {
        self.zp.zoom()
    }

    pub fn is_fit(&self) -> bool {
        self.zp.fit
    }

    fn changed(&mut self, cx: &mut Cx<'_>) {
        cx.request_paint();
        cx.emit(ActionKind::ValueChanged(f64::from(self.zp.zoom())));
    }

    pub fn set_fit(&mut self, cx: &mut Cx<'_>) {
        self.zp.set_fit();
        self.changed(cx);
    }

    /// Zoom around the view centre; 1.0 is 100 %.
    pub fn set_zoom(&mut self, cx: &mut Cx<'_>, zoom: f32) {
        self.zp.zoom_to(zoom, None);
        self.changed(cx);
    }

    pub fn zoom_by(&mut self, cx: &mut Cx<'_>, factor: f32) {
        self.zp.zoom_by(factor, None);
        self.changed(cx);
    }

    /// The source to draw from: the smallest mip level still at least as
    /// large as the drawn image, so downscaling stays smooth.
    fn source(&self) -> Option<&Arc<Pixmap>> {
        let image = self.image.as_ref()?;
        let want = image.width() as f32 * self.zp.zoom();
        Some(
            self.mips
                .iter()
                .rev()
                .find(|m| m.width() as f32 >= want)
                .unwrap_or(image),
        )
    }

    fn to_view(&self, cx: &Cx<'_>, pos: Point) -> Point {
        let r = cx.rect();
        Point::new((pos.x - r.x) * self.scale, (pos.y - r.y) * self.scale)
    }
}

impl Widget for ImageCanvas {
    fn measure(&mut self, _cx: &mut Cx<'_>, avail: Size) -> Size {
        Size::new(avail.w.min(320.0), avail.h.min(240.0))
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        self.scale = cx.scale();
        let view = Size::new(rect.w * self.scale, rect.h * self.scale);
        if view != self.zp.view {
            let zoom = self.zp.zoom();
            self.zp.set_view(view);
            if self.zp.zoom() != zoom {
                cx.emit(ActionKind::ValueChanged(f64::from(self.zp.zoom())));
            }
        }
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let r = cx.rect;
        p.fill_rect(r, theme.palette.field);
        let Some(src) = self.source().cloned() else {
            return;
        };
        let s = p.scale();
        let ir = self.zp.image_rect();
        // Device pixels to logical, snapped so 100 % stays pixel exact.
        let dest = Rect::new(
            r.x + (ir.x.round()) / s,
            r.y + (ir.y.round()) / s,
            ir.w.round() / s,
            ir.h.round() / s,
        );
        p.push_clip(r);
        if self.checker && !self.opaque {
            paint_checker(p, dest.intersect(&r));
        }
        let zoom = self.zp.zoom();
        // Enlarged or 1:1 pixels stay crisp; everything else is smoothed.
        let quality = if zoom >= 2.0 || (zoom - 1.0).abs() < 1e-3 {
            FilterQuality::Nearest
        } else {
            FilterQuality::Bicubic
        };
        p.image_filtered(dest, &src, 1.0, Some(quality));
        p.pop_clip();
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        match event {
            WidgetEvent::Scroll { pos, delta } => {
                let steps = match delta {
                    ScrollDelta::Lines { y, .. } => -y,
                    ScrollDelta::Pixels { y, .. } => -y / 48.0,
                };
                if steps != 0.0 && self.image.is_some() {
                    let at = self.to_view(cx, pos);
                    self.zp.zoom_by(ZOOM_STEP.powf(steps), Some(at));
                    self.changed(cx);
                }
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                clicks,
                ..
            } => {
                if clicks == 2 && self.image.is_some() {
                    let at = self.to_view(cx, pos);
                    if self.zp.fit {
                        self.zp.zoom_to(1.0, Some(at));
                    } else {
                        self.zp.set_fit();
                    }
                    self.changed(cx);
                    return Response::Handled;
                }
                if self.zp.can_pan() {
                    self.grab = Some(pos);
                    return Response::Capture;
                }
                Response::Handled
            }
            WidgetEvent::PointerMove(pos) => {
                if let Some(last) = self.grab {
                    self.zp
                        .pan((pos.x - last.x) * self.scale, (pos.y - last.y) * self.scale);
                    self.grab = Some(pos);
                    cx.request_paint();
                }
                Response::Handled
            }
            WidgetEvent::Release {
                button: MouseButton::Left,
                ..
            } => {
                self.grab = None;
                Response::Handled
            }
            _ => Response::Ignored,
        }
    }

    fn cursor(&self, _pos: Point) -> CursorShape {
        if self.grab.is_some() {
            CursorShape::Grabbing
        } else if self.zp.can_pan() {
            CursorShape::Pointer
        } else {
            CursorShape::Default
        }
    }
}

fn is_opaque(p: &Pixmap) -> bool {
    p.data().as_chunks::<4>().0.iter().all(|px| px[3] == 255)
}

/// Grey checks behind transparent pixels.
fn paint_checker(p: &mut Painter<'_>, r: Rect) {
    const CELL: f32 = 8.0;
    let (a, b) = (
        p.theme().shade(crate::theme::Rgba::rgb(0x3A, 0x3A, 0x44)),
        p.theme().shade(crate::theme::Rgba::rgb(0x2C, 0x2C, 0x34)),
    );
    p.fill_rect(r, a);
    let cols = (r.w / CELL).ceil() as usize;
    let rows = (r.h / CELL).ceil() as usize;
    for y in 0..rows {
        for x in (y % 2..cols).step_by(2) {
            let c =
                Rect::new(r.x + x as f32 * CELL, r.y + y as f32 * CELL, CELL, CELL).intersect(&r);
            p.fill_rect(c, b);
        }
    }
}

/// Draw `src` into `dst` scaled to `size` with bicubic filtering, for
/// thumbnails made off the UI thread.
pub fn scaled(src: &Pixmap, size: (u32, u32)) -> Option<Pixmap> {
    let (w, h) = (size.0.max(1), size.1.max(1));
    let mut out = Pixmap::new(w, h)?;
    let sx = w as f32 / src.width().max(1) as f32;
    let sy = h as f32 / src.height().max(1) as f32;
    let paint = PixmapPaint {
        quality: FilterQuality::Bicubic,
        ..PixmapPaint::default()
    };
    out.draw_pixmap(
        0,
        0,
        src.as_ref(),
        &paint,
        Transform::from_scale(sx, sy),
        None,
    );
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_without_enlarging() {
        let z = ZoomPan::new(Size::new(4000.0, 2000.0), Size::new(800.0, 600.0));
        assert_eq!(z.zoom(), 0.2);
        let small = ZoomPan::new(Size::new(100.0, 50.0), Size::new(800.0, 600.0));
        assert_eq!(small.zoom(), 1.0);
        // Centred in the view.
        assert_eq!(small.image_rect(), Rect::new(350.0, 275.0, 100.0, 50.0));
    }

    #[test]
    fn zoom_keeps_the_point_under_the_pointer() {
        let mut z = ZoomPan::new(Size::new(1000.0, 1000.0), Size::new(500.0, 500.0));
        let at = Point::new(100.0, 400.0);
        let before = z.to_image(at);
        z.zoom_by(2.0, Some(at));
        let after = z.to_image(at);
        assert!((before.x - after.x).abs() < 0.01 && (before.y - after.y).abs() < 0.01);
        assert!(!z.fit);
        // Panning stops at the image edges.
        z.pan(10_000.0, 0.0);
        assert_eq!(z.image_rect().x, 0.0);
        z.set_fit();
        assert_eq!(z.zoom(), 0.5);
        assert!(!z.can_pan());
    }

    #[test]
    fn mips_halve_and_average() {
        let mut img = Pixmap::new(8, 4).unwrap_or_else(|| panic!("pixmap"));
        img.fill(tiny_skia::Color::from_rgba8(200, 100, 0, 255));
        let mips = mip_chain(&img, 1);
        let sizes: Vec<_> = mips.iter().map(|m| (m.width(), m.height())).collect();
        assert_eq!(sizes, [(4, 2), (2, 1)]);
        assert_eq!(&mips[1].data()[..4], &[200, 100, 0, 255]);
        let thumb = scaled(&img, (4, 2)).unwrap_or_else(|| panic!("thumb"));
        assert_eq!(thumb.width(), 4);
    }
}
