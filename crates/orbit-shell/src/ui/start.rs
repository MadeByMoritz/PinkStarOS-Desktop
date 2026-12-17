// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The start menu surface: user header, programs on the left, places on
//! the right, the power row at the bottom. The menu only draws; the
//! controller owns the model and rebuilds the rows when it changes.

use std::time::{Duration, Instant};

use orbit_kit::anim::Anim;
use orbit_kit::event::{KeyEvent, Keysym};
use orbit_kit::geom::{IRect, Rect, Size};
use orbit_kit::painter::{Align, Fill, Painter};
use orbit_kit::theme::Rgba;
use orbit_kit::widget::{PaintCx, Response, WidgetEvent};
use orbit_kit::{ActionKind, Cx, Widget};

use super::common::{draw_icon, IconRef};

pub const MENU_WIDTH: f32 = 600.0;
pub const MENU_HEIGHT: f32 = 580.0;
pub const HEADER_H: f32 = 72.0;
pub const FOOTER_H: f32 = 48.0;
pub const RIGHT_W: f32 = 220.0;
/// Room for the shadow around the menu.
pub const MENU_MARGIN: f32 = 8.0;
/// How far the menu rises while it opens.
const RISE: f32 = 24.0;

/// Keys the menu reports to the controller as `Menu` commands.
fn nav_command(k: &KeyEvent) -> Option<&'static str> {
    Some(match k.keysym {
        Keysym::UP => "nav:up",
        Keysym::DOWN => "nav:down",
        Keysym::LEFT => "nav:left",
        Keysym::RIGHT => "nav:right",
        Keysym::HOME => "nav:home",
        Keysym::END => "nav:end",
        Keysym::PAGE_UP => "nav:home",
        Keysym::PAGE_DOWN => "nav:end",
        Keysym::TAB if k.mods.shift => "nav:prev",
        Keysym::TAB => "nav:next",
        Keysym::ISO_LEFT_TAB => "nav:prev",
        Keysym::ESCAPE => "escape:",
        Keysym::MENU => "context:",
        Keysym::F10 if k.mods.shift => "context:",
        k if k.is_enter() => "enter:",
        _ => return None,
    })
}

/// Root of the start menu surface. Children: header, left column, right
/// column, footer.
#[derive(Debug)]
pub struct StartMenu {
    query: String,
    open: Anim,
}

impl Default for StartMenu {
    fn default() -> Self {
        Self::new()
    }
}

impl StartMenu {
    pub fn new() -> Self {
        Self {
            query: String::new(),
            open: Anim::new(1.0),
        }
    }

    pub fn set_query(&mut self, query: &str) {
        query.clone_into(&mut self.query);
    }

    /// Start the opening animation (instant when animations are off).
    pub fn opening(&mut self, cx: &mut Cx<'_>) {
        self.open.jump(0.0);
        let d = cx
            .theme()
            .animation
            .enabled
            .then_some(Duration::from_millis(160));
        match d {
            Some(d) => {
                if self.open.set(1.0, cx.now(), d) {
                    cx.animate();
                }
            }
            None => self.open.jump(1.0),
        }
        cx.request_layout();
        cx.request_paint();
    }

    pub fn is_opening(&self, now: Instant) -> bool {
        self.open.running(now)
    }

    fn face(&self, rect: Rect, now: Instant) -> Rect {
        let rise = (1.0 - self.open.value(now)) * RISE;
        Rect::new(
            rect.x + MENU_MARGIN,
            rect.y + MENU_MARGIN + rise.round(),
            rect.w - 2.0 * MENU_MARGIN,
            rect.h - 2.0 * MENU_MARGIN,
        )
    }
}

