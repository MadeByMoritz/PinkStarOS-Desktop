// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Number fields: a text well for typing a number with two stepper buttons
//! on its right end.

use std::time::Instant;

use orbit_i18n::tr;

use crate::anim::Anim;
use crate::app::Cx;
use crate::event::{Keysym, MouseButton, ScrollDelta};
use crate::geom::{IRect, Point, Rect, Size};
use crate::painter::{Direction, Painter};
use crate::speech::Speech;
use crate::text::caret_x_in;
use crate::theme::{PlasticKind, VisualState};
use crate::widget::{ActionKind, FocusReason, PaintCx, Response, Widget, WidgetEvent};
use crate::widgets::edit::EditBuffer;
use crate::widgets::field::{hover_ring, selection_color, well};

/// Width of the stepper buttons.
const STEPPER_W: f32 = 16.0;
/// Room between the well edge and the text.
const TEXT_PAD: f32 = 6.0;
/// Width asked for when nothing else decides.
const PREFERRED_WIDTH: f32 = 96.0;

/// Range, step and display of a number; the logic of [`SpinBox`].
///
/// Numbers show with a decimal comma as in German, typed numbers may use
/// a comma or a point.
#[derive(Debug, Clone, PartialEq)]
pub struct NumberFormat {
    pub min: f64,
    pub max: f64,
    pub step: f64,
    pub decimals: usize,
    /// Shown after the number, like `" %"` or `" s"`.
    pub suffix: String,
}

impl NumberFormat {
    pub fn new(min: f64, max: f64, step: f64) -> Self {
        let (min, max) = if max >= min { (min, max) } else { (max, min) };
        Self {
            min,
            max,
            step: step.abs(),
            decimals: 0,
            suffix: String::new(),
        }
    }

    /// The value pulled into the range and rounded to the decimals.
    pub fn clamp(&self, v: f64) -> f64 {
        let f = 10f64.powi(self.decimals as i32);
        let v = if v.is_finite() { v } else { self.min };
        ((v * f).round() / f).clamp(self.min, self.max)
    }

    pub fn format(&self, v: f64) -> String {
        let s = format!("{:.*}", self.decimals, self.clamp(v));
        format!("{}{}", s.replace('.', ","), self.suffix)
    }

    /// Reads typed text; `None` when it is no number.
    pub fn parse(&self, text: &str) -> Option<f64> {
        let t = text.trim();
        let t = t.strip_suffix(self.suffix.trim()).unwrap_or(t).trim();
        let t = t.replace(['.', ','], ".");
        let v: f64 = t.parse().ok()?;
        v.is_finite().then(|| self.clamp(v))
    }

