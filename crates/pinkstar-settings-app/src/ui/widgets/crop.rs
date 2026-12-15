// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! A photo with a square frame on it, for cutting the user picture: the
//! frame is dragged to move it and pulled at its corners to resize it; the
//! wheel and the plus and minus keys resize it around its centre.

use std::sync::Arc;

use pinkstar_kit::app::Cx;
use pinkstar_kit::event::{Keysym, MouseButton, ScrollDelta};
use pinkstar_kit::geom::{Point, Rect, Size};
use pinkstar_kit::painter::Painter;
use pinkstar_kit::tiny_skia::Pixmap;
use pinkstar_kit::widget::{CursorShape, PaintCx, Response, Widget, WidgetEvent};

use crate::model::crop::{Corner, Crop};

/// Size step of one wheel notch or key press.
const ZOOM: f64 = 0.9;
/// Share of the frame one arrow key press moves it.
const NUDGE: f64 = 0.05;
/// Edge of a corner handle and how far around it a press still grabs it.
const HANDLE: f32 = 8.0;
const GRAB: f32 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Drag {
    /// Moving the frame; the pointer's offset from its top left corner in
    /// image pixels.
    Move(f64, f64),
    Resize(Corner),
}

#[derive(Debug, Clone)]
pub struct CropView {
    picture: Arc<Pixmap>,
    crop: Crop,
    /// Longest edge of the photo on screen, in logical pixels.
    side: f32,
    drag: Option<Drag>,
}

impl CropView {
    pub fn new(picture: Arc<Pixmap>, side: f32) -> Self {
        let crop = Crop::initial(picture.width(), picture.height());
        Self {
            picture,
            crop,
            side,
            drag: None,
        }
    }

    pub fn crop(&self) -> Crop {
        self.crop
    }

    fn size(&self) -> (u32, u32) {
        (self.picture.width(), self.picture.height())
    }

    /// View pixels per image pixel.
    fn scale(&self) -> f32 {
        let (w, h) = self.size();
        self.side / w.max(h).max(1) as f32
    }

    /// The photo on screen.
    fn photo(&self, area: Rect) -> Rect {
        let (w, h) = self.size();
        let k = self.scale();
        Rect::new(area.x, area.y, w as f32 * k, h as f32 * k)
    }

    /// The frame on screen.
    fn frame(&self, area: Rect) -> Rect {
        let k = self.scale();
        Rect::new(
            area.x + self.crop.x as f32 * k,
            area.y + self.crop.y as f32 * k,
            self.crop.side as f32 * k,
            self.crop.side as f32 * k,
        )
    }

    fn to_image(&self, area: Rect, pos: Point) -> (f64, f64) {
        let k = f64::from(self.scale());
        (f64::from(pos.x - area.x) / k, f64::from(pos.y - area.y) / k)
    }

    fn corner_at(&self, area: Rect, pos: Point) -> Option<Corner> {
        let f = self.frame(area);
        Corner::ALL.into_iter().find(|c| {
            let (x, y) = match c {
                Corner::TopLeft => (f.x, f.y),
                Corner::TopRight => (f.right(), f.y),
                Corner::BottomLeft => (f.x, f.bottom()),
                Corner::BottomRight => (f.right(), f.bottom()),
            };
            (pos.x - x).abs() <= GRAB && (pos.y - y).abs() <= GRAB
        })
    }

    fn change(&mut self, next: Crop) -> bool {
        // Growing and shrinking again lands a rounding error away from
        // where it started; that must not count as a change.
        let same = |a: f64, b: f64| (a - b).abs() < 1e-6;
        if same(next.x, self.crop.x) && same(next.y, self.crop.y) && same(next.side, self.crop.side)
        {
            return false;
        }
        self.crop = next;
        true
    }

    fn nudge(&mut self, dx: f64, dy: f64) -> bool {
        let (w, h) = self.size();
        let step = self.crop.side * NUDGE;
        let next = self.crop.moved(dx * step, dy * step, w, h);
        self.change(next)
    }

    fn zoom(&mut self, factor: f64) -> bool {
        let (w, h) = self.size();
        let next = self.crop.zoomed(factor, w, h);
        self.change(next)
    }

    fn drag_to(&mut self, area: Rect, pos: Point) -> bool {
        let (w, h) = self.size();
        let (ix, iy) = self.to_image(area, pos);
        let next = match self.drag {
            Some(Drag::Move(ox, oy)) => Crop {
                x: ix - ox,
                y: iy - oy,
                ..self.crop
            }
            .clamped(w, h),
            Some(Drag::Resize(corner)) => self.crop.with_corner(corner, ix, iy, w, h),
            None => return false,
        };
        self.change(next)
    }
}

