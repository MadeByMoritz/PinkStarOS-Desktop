// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Colour fields: a button showing a colour that drops down a palette with
//! a hex entry.

use std::time::Instant;

use crate::app::{Cx, Placement};
use crate::event::{Keysym, MouseButton};
use crate::geom::{Point, Rect, Size};
use crate::painter::{Align, Direction, Fill, Painter};
use crate::theme::{parse_color, PlasticKind, Rgba};
use crate::widget::{ActionKind, PaintCx, Response, Widget, WidgetEvent, WidgetId};
use crate::widgets::{Click, Clickable};

const SWATCH: f32 = 20.0;
const COLUMNS: usize = 8;
const PALETTE_PAD: f32 = 8.0;
const HEX_H: f32 = 24.0;
const ARROW_W: f32 = 20.0;

/// The colours offered in the palette: the PinkStar pinks first, then a
/// grey ramp and the common hues in a light and a dark tone.
pub const PALETTE: [Rgba; 40] = {
    const fn c(v: u32) -> Rgba {
        Rgba::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }
    [
        c(0xFF3D81),
        c(0xFFC4D3),
        c(0xC13A5C),
        c(0x6E1430),
        c(0xFF8FB3),
        c(0xE0457B),
        c(0x9C2A55),
        c(0x3D0B1E),
        c(0xFFFFFF),
        c(0xD6D6DE),
        c(0xA8A8B4),
        c(0x7A7A88),
        c(0x52525E),
        c(0x34343D),
        c(0x1C1C22),
        c(0x000000),
        c(0xFF6B6B),
        c(0xFFA94D),
        c(0xFFD43B),
        c(0x8CE99A),
        c(0x3BC9DB),
        c(0x4DABF7),
        c(0x9775FA),
        c(0xF783AC),
        c(0xC92A2A),
        c(0xD9480F),
        c(0xE67700),
        c(0x2B8A3E),
        c(0x0B7285),
        c(0x1864AB),
        c(0x5F3DC4),
        c(0xA61E4D),
        c(0x7D4E24),
        c(0xA47148),
        c(0xD8B48A),
        c(0x556B2F),
        c(0x2F4F4F),
        c(0x203A60),
        c(0x4B2C5E),
        c(0x5C2C3B),
    ]
};

/// `#rrggbb` of an opaque colour.
pub fn hex(c: Rgba) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
}

/// A colour chosen in the palette, sent to the field that opened it.
struct Chosen(Rgba);

/// Drop down of a [`ColorField`]: a swatch grid and a hex line.
struct Palette {
    current: Rgba,
    /// Swatch under the keyboard.
    cursor: usize,
    hover: Option<usize>,
    /// Hex digits typed so far, without `#`.
    typed: Option<String>,
}

impl Palette {
    fn swatch(r: Rect, i: usize) -> Rect {
        Rect::new(
            r.x + PALETTE_PAD + (i % COLUMNS) as f32 * (SWATCH + 4.0),
            r.y + PALETTE_PAD + (i / COLUMNS) as f32 * (SWATCH + 4.0),
            SWATCH,
            SWATCH,
        )
    }

    fn rows() -> usize {
        PALETTE.len().div_ceil(COLUMNS)
    }

    fn pick(&self, cx: &mut Cx<'_>, c: Rgba) {
        if let Some(owner) = cx.popup_owner() {
            cx.send(owner, Box::new(Chosen(c)));
        }
        let id = cx.id();
        cx.close_popup(id);
    }

    fn at(r: Rect, pos: Point) -> Option<usize> {
        (0..PALETTE.len()).find(|&i| Self::swatch(r, i).inflate(2.0).contains(pos))
    }
}