    /// `steps` steps up (negative: down) from `v`.
    pub fn stepped(&self, v: f64, steps: f64) -> f64 {
        self.clamp(v + steps * self.step)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stepper {
    Up,
    Down,
}

/// A number field. Up and Down step, Page Up and Page Down step ten times,
/// the wheel steps over the field, typed numbers are taken on Enter or
/// when the focus leaves. Every change reports [`ActionKind::ValueChanged`].
#[derive(Debug, Clone)]
pub struct SpinBox {
    fmt: NumberFormat,
    value: f64,
    buf: EditBuffer,
    hover: Anim,
    pressed: Option<Stepper>,
    caret: Option<Rect>,
    /// The value asked for at construction, before rounding, so that
    /// builder calls setting decimals later do not lose precision.
    asked: f64,
}

impl SpinBox {
    pub fn new(min: f64, max: f64, value: f64) -> Self {
        Self::with_format(NumberFormat::new(min, max, 1.0), value)
    }

    pub fn with_format(fmt: NumberFormat, asked: f64) -> Self {
        let value = fmt.clamp(asked);
        let buf = EditBuffer::new(&fmt.format(value), false);
        Self {
            fmt,
            value,
            buf,
            hover: Anim::new(0.0),
            pressed: None,
            caret: None,
            asked,
        }
    }

    pub fn step(mut self, step: f64) -> Self {
        self.fmt.step = step.abs();
        self
    }

    pub fn decimals(mut self, decimals: usize) -> Self {
        self.fmt.decimals = decimals.min(9);
        self.value = self.fmt.clamp(self.asked);
        self.buf = EditBuffer::new(&self.fmt.format(self.value), false);
        self
    }

    pub fn suffix(mut self, suffix: &str) -> Self {
        self.fmt.suffix = suffix.to_owned();
        self.buf = EditBuffer::new(&self.fmt.format(self.value), false);
        self
    }

    pub fn value(&self) -> f64 {
        self.value
    }

    pub fn format(&self) -> &NumberFormat {
        &self.fmt
    }

    /// Set the value without reporting it.
    pub fn set_value(&mut self, cx: &mut Cx<'_>, value: f64) {
        self.value = self.fmt.clamp(value);
        self.buf.set_text(&self.fmt.format(self.value));
        cx.request_paint();
    }

    fn change(&mut self, cx: &mut Cx<'_>, value: f64) {
        let v = self.fmt.clamp(value);
        let changed = v != self.value;
        self.value = v;
        let shown = self.fmt.format(v);
        if self.buf.text() != shown {
            self.buf.set_text(&shown);
            self.buf.select_all();
        }
        cx.request_paint();
        if changed {
            cx.emit(ActionKind::ValueChanged(v));
        }
    }

    /// Take what was typed; a non-number puts the old value back.
    fn commit(&mut self, cx: &mut Cx<'_>) {
        let v = self.fmt.parse(self.buf.text()).unwrap_or(self.value);
        self.change(cx, v);
    }

    fn steppers(r: Rect) -> (Rect, Rect) {
        let x = r.right() - STEPPER_W;
        let half = (r.h / 2.0).floor();
        (
            Rect::new(x, r.y, STEPPER_W, half),
            Rect::new(x, r.y + half, STEPPER_W, r.h - half),
        )
    }

    fn text_box(r: Rect) -> Rect {
        Rect::new(
            r.x + TEXT_PAD,
            r.y,
            (r.w - 2.0 * TEXT_PAD - STEPPER_W).max(0.0),
            r.h,
        )
    }

    fn typed(&mut self, cx: &mut Cx<'_>, text: &str) -> bool {
        let ok = text
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, ',' | '.' | '-' | '+'));
        if ok {
            self.buf.insert(text);
            cx.request_paint();
        }
        ok
    }
}