impl Widget for CropView {
    fn measure(&mut self, _cx: &mut Cx<'_>, _avail: Size) -> Size {
        let r = self.photo(Rect::new(0.0, 0.0, 0.0, 0.0));
        Size::new(r.w, r.h)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme().clone();
        let (pal, m) = (&theme.palette, &theme.metrics);
        let photo = self.photo(cx.rect);
        let frame = self.frame(cx.rect);
        p.push_clip(photo);
        p.image(photo, &self.picture, if cx.disabled { 0.5 } else { 1.0 });
        // What falls away is dimmed: four bands around the frame.
        let shade = pal.ink.with_alpha(150);
        p.fill_rect(
            Rect::new(photo.x, photo.y, photo.w, frame.y - photo.y),
            shade,
        );
        p.fill_rect(
            Rect::new(
                photo.x,
                frame.bottom(),
                photo.w,
                photo.bottom() - frame.bottom(),
            ),
            shade,
        );
        p.fill_rect(
            Rect::new(photo.x, frame.y, frame.x - photo.x, frame.h),
            shade,
        );
        p.fill_rect(
            Rect::new(
                frame.right(),
                frame.y,
                photo.right() - frame.right(),
                frame.h,
            ),
            shade,
        );
        p.pop_clip();
        p.outline(frame, 0.0, pal.white);
        p.outline(frame.inflate(1.0), 0.0, pal.pink);
        for (x, y) in [
            (frame.x, frame.y),
            (frame.right(), frame.y),
            (frame.x, frame.bottom()),
            (frame.right(), frame.bottom()),
        ] {
            let h = Rect::new(x - HANDLE / 2.0, y - HANDLE / 2.0, HANDLE, HANDLE);
            p.fill_rect(h.inflate(1.0), pal.pink);
            p.fill_rect(h, pal.white);
        }
        if cx.focus_visible {
            p.focus_ring(photo, m.radius);
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        let area = cx.rect();
        let changed = match event {
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                ..
            } => {
                self.drag = if let Some(corner) = self.corner_at(area, pos) {
                    Some(Drag::Resize(corner))
                } else if self.frame(area).contains(pos) {
                    let (ix, iy) = self.to_image(area, pos);
                    Some(Drag::Move(ix - self.crop.x, iy - self.crop.y))
                } else {
                    None
                };
                return if self.drag.is_some() {
                    Response::Capture
                } else {
                    Response::Handled
                };
            }
            WidgetEvent::PointerMove(pos) => {
                if self.drag.is_none() {
                    return Response::Handled;
                }
                self.drag_to(area, pos)
            }
            WidgetEvent::Release { .. } => {
                self.drag = None;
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
                // Wheel up tightens the cut, like zooming into a picture.
                self.zoom(if y < 0.0 { ZOOM } else { 1.0 / ZOOM })
            }
            WidgetEvent::Key(k) if k.pressed => match k.keysym {
                Keysym::LEFT => self.nudge(-1.0, 0.0),
                Keysym::RIGHT => self.nudge(1.0, 0.0),
                Keysym::UP => self.nudge(0.0, -1.0),
                Keysym::DOWN => self.nudge(0.0, 1.0),
                _ => match k.text.as_deref() {
                    Some("+") => self.zoom(1.0 / ZOOM),
                    Some("-") => self.zoom(ZOOM),
                    _ => return Response::Ignored,
                },
            },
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
        match self.drag {
            Some(Drag::Move(..)) => CursorShape::Grabbing,
            _ => CursorShape::Pointer,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> CropView {
        let pm = Pixmap::new(400, 200).unwrap_or_else(|| panic!("pixmap"));
        CropView::new(Arc::new(pm), 200.0)
    }

    const AREA: Rect = Rect::new(10.0, 20.0, 200.0, 100.0);

    #[test]
    fn starts_with_the_centred_square_on_the_whole_photo() {
        let v = view();
        assert_eq!(
            v.crop(),
            Crop {
                x: 100.0,
                y: 0.0,
                side: 200.0
            }
        );
        assert_eq!(v.photo(AREA), Rect::new(10.0, 20.0, 200.0, 100.0));
        assert_eq!(v.frame(AREA), Rect::new(60.0, 20.0, 100.0, 100.0));
    }

    #[test]
    fn dragging_inside_moves_the_frame_with_the_pointer() {
        let mut v = view();
        // Grabbed 20 image pixels right of the frame's left edge.
        v.drag = Some(Drag::Move(20.0, 50.0));
        // The pointer at view x 40 is image x 60: the frame starts at 40.
        assert!(v.drag_to(AREA, Point::new(40.0, 45.0)));
        assert_eq!(v.crop().x, 40.0);
        assert_eq!(v.crop().y, 0.0);
    }

    #[test]
    fn corners_are_grabbed_and_resize() {
        let mut v = view();
        assert_eq!(
            v.corner_at(AREA, Point::new(62.0, 22.0)),
            Some(Corner::TopLeft)
        );
        assert_eq!(
            v.corner_at(AREA, Point::new(158.0, 118.0)),
            Some(Corner::BottomRight)
        );
        assert_eq!(v.corner_at(AREA, Point::new(110.0, 70.0)), None);
        v.drag = Some(Drag::Resize(Corner::BottomRight));
        // View (110, 70) is image (200, 100): half the side from (100, 0).
        assert!(v.drag_to(AREA, Point::new(110.0, 70.0)));
        assert_eq!(v.crop().side, 100.0);
        assert_eq!((v.crop().x, v.crop().y), (100.0, 0.0));
    }

    #[test]
    fn keys_resize_within_the_photo() {
        let mut v = view();
        assert!(v.zoom(ZOOM));
        assert!(v.crop().side < 200.0);
        assert!(v.zoom(1.0 / ZOOM));
        assert!(!v.zoom(1.0 / ZOOM));
        assert!(v.nudge(-1.0, 0.0));
        assert_eq!(v.crop().x, 90.0);
    }
}