impl Widget for StartMenu {
    fn measure(&mut self, _cx: &mut Cx<'_>, _avail: Size) -> Size {
        Size::new(
            MENU_WIDTH + 2.0 * MENU_MARGIN,
            MENU_HEIGHT + 2.0 * MENU_MARGIN,
        )
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        let f = self.face(rect, cx.now());
        cx.set_clip(Some(rect));
        let kids = cx.children();
        let [header, left, right, footer] = kids[..] else {
            return;
        };
        cx.place(header, Rect::new(f.x, f.y, f.w, HEADER_H));
        let body_y = f.y + HEADER_H;
        let body_h = f.h - HEADER_H - FOOTER_H;
        cx.place(
            left,
            Rect::new(f.x + 6.0, body_y + 6.0, f.w - RIGHT_W - 12.0, body_h - 12.0),
        );
        cx.place(
            right,
            Rect::new(
                f.right() - RIGHT_W + 6.0,
                body_y + 6.0,
                RIGHT_W - 12.0,
                body_h - 12.0,
            ),
        );
        cx.place(footer, Rect::new(f.x, f.bottom() - FOOTER_H, f.w, FOOTER_H));
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let pal = &theme.palette;
        let f = self.face(cx.rect, cx.now);
        let rad = theme.metrics.radius_large;
        p.shadow(f, rad);
        p.round_rect(f, rad, Fill::Solid(pal.ink));
        let inner = f.inflate(-1.0);
        p.round_rect(
            inner,
            rad - 1.0,
            Fill::Vertical(&[
                (0.0, theme.shade(Rgba::rgb(0x26, 0x26, 0x2E))),
                (1.0, theme.shade(Rgba::rgb(0x1C, 0x1C, 0x22))),
            ]),
        );
        // The right column sits on a darker panel, split by an etched line.
        let body_y = f.y + HEADER_H;
        let body_h = f.h - HEADER_H - FOOTER_H;
        let rc = Rect::new(f.right() - RIGHT_W, body_y, RIGHT_W - 1.0, body_h);
        p.fill_rect(rc, theme.shade(Rgba::rgb(0x16, 0x16, 0x1B)));
        p.etched_v(rc.x - 1.0, body_y, body_h);
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        let WidgetEvent::Key(k) = event else {
            return Response::Ignored;
        };
        if !k.pressed {
            return Response::Ignored;
        }
        if let Some(cmd) = nav_command(&k) {
            cx.emit(ActionKind::Menu(cmd.to_owned()));
            return Response::Handled;
        }
        if k.keysym == Keysym::BACKSPACE {
            let mut q = self.query.clone();
            if k.mods.ctrl {
                q.clear();
            } else {
                q.pop();
            }
            if q != self.query {
                self.query = q.clone();
                cx.emit(ActionKind::TextChanged(q));
            }
            return Response::Handled;
        }
        if k.mods.ctrl || k.mods.alt || k.mods.logo {
            return Response::Ignored;
        }
        match k.text.as_deref() {
            Some(t) if !t.is_empty() && t.chars().all(|c| !c.is_control()) => {
                self.query.push_str(t);
                cx.emit(ActionKind::TextChanged(self.query.clone()));
                Response::Handled
            }
            _ => Response::Ignored,
        }
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        cx.request_layout();
        cx.request_paint();
        self.open.running(now)
    }
}

/// Header with the profile picture and the name of the user.
#[derive(Debug)]
pub struct UserHeader {
    avatar: IconRef,
    name: String,
    detail: String,
}

impl UserHeader {
    pub fn new(avatar: IconRef, name: &str, detail: &str) -> Self {
        Self {
            avatar,
            name: name.to_owned(),
            detail: detail.to_owned(),
        }
    }
}

