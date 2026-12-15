// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The square window onto a photo for the user picture: dragging moves the
//! photo, the wheel and the plus and minus keys zoom.

use std::sync::Arc;

use pinkstar_kit::app::Cx;
use pinkstar_kit::event::{Keysym, MouseButton, ScrollDelta};
use pinkstar_kit::geom::{Point, Rect, Size};
use pinkstar_kit::painter::Painter;
use pinkstar_kit::tiny_skia::Pixmap;
use pinkstar_kit::widget::{CursorShape, PaintCx, Response, Widget, WidgetEvent};

use crate::model::crop::Crop;

/// Zoom step of one wheel notch or key press.
const ZOOM: f64 = 0.9;
/// Share of the cut one arrow key press moves.
const NUDGE: f64 = 0.05;

#[derive(Debug, Clone)]
pub struct CropView {
    picture: Arc<Pixmap>,
    crop: Crop,
    side: f32,
    last: Option<Point>,
}

impl CropView {
    /// `side` is the edge of the view in logical pixels.
    pub fn new(picture: Arc<Pixmap>, side: f32) -> Self {
        let crop = Crop::initial(picture.width(), picture.height());
        Self {
            picture,
            crop,
            side,
            last: None,
        }
    }

    pub fn crop(&self) -> Crop {
        self.crop
    }

    fn view(&self, area: Rect) -> Rect {
        Rect::new(area.x, area.y, self.side, self.side)
    }

    /// Image pixels per view pixel.
    fn ratio(&self) -> f64 {
        self.crop.side / f64::from(self.side.max(1.0))
    }

    fn size(&self) -> (u32, u32) {
        (self.picture.width(), self.picture.height())
    }

    fn pan(&mut self, dx_view: f32, dy_view: f32) -> bool {
        let (w, h) = self.size();
        let r = self.ratio();
        let next = self
            .crop
            .moved(-f64::from(dx_view) * r, -f64::from(dy_view) * r, w, h);
        self.change(next)
    }

    fn zoom(&mut self, factor: f64) -> bool {
        let (w, h) = self.size();
        let next = self.crop.zoomed(factor, w, h);
        self.change(next)
    }

    fn change(&mut self, next: Crop) -> bool {
        // Zooming in and out again lands a rounding error away from where it
        // started; that must not count as a change.
        let same = |a: f64, b: f64| (a - b).abs() < 1e-6;
        if same(next.x, self.crop.x) && same(next.y, self.crop.y) && same(next.side, self.crop.side)
        {
            return false;
        }
        self.crop = next;
        true
    }
}

impl Widget for CropView {
    fn measure(&mut self, _cx: &mut Cx<'_>, _avail: Size) -> Size {
        Size::new(self.side, self.side)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme().clone();
        let (pal, m) = (&theme.palette, &theme.metrics);
        let v = self.view(cx.rect);
        p.sunken(v, m.radius, pal.ink);
        let inner = v.inflate(-2.0);
        let k = (f64::from(inner.w) / self.crop.side) as f32;
        let (w, h) = self.size();
        let img = Rect::new(
            inner.x - self.crop.x as f32 * k,
            inner.y - self.crop.y as f32 * k,
            w as f32 * k,
            h as f32 * k,
        );
        p.push_clip(inner);
        p.image(img, &self.picture, if cx.disabled { 0.5 } else { 1.0 });
        p.pop_clip();
        if cx.focus_visible {
            p.focus_ring(v, m.radius);
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        let changed = match event {
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                ..
            } => {
                self.last = Some(pos);
                return Response::Capture;
            }
            WidgetEvent::PointerMove(pos) => match self.last {
                Some(last) => {
                    self.last = Some(pos);
                    self.pan(pos.x - last.x, pos.y - last.y)
                }
                None => return Response::Handled,
            },
            WidgetEvent::Release { .. } => {
                self.last = None;
                return Response::Handled;
            }
            WidgetEvent::Scroll { delta, .. } => {
                let y = match delta {
                    ScrollDelta::Lines { y, .. } => y,
                    ScrollDelta::Pixels { y, .. } => y / 16.0,
                };
                if y == 0.0 {
                    return Response::Handled;
                }
                // Wheel up zooms in, like in image viewers.
                self.zoom(if y < 0.0 { ZOOM } else { 1.0 / ZOOM })
            }
            WidgetEvent::Key(k) if k.pressed => {
                let step = (self.crop.side * NUDGE / self.ratio()) as f32;
                match k.keysym {
                    Keysym::LEFT => self.pan(step, 0.0),
                    Keysym::RIGHT => self.pan(-step, 0.0),
                    Keysym::UP => self.pan(0.0, step),
                    Keysym::DOWN => self.pan(0.0, -step),
                    _ => match k.text.as_deref() {
                        Some("+") => self.zoom(ZOOM),
                        Some("-") => self.zoom(1.0 / ZOOM),
                        _ => return Response::Ignored,
                    },
                }
            }
            WidgetEvent::FocusIn(_) | WidgetEvent::FocusOut => {
                cx.request_paint();
                return Response::Ignored;
            }
            _ => return Response::Ignored,
        };
        if changed {
            cx.request_paint();
        }
        Response::Handled
    }

    fn focusable(&self) -> bool {
        true
    }

    fn cursor(&self, _pos: Point) -> CursorShape {
        if self.last.is_some() {
            CursorShape::Grabbing
        } else {
            CursorShape::Pointer
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> CropView {
        let pm = Pixmap::new(400, 200).unwrap_or_else(|| panic!("pixmap"));
        CropView::new(Arc::new(pm), 100.0)
    }

    #[test]
    fn starts_with_the_centred_square() {
        let v = view();
        assert_eq!(
            v.crop(),
            Crop {
                x: 100.0,
                y: 0.0,
                side: 200.0
            }
        );
    }

    #[test]
    fn dragging_moves_the_photo_with_the_pointer() {
        let mut v = view();
        // Dragging right shows more of the left part: the cut moves left
        // by the view distance times image pixels per view pixel.
        assert!(v.pan(10.0, 0.0));
        assert_eq!(v.crop().x, 80.0);
        assert!(!v.pan(0.0, 10.0));
    }

    #[test]
    fn zoom_stays_inside_the_photo() {
        let mut v = view();
        assert!(v.zoom(ZOOM));
        assert!(v.crop().side < 200.0);
        assert!(v.zoom(1.0 / ZOOM));
        assert!(!v.zoom(1.0 / ZOOM));
    }
}