impl Widget for Palette {
    fn measure(&mut self, _cx: &mut Cx<'_>, _avail: Size) -> Size {
        let w = 2.0 * PALETTE_PAD + COLUMNS as f32 * (SWATCH + 4.0) - 4.0;
        let h = 2.0 * PALETTE_PAD + Self::rows() as f32 * (SWATCH + 4.0) + HEX_H;
        Size::new(w, h)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let (pal, m, f) = (&theme.palette, &theme.metrics, &theme.fonts);
        let r = cx.rect;
        p.raised(r, pal.window);
        for (i, &c) in PALETTE.iter().enumerate() {
            let s = Self::swatch(r, i);
            p.round_rect(s, m.radius - 1.0, Fill::Solid(pal.outline));
            p.round_rect(s.inflate(-1.0), m.radius - 2.0, Fill::Solid(c));
            if c == self.current {
                p.outline(s.inflate(2.0), m.radius + 1.0, pal.white);
            } else if self.hover == Some(i) || (self.cursor == i && self.typed.is_none()) {
                p.outline(s.inflate(2.0), m.radius + 1.0, pal.pink.with_alpha(200));
            }
        }
        let line = Rect::new(
            r.x + PALETTE_PAD,
            r.bottom() - PALETTE_PAD - HEX_H + 4.0,
            r.w - 2.0 * PALETTE_PAD,
            HEX_H - 4.0,
        );
        let (text, color) = match &self.typed {
            Some(t) => (format!("#{t}"), pal.text),
            None => (hex(self.current), pal.text_dim),
        };
        p.sunken(line, m.radius, pal.field);
        let sw = Rect::new(line.x + 3.0, line.y + 3.0, line.h - 6.0, line.h - 6.0);
        let preview = self
            .typed
            .as_deref()
            .and_then(|t| parse_color(&format!("#{t}")))
            .unwrap_or(self.current);
        p.round_rect(sw, 2.0, Fill::Solid(preview));
        let tr = Rect::new(sw.right() + 6.0, line.y, line.w - sw.w - 12.0, line.h);
        p.text(tr, &text, f.mono, color, Align::Start);
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        match event {
            WidgetEvent::PointerMove(pos) => {
                let h = Self::at(cx.rect(), pos);
                if h != self.hover {
                    self.hover = h;
                    cx.request_paint();
                }
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                ..
            } => {
                if let Some(i) = Self::at(cx.rect(), pos) {
                    self.pick(cx, PALETTE[i]);
                }
                Response::Handled
            }
            WidgetEvent::Key(k) if k.pressed => {
                let n = PALETTE.len();
                let moved = match k.keysym {
                    Keysym::LEFT => Some((self.cursor + n - 1) % n),
                    Keysym::RIGHT => Some((self.cursor + 1) % n),
                    Keysym::UP => Some((self.cursor + n - COLUMNS) % n),
                    Keysym::DOWN => Some((self.cursor + COLUMNS) % n),
                    _ => None,
                };
                if let Some(c) = moved {
                    self.cursor = c;
                    self.typed = None;
                    cx.request_paint();
                    return Response::Handled;
                }
                if k.keysym.is_enter() {
                    let typed = self
                        .typed
                        .as_deref()
                        .and_then(|t| parse_color(&format!("#{t}")));
                    let c = match (&self.typed, typed) {
                        (Some(_), Some(c)) => c,
                        (Some(_), None) => return Response::Handled,
                        (None, _) => PALETTE[self.cursor],
                    };
                    self.pick(cx, c);
                    return Response::Handled;
                }
                if k.keysym == Keysym::BACKSPACE {
                    if let Some(t) = &mut self.typed {
                        t.pop();
                    }
                    cx.request_paint();
                    return Response::Handled;
                }
                let digit = k
                    .text
                    .as_deref()
                    .and_then(|t| t.chars().next())
                    .filter(char::is_ascii_hexdigit);
                if let Some(d) = digit {
                    let t = self.typed.get_or_insert_with(String::new);
                    if t.len() < 6 {
                        t.push(d.to_ascii_lowercase());
                    }
                    cx.request_paint();
                    return Response::Handled;
                }
                if k.text.as_deref() == Some("#") {
                    self.typed = Some(String::new());
                    cx.request_paint();
                    return Response::Handled;
                }
                Response::Ignored
            }
            _ => Response::Ignored,
        }
    }
}

/// A button showing a colour and its hex code. It drops down a palette:
/// click or arrows and Enter take a swatch, typing hex digits and Enter
/// takes any colour. A change reports [`ActionKind::TextChanged`] with
/// `#rrggbb`.
#[derive(Debug, Clone)]
pub struct ColorField {
    color: Rgba,
    click: Clickable,
    popup: Option<WidgetId>,
}

impl ColorField {
    pub fn new(color: Rgba) -> Self {
        Self {
            color,
            click: Clickable::default(),
            popup: None,
        }
    }

    pub fn color(&self) -> Rgba {
        self.color
    }

