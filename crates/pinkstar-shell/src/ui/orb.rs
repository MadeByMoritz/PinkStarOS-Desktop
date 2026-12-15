// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The start button: a round, glossy plastic orb with the PinkStar star,
//! a little larger than the bar so it rises over its top edge.

use std::time::Instant;

use pinkstar_kit::geom::{Point, Rect, Size};
use pinkstar_kit::painter::{Fill, Painter};
use pinkstar_kit::theme::Rgba;
use pinkstar_kit::tiny_skia::{PathBuilder, Rect as SkRect};
use pinkstar_kit::widget::{CursorShape, PaintCx, Response, WidgetEvent};
use pinkstar_kit::{ActionKind, Cx, Widget};

use super::common::{Press, Pressed, ORB};

/// Size of the star inside the orb.
const STAR: f32 = 30.0;

#[derive(Debug, Default)]
pub struct StartOrb {
    press: Press,
    /// The start menu is open: the orb stays lit.
    open: bool,
}

impl StartOrb {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_open(&mut self, cx: &mut Cx<'_>, open: bool) {
        if self.open != open {
            self.open = open;
            cx.request_paint();
        }
    }
}

fn circle(c: Point, r: f32) -> Option<pinkstar_kit::tiny_skia::Path> {
    PathBuilder::from_circle(c.x, c.y, r)
}

fn oval(x: f32, y: f32, w: f32, h: f32) -> Option<pinkstar_kit::tiny_skia::Path> {
    PathBuilder::from_oval(SkRect::from_xywh(x, y, w, h)?)
}

/// Paint the orb into the square `r`; `hover` from 0 to 1.
pub fn paint_orb(p: &mut Painter<'_>, r: Rect, hover: f32, pressed: bool, open: bool) {
    let theme = p.theme();
    let pal = &theme.palette;
    let rad = r.w.min(r.h) / 2.0;
    let c = Point::new(r.x + r.w / 2.0, r.y + r.h / 2.0);
    let glow = if open { 1.0_f32.max(hover) } else { hover };
    // Pink halo under the pointer, kept inside the orb's square.
    if glow > 0.0 {
        if let Some(path) = circle(c, rad - 0.5) {
            p.fill_path(
                &path,
                Fill::Solid(pal.pink.with_alpha((110.0 * glow) as u8)),
            );
        }
    }
    let ring = rad - if glow > 0.0 { 1.5 } else { 0.5 };
    if let Some(path) = circle(c, ring) {
        p.fill_path(&path, Fill::Solid(pal.ink));
    }
    // Light rim: a bevel ring, lit from above, tinted pink on hover.
    let rim_top = Rgba::rgb(0x8A, 0x8A, 0x98).mix(pal.pink_light, 0.6 * glow);
    let rim_bottom = Rgba::rgb(0x1A, 0x1A, 0x20).mix(pal.pink_dark, 0.5 * glow);
    if let Some(path) = circle(c, ring - 1.0) {
        p.fill_path(&path, Fill::Vertical(&[(0.0, rim_top), (1.0, rim_bottom)]));
    }
    let body_r = ring - 2.5;
    let body: [(f32, Rgba); 3] = if pressed {
        [
            (0.0, Rgba::rgb(0x08, 0x08, 0x0B)),
            (0.55, Rgba::rgb(0x18, 0x18, 0x1E)),
            (1.0, Rgba::rgb(0x34, 0x34, 0x3E)),
        ]
    } else {
        let lift = 0.12 * hover;
        [
            (0.0, Rgba::rgb(0x52, 0x52, 0x60).mix(pal.white, lift)),
            (0.5, Rgba::rgb(0x1E, 0x1E, 0x25).mix(pal.white, lift * 0.5)),
            (1.0, Rgba::rgb(0x06, 0x06, 0x09)),
        ]
    };
    if let Some(path) = circle(c, body_r) {
        p.fill_path(&path, Fill::Vertical(&body));
    }
    if !pressed {
        // Light bouncing up from the bottom of the sphere.
        let bounce = pal
            .pink
            .mix(pal.white, 0.3)
            .with_alpha((40.0 + 60.0 * glow) as u8);
        if let Some(path) = oval(
            c.x - body_r * 0.62,
            c.y + body_r * 0.28,
            body_r * 1.24,
            body_r * 0.62,
        ) {
            p.fill_path(
                &path,
                Fill::Vertical(&[(0.0, bounce.with_alpha(0)), (1.0, bounce)]),
            );
        }
    } else if let Some(path) = circle(c, body_r) {
        // Pressed: a shadow along the top edge, the orb sinks in.
        p.stroke_path(&path, 1.5, pal.ink.with_alpha(140));
    }
    let shift = if pressed { 1.0 } else { 0.0 };
    let star = Rect::new(
        (c.x - STAR / 2.0).round(),
        (c.y - STAR / 2.0 + shift).round(),
        STAR,
        STAR,
    );
    p.icon(star, "start-here", if pressed { 0.85 } else { 1.0 });
    if !pressed {
        // Glossy highlight over the upper half.
        let sheen_a = (120.0 + 40.0 * hover) as u8;
        if let Some(path) = oval(
            c.x - body_r * 0.78,
            c.y - body_r * 0.94,
            body_r * 1.56,
            body_r * 0.98,
        ) {
            p.fill_path(
                &path,
                Fill::Vertical(&[
                    (0.0, pal.white.with_alpha(sheen_a)),
                    (1.0, pal.white.with_alpha(0)),
                ]),
            );
        }
    }
}

impl Widget for StartOrb {
    fn measure(&mut self, _cx: &mut Cx<'_>, _avail: Size) -> Size {
        Size::new(ORB, ORB)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        paint_orb(
            p,
            cx.rect,
            self.press.hover(cx.now),
            self.press.pressed(),
            self.open,
        );
        if cx.focus_visible {
            p.focus_ring(cx.rect.inflate(-2.0), ORB / 2.0);
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        // Only the round face reacts, not the corners of the square.
        if let WidgetEvent::Press { pos, .. } = &event {
            let r = cx.rect();
            let c = r.center();
            let d = ((pos.x - c.x).powi(2) + (pos.y - c.y).powi(2)).sqrt();
            if d > r.w / 2.0 {
                return Response::Ignored;
            }
        }
        match self.press.event(cx, &event) {
            Pressed::Click(pinkstar_kit::event::MouseButton::Left) => {
                cx.emit(ActionKind::Clicked);
                Response::Handled
            }
            Pressed::Click(_) => Response::Handled,
            Pressed::Handled(r) => r,
            Pressed::No => match event {
                WidgetEvent::Activate => {
                    cx.emit(ActionKind::Clicked);
                    Response::Handled
                }
                _ => Response::Ignored,
            },
        }
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        cx.request_paint();
        self.press.animating(now)
    }

    fn cursor(&self, _pos: Point) -> CursorShape {
        CursorShape::Pointer
    }
}