impl Widget for SpinBox {
    fn speech(&self) -> Option<Speech> {
        Some(Speech::new("", tr("Zahlenfeld"), self.buf.text()))
    }

    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let h = cx.theme().metrics.control_height;
        let font = cx.theme().fonts.ui;
        let widest = self
            .fmt
            .format(self.fmt.min)
            .len()
            .max(self.fmt.format(self.fmt.max).len());
        let digits = cx.text_width(&"8".repeat(widest), font);
        let w = (digits + 2.0 * TEXT_PAD + STEPPER_W).max(PREFERRED_WIDTH);
        Size::new(w.min(avail.w), h)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let (pal, m) = (&theme.palette, &theme.metrics);
        let font = theme.fonts.ui;
        let r = cx.rect;
        p.sunken(r, m.radius, well(theme, cx.disabled, false));
        hover_ring(p, r, self.hover.value(cx.now), cx.focused);
        let b = Self::text_box(r);
        let top = p.line_top(r, font);
        let lh = font.line_height();
        let text = self.buf.text().to_owned();
        let scale = p.scale();
        let stops = p.text_renderer().caret_stops(&text, font, scale);
        let color = if cx.disabled {
            pal.text_disabled
        } else {
            pal.text
        };
        p.text_at(b.x, top, b, &text, font, color);
        if let (Some((a, z)), true) = (self.buf.selection(), cx.focused) {
            let xa = b.x + caret_x_in(&stops, a);
            let xz = b.x + caret_x_in(&stops, z);
            let sel = Rect::new(xa, top, xz - xa, lh).intersect(&b);
            p.fill_rect(sel, selection_color(theme, true));
            p.text_at(b.x, top, sel, &text, font, pal.selection_text);
        }
        let caret = Rect::new(
            (b.x + caret_x_in(&stops, self.buf.cursor())).round(),
            top,
            1.0,
            lh,
        );
        self.caret = Some(caret);
        if cx.focused && cx.caret_visible && self.buf.selection().is_none() {
            let d = p.dev(caret);
            let w = p.px(1.0).max(1);
            p.fill_dev(IRect::new(d.x, d.y, w, d.h), pal.pink);
        }
        let (up, down) = Self::steppers(r.inflate(-1.0));
        for (rect, which, dir) in [
            (up, Stepper::Up, Direction::Up),
            (down, Stepper::Down, Direction::Down),
        ] {
            let state = VisualState {
                hover: 0.0,
                pressed: self.pressed == Some(which),
                disabled: cx.disabled,
            };
            let look = theme.plastic(PlasticKind::Button, state);
            p.plastic(rect, m.radius - 1.0, &look);
            p.arrow(rect, dir, 3.0, look.text);
        }
        if cx.focused {
            p.focus_ring(r, m.radius);
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        match event {
            WidgetEvent::PointerEnter | WidgetEvent::PointerLeave => {
                let to = if matches!(event, WidgetEvent::PointerEnter) {
                    1.0
                } else {
                    0.0
                };
                if self.hover.set(to, cx.now(), cx.theme().fast()) {
                    cx.animate();
                }
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                ..
            } => {
                let id = cx.id();
                cx.focus(id, FocusReason::Pointer);
                let (up, down) = Self::steppers(cx.rect());
                let hit = if up.contains(pos) {
                    Some(Stepper::Up)
                } else if down.contains(pos) {
                    Some(Stepper::Down)
                } else {
                    None
                };
                match hit {
                    Some(s) => {
                        self.pressed = Some(s);
                        let steps = if s == Stepper::Up { 1.0 } else { -1.0 };
                        let base = self.fmt.parse(self.buf.text()).unwrap_or(self.value);
                        let v = self.fmt.stepped(base, steps);
                        self.change(cx, v);
                        Response::Capture
                    }
                    None => {
                        let font = cx.theme().fonts.ui;
                        let scale = cx.scale();
                        let text = self.buf.text().to_owned();
                        let stops = cx.resources().text.caret_stops(&text, font, scale);
                        let x = pos.x - Self::text_box(cx.rect()).x;
                        self.buf.set_cursor(crate::text::hit_in(&stops, x), false);
                        cx.request_paint();
                        Response::Handled
                    }
                }
            }
            WidgetEvent::Release { .. } => {
                if self.pressed.take().is_some() {
                    cx.request_paint();
                }
                Response::Handled
            }
            WidgetEvent::Scroll { delta, .. } => {
                let dy = match delta {
                    ScrollDelta::Lines { y, .. } => y,
                    ScrollDelta::Pixels { y, .. } => y / 24.0,
                };
                if dy.abs() < 0.5 {
                    return Response::Handled;
                }
                // Wheel up is a negative delta and counts up.
                let v = self.fmt.stepped(self.value, -dy.signum() as f64);
                self.change(cx, v);
                Response::Handled
            }
            WidgetEvent::Key(k) if k.pressed => {
                let steps = match k.keysym {
                    Keysym::UP => Some(1.0),
                    Keysym::DOWN => Some(-1.0),
                    Keysym::PAGE_UP => Some(10.0),
                    Keysym::PAGE_DOWN => Some(-10.0),
                    _ => None,
                };
                if let Some(s) = steps {
                    let base = self.fmt.parse(self.buf.text()).unwrap_or(self.value);
                    let v = self.fmt.stepped(base, s);
                    self.change(cx, v);
                    return Response::Handled;
                }
                let shift = k.mods.shift;
                match k.keysym {
                    Keysym::HOME if !k.mods.ctrl => self.buf.move_home(true, shift),
                    Keysym::END if !k.mods.ctrl => self.buf.move_end(true, shift),
                    Keysym::LEFT => self.buf.move_left(k.mods.ctrl, shift),
                    Keysym::RIGHT => self.buf.move_right(k.mods.ctrl, shift),
                    Keysym::BACKSPACE => {
                        self.buf.backspace(k.mods.ctrl);
                    }
                    Keysym::DELETE => {
                        self.buf.delete(k.mods.ctrl);
                    }
                    Keysym::A if k.mods.ctrl => self.buf.select_all(),
                    Keysym::C if k.mods.ctrl => {
                        let t = self.buf.selected_text().to_owned();
                        if !t.is_empty() {
                            cx.set_clipboard(t);
                        }
                    }
                    Keysym::V if k.mods.ctrl => {
                        if let Some(t) = cx.clipboard() {
                            self.typed(cx, t.trim());
                        }
                    }
                    k2 if k2.is_enter() => {
                        self.commit(cx);
                        // Enter also reaches the dialog's default button.
                        return Response::Ignored;
                    }
                    _ => {
                        let typed = match (&k.text, k.mods.ctrl || k.mods.alt) {
                            (Some(t), false) => self.typed(cx, &t.clone()),
                            _ => false,
                        };
                        if !typed {
                            return Response::Ignored;
                        }
                    }
                }
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::FocusIn(_) => {
                self.buf.select_all();
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::FocusOut => {
                self.commit(cx);
                self.buf.set_cursor(self.buf.text().len(), false);
                Response::Handled
            }
            _ => Response::Ignored,
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        cx.request_paint();
        self.hover.running(now)
    }

    fn ime_cursor(&self) -> Option<Rect> {
        self.caret
    }
}

impl SpinBox {
    /// Position of the up stepper, for tests and accessibility.
    pub fn stepper_centers(r: Rect) -> (Point, Point) {
        let (up, down) = Self::steppers(r);
        (up.center(), down.center())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Modifiers;
    use crate::widgets::testkit::{app_with, click, key, kinds, typed, Clock};

    #[test]
    fn builder_order_keeps_the_value() {
        let s = SpinBox::new(0.0, 1.0, 0.85)
            .step(0.05)
            .decimals(2)
            .suffix(" ×");
        assert_eq!(s.value(), 0.85);
        assert_eq!(s.buf.text(), "0,85 ×");
    }

    #[test]
    fn formats_with_a_decimal_comma_and_parses_both() {
        let mut f = NumberFormat::new(0.0, 100.0, 0.5);
        f.decimals = 1;
        f.suffix = " %".into();
        assert_eq!(f.format(12.25), "12,3 %");
        assert_eq!(f.parse("7,5 %"), Some(7.5));
        assert_eq!(f.parse("7.5"), Some(7.5));
        assert_eq!(f.parse("250"), Some(100.0));
        assert_eq!(f.parse("abc"), None);
        assert_eq!(f.stepped(99.8, 1.0), 100.0);
        assert_eq!(f.stepped(1.0, -4.0), 0.0);
    }

    #[test]
    fn keys_steppers_and_typing_change_the_value() {
        let (mut app, id) = app_with(SpinBox::new(0.0, 10.0, 5.0), Size::new(120.0, 24.0));
        let mut t = Clock::new();
        let r = app.rect(id).unwrap_or_else(|| panic!("rect"));
        let (up, down) = SpinBox::stepper_centers(r);
        click(&mut app, up, t.tick());
        click(&mut app, up, t.tick());
        click(&mut app, down, t.tick());
        assert_eq!(
            kinds(&mut app),
            [
                ActionKind::ValueChanged(6.0),
                ActionKind::ValueChanged(7.0),
                ActionKind::ValueChanged(6.0)
            ]
        );
        key(&mut app, Keysym::PAGE_UP, Modifiers::NONE, t.tick());
        assert_eq!(kinds(&mut app), [ActionKind::ValueChanged(10.0)]);
        // Focus-in selected all, so typing replaces the number.
        key(&mut app, Keysym::A, Modifiers::CTRL, t.tick());
        typed(&mut app, "3x", t.tick());
        key(&mut app, Keysym::RETURN, Modifiers::NONE, t.tick());
        assert_eq!(kinds(&mut app), [ActionKind::ValueChanged(3.0)]);
        let spin = app.widget::<SpinBox>(id).unwrap_or_else(|| panic!("spin"));
        assert_eq!(spin.value(), 3.0);
    }
}