    pub fn set_color(&mut self, cx: &mut Cx<'_>, color: Rgba) {
        self.color = color.with_alpha(255);
        cx.request_paint();
    }

    fn open(&mut self, cx: &mut Cx<'_>) {
        if self.popup.is_some() {
            return;
        }
        let cursor = PALETTE.iter().position(|&c| c == self.color).unwrap_or(0);
        let palette = Palette {
            current: self.color,
            cursor,
            hover: None,
            typed: None,
        };
        let r = cx.rect();
        self.popup = Some(cx.open_popup(Box::new(palette), Placement::Below(r)));
        cx.request_paint();
    }
}

impl Widget for ColorField {
    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let m = cx.theme().metrics.clone();
        let mono = cx.theme().fonts.mono;
        let w = SWATCH + m.spacing + cx.text_width("#ffffff", mono) + ARROW_W + 2.0 * m.spacing;
        Size::new(w.min(avail.w).ceil(), m.control_height)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let (pal, m) = (&theme.palette, &theme.metrics);
        let r = cx.rect;
        let mut state = self.click.visual(cx.now, cx.disabled);
        state.pressed |= self.popup.is_some();
        let look = theme.plastic(PlasticKind::Button, state);
        p.plastic(r, m.radius, &look);
        let sw = Rect::new(r.x + m.spacing, r.y + 4.0, SWATCH, r.h - 8.0);
        p.round_rect(sw, 2.0, Fill::Solid(pal.outline));
        p.round_rect(sw.inflate(-1.0), 1.0, Fill::Solid(self.color));
        let tr = Rect::new(
            sw.right() + m.spacing,
            r.y,
            r.w - sw.w - ARROW_W - 2.0 * m.spacing,
            r.h,
        );
        p.text_shadowed(
            tr,
            &hex(self.color),
            theme.fonts.mono,
            look.text,
            look.text_shadow,
            Align::Start,
        );
        let ar = Rect::new(r.right() - ARROW_W, r.y, ARROW_W, r.h);
        p.arrow(ar, Direction::Down, 4.0, look.text);
        if cx.focus_visible {
            p.focus_ring(r, m.radius);
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        match event {
            WidgetEvent::Press {
                button: MouseButton::Left,
                ..
            } => {
                self.open(cx);
                Response::Handled
            }
            WidgetEvent::Key(k) if k.pressed && k.keysym == Keysym::DOWN && k.mods.alt => {
                self.open(cx);
                Response::Handled
            }
            WidgetEvent::Message(msg) => {
                if let Some(Chosen(c)) = msg.downcast_ref::<Chosen>() {
                    let c = c.with_alpha(255);
                    if c != self.color {
                        self.color = c;
                        cx.emit(ActionKind::TextChanged(hex(c)));
                    }
                    cx.request_paint();
                }
                Response::Handled
            }
            WidgetEvent::PopupClosed(id) => {
                if self.popup == Some(id) {
                    self.popup = None;
                    cx.request_paint();
                }
                Response::Handled
            }
            other => match self.click.event(cx, &other) {
                Click::Activated => {
                    self.open(cx);
                    Response::Handled
                }
                Click::Handled(r) => r,
                Click::Ignored => Response::Ignored,
            },
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        self.click.animate(cx, now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Modifiers;
    use crate::widgets::testkit::{app_with, click, key, kinds, typed, Clock};

    #[test]
    fn palette_and_hex_entry_choose_colours() {
        let (mut app, id) = app_with(ColorField::new(PALETTE[0]), Size::new(400.0, 300.0));
        let mut t = Clock::new();
        let r = app.rect(id).unwrap_or_else(|| panic!("rect"));
        click(&mut app, r.center(), t.tick());
        assert_eq!(app.popup_count(), 1);
        key(&mut app, Keysym::RIGHT, Modifiers::NONE, t.tick());
        key(&mut app, Keysym::RETURN, Modifiers::NONE, t.tick());
        assert_eq!(app.popup_count(), 0);
        click(&mut app, r.center(), t.tick());
        typed(&mut app, "#12ab9z0", t.tick());
        key(&mut app, Keysym::RETURN, Modifiers::NONE, t.tick());
        assert_eq!(
            kinds(&mut app),
            [
                ActionKind::TextChanged(hex(PALETTE[1])),
                ActionKind::TextChanged("#12ab90".into())
            ]
        );
    }
}