impl Widget for UserHeader {
    fn measure(&mut self, _cx: &mut Cx<'_>, avail: Size) -> Size {
        Size::new(avail.w, HEADER_H)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let pal = &theme.palette;
        let r = cx.rect;
        let rad = theme.metrics.radius_large;
        // Night red to ink, like a lit title bar, with the pink accent line.
        let stops = [
            (0.0, theme.shade(Rgba::rgb(0x5A, 0x14, 0x30))),
            (0.55, theme.shade(Rgba::rgb(0x3A, 0x08, 0x18))),
            (1.0, theme.shade(Rgba::rgb(0x14, 0x06, 0x0C))),
        ];
        let face = Rect::new(r.x + 1.0, r.y + 1.0, r.w - 2.0, r.h - 1.0);
        if let Some(path) =
            orbit_kit::painter::rounded_top_rect(face.x, face.y, face.w, face.h, rad - 1.0)
        {
            p.fill_path(&path, Fill::Vertical(&stops));
        }
        let d = p.dev(face);
        let h = p.hair();
        let c = p.px(rad);
        p.fill_dev(
            IRect::new(d.x + c, d.y, d.w - 2 * c, h),
            pal.white.with_alpha(90),
        );
        p.fill_dev_gradient(
            IRect::new(d.x, d.y + h, d.w, d.h / 2),
            &[
                (0.0, pal.white.with_alpha(30)),
                (1.0, pal.white.with_alpha(0)),
            ],
        );
        let line = p.px(theme.metrics.accent_line);
        p.fill_dev(IRect::new(d.x, d.bottom() - line, d.w, line), pal.pink);
        // Avatar in a light frame.
        let a = Rect::new(r.x + 14.0, r.y + 11.0, 48.0, 48.0);
        p.round_rect(a.inflate(2.0), 6.0, Fill::Solid(pal.ink));
        p.round_rect(
            a.inflate(1.0),
            5.0,
            Fill::Vertical(&[(0.0, pal.white), (1.0, Rgba::rgb(0x9A, 0x9A, 0xA8))]),
        );
        draw_icon(p, a, &self.avatar, 1.0);
        let tx = a.right() + 14.0;
        let tw = r.right() - tx - 12.0;
        p.text_shadowed(
            Rect::new(tx, r.y + 14.0, tw, 24.0),
            &self.name,
            theme.fonts.heading,
            pal.white,
            Some(pal.ink),
            Align::Start,
        );
        p.text(
            Rect::new(tx, r.y + 38.0, tw, 18.0),
            &self.detail,
            theme.fonts.small,
            pal.pink_light,
            Align::Start,
        );
    }
}

/// Bottom bar of the menu: the chrome gradient under the power buttons.
#[derive(Debug, Default)]
pub struct Footer;

impl Widget for Footer {
    fn measure(&mut self, _cx: &mut Cx<'_>, avail: Size) -> Size {
        Size::new(avail.w, FOOTER_H)
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        // Buttons right aligned with 8 px gaps.
        let kids = cx.children();
        let mut x = rect.right() - 8.0;
        for &k in kids.iter().rev() {
            let s = cx.measure(k, Size::new(f32::INFINITY, 32.0));
            x -= s.w;
            cx.place(k, Rect::new(x, rect.y + 8.0, s.w, 32.0));
            x -= 4.0;
        }
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let pal = &theme.palette;
        let r = cx.rect;
        let rad = theme.metrics.radius_large - 1.0;
        let face = Rect::new(r.x + 1.0, r.y, r.w - 2.0, r.h - 1.0);
        let stops = [
            (0.0, theme.shade(Rgba::rgb(0x34, 0x34, 0x3E))),
            (1.0, theme.shade(Rgba::rgb(0x14, 0x14, 0x19))),
        ];
        let mut pb = orbit_kit::tiny_skia::PathBuilder::new();
        let (x, y, w, h) = (face.x, face.y, face.w, face.h);
        pb.move_to(x, y);
        pb.line_to(x + w, y);
        pb.line_to(x + w, y + h - rad);
        pb.quad_to(x + w, y + h, x + w - rad, y + h);
        pb.line_to(x + rad, y + h);
        pb.quad_to(x, y + h, x, y + h - rad);
        pb.close();
        if let Some(path) = pb.finish() {
            p.fill_path(&path, Fill::Vertical(&stops));
        }
        let d = p.dev(face);
        let hl = p.hair();
        p.fill_dev(IRect::new(d.x, d.y, d.w, hl), pal.ink);
        p.fill_dev(IRect::new(d.x, d.y + hl, d.w, hl), pal.white.with_alpha(50));
    }
}
