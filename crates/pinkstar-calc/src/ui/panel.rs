// SPDX-License-Identifier: LicenseRef-MOL-1.0
use super::model::{separator, Action, Display, View};
use pinkstar_calc::{programmer::format_int, Base, WordWidth};
use pinkstar_i18n::tr;
use pinkstar_kit::{
    event::{KeyEvent, Keysym, MouseButton, ScrollDelta},
    geom::{Insets, Point, Rect, Size},
    painter::{Align, Painter},
    text::FontSpec,
    theme::{PlasticKind, Rgba, VisualState},
    widget::{PaintCx, Response},
    Cx, Widget, WidgetEvent,
};
use std::sync::mpsc::Sender;

fn key(k: &KeyEvent) -> Option<Action> {
    if !k.pressed || k.mods.logo {
        return None;
    }
    if k.mods.ctrl {
        return Some(match k.keysym.letter()? {
            '1' => Action::View(View::Standard),
            '2' => Action::View(View::Science),
            '3' => Action::View(View::Code),
            'c' => Action::Copy,
            'h' => Action::History,
            'r' => Action::Recall,
            's' => Action::Store,
            'm' => Action::Add,
            'l' => Action::Forget,
            'd' => Action::Sub,
            'a' => Action::Angle,
            'u' => Action::Sign,
            _ => return None,
        });
    }
    if k.mods.alt {
        return None;
    }
    Some(match k.keysym {
        Keysym::RETURN | Keysym::KP_ENTER | Keysym(61) => Action::Equal,
        Keysym::ESCAPE | Keysym::DELETE => Action::Clear,
        Keysym::BACKSPACE => Action::Back,
        Keysym(0xffae | 0xffac) => Action::Type(separator().to_string()),
        Keysym(n @ 0xffb0..=0xffb9) => Action::Type((n - 0xffb0).to_string()),
        Keysym(n @ 0xffaa..=0xffaf) => Action::Type(((n - 0xff80) as u8 as char).to_string()),
        _ => Action::Type(
            k.text
                .as_ref()
                .filter(|s| !s.chars().any(char::is_control))?
                .clone(),
        ),
    })
}

pub struct Panel {
    pub display: Display,
    send: Sender<Action>,
    hits: Vec<(Rect, Action)>,
    hover: Option<Point>,
    offset: usize,
    cursor: Option<usize>,
}

fn fit(p: &mut Painter<'_>, r: Rect, s: &str, mut font: FontSpec, color: Rgba, align: Align) {
    if s.is_empty() || r.is_empty() {
        return;
    }
    let width = p.measure(s, font);
    font.size *= ((r.w - 2.) / width.max(1.))
        .min(1.)
        .min(r.h / (font.size * 1.25))
        .max(0.01);
    p.push_clip(r);
    p.text(r, s, font, color, align);
    p.pop_clip();
}

impl Panel {
    pub fn new(display: Display, send: Sender<Action>) -> Self {
        Self {
            display,
            send,
            hits: vec![],
            hover: None,
            offset: 0,
            cursor: None,
        }
    }
    fn row(&mut self, p: &mut Painter<'_>, area: Rect, items: Vec<(String, Action, bool)>) {
        let t = p.theme();
        let m = &t.metrics;
        let weights = |a: &Action| if *a == Action::Sign { 2.5 } else { 1. };
        let w = area.w / items.iter().map(|(_, a, _)| weights(a)).sum::<f32>();
        let mut x = area.x;
        for (s, a, active) in items {
            let r = Rect::new(x, area.y, w * weights(&a), area.h).inflate(-m.spacing_small / 2.);
            x += w * weights(&a);
            let hover = self.hover.is_some_and(|pt| r.contains(pt));
            let look = t.plastic(
                PlasticKind::Button,
                VisualState {
                    hover: if hover { 1. } else { 0. },
                    pressed: active,
                    disabled: false,
                },
            );
            p.plastic(r, m.radius.min(r.h / 4.), &look);
            if active || a == Action::Equal {
                p.outline_inset(r, m.radius.min(r.h / 4.), 1, t.palette.pink)
            }
            if let Action::Base(base) = &a {
                if let Some((label, value)) = s.split_once(' ') {
                    let header = r.h.min(m.control_height) / 1.5;
                    fit(
                        p,
                        Rect::new(r.x, r.y, r.w, header),
                        label,
                        t.fonts.ui_bold,
                        if active {
                            t.palette.pink_light
                        } else {
                            t.palette.text
                        },
                        Align::Center,
                    );
                    // The programmer formatter emits ASCII digits and an optional minus.
                    let columns = if *base == Base::Bin { 16 } else { 12 };
                    let lines = value.len().div_ceil(columns).max(1);
                    let height = (r.h - header) / lines as f32;
                    for i in 0..lines {
                        let end = value.len() - columns * i;
                        let part = &value[end.saturating_sub(columns)..end];
                        fit(
                            p,
                            Rect::new(
                                r.x + m.grid,
                                r.y + header + (lines - 1 - i) as f32 * height,
                                r.w - 2. * m.grid,
                                height,
                            ),
                            part,
                            t.fonts.mono,
                            t.palette.text,
                            Align::End,
                        );
                    }
                }
                self.hits.push((r, a));
                continue;
            }
            let font = if s.as_bytes().iter().all(u8::is_ascii_digit) {
                FontSpec {
                    size: t.fonts.heading.size,
                    ..t.fonts.mono
                }
            } else {
                t.fonts.ui
            };
            fit(
                p,
                r.inflate(-m.grid / 2.),
                &s,
                font,
                if active {
                    t.palette.pink_light
                } else {
                    t.palette.text
                },
                Align::Center,
            );
            self.hits.push((r, a));
        }
    }
    fn history(&mut self, p: &mut Painter<'_>, r: Rect) {
        let t = p.theme();
        let h = t.metrics.control_height;
        p.sunken(r, t.metrics.radius, t.palette.field);
        let entries = &self.display.entries;
        if entries.is_empty() {
            fit(
                p,
                r,
                tr("Verlauf ist leer"),
                t.fonts.small,
                t.palette.text_dim,
                Align::Center,
            )
        }
        for (i, (idx, (input, value))) in entries
            .iter()
            .enumerate()
            .rev()
            .skip(self.offset)
            .take((r.h / (2. * h)) as usize)
            .enumerate()
        {
            let row = Rect::new(r.x, r.y + i as f32 * 2. * h, r.w, 2. * h)
                .inflate(-t.metrics.spacing_small);
            let mid = row.h / 2.;

            fit(
                p,
                Rect::new(row.x, row.y, row.w, mid),
                &input[input.char_indices().rev().nth(31).map_or(0, |(i, _)| i)..],
                t.fonts.small,
                t.palette.text_dim,
                Align::End,
            );
            fit(
                p,
                Rect::new(row.x, row.y + mid, row.w, mid),
                value,
                t.fonts.mono,
                t.palette.text,
                Align::End,
            );
            self.hits.push((row, Action::Pick(idx)));
        }
    }
    fn draw_keys(&mut self, p: &mut Painter<'_>, area: Rect) {
        let view = self.display.state.view;
        let int = self.display.int;
        let width = int.width.bits();
        let rows = match view {
            View::Standard => 7,
            View::Science => 10,
            View::Code => 11 + width.div_ceil(16),
        };
        let h = area.h / rows as f32;
        let mut y = area.y;
        let mut next = || {
            let r = Rect::new(area.x, y, area.w, h);
            y += h;
            r
        };
        self.row(
            p,
            next(),
            vec![
                ("MC".into(), Action::Forget, false),
                ("MR".into(), Action::Recall, self.display.memory),
                ("M+".into(), Action::Add, false),
                ("M−".into(), Action::Sub, false),
                ("MS".into(), Action::Store, false),
            ],
        );
        let typed = |s: &str| (s.to_owned(), Action::Type(s.into()), false);
        if view == View::Science {
            let unit = [tr("Grad"), tr("Bogenmaß"), tr("Gon")][self.display.state.angle as usize];
            self.row(
                p,
                next(),
                vec![
                    (unit.into(), Action::Angle, true),
                    typed("π"),
                    typed("e"),
                    typed("ans"),
                    typed("^"),
                    typed("!"),
                ],
            );
            for labels in [
                ["sin(", "cos(", "tan(", "ln(", "log(", "exp("],
                ["asin(", "acos(", "atan(", "abs(", "∛", ";"],
            ] {
                self.row(p, next(), labels.map(typed).into());
            }
        }
        if view == View::Code {
            let mut settings = vec![];
            for w in [
                WordWidth::W8,
                WordWidth::W16,
                WordWidth::W32,
                WordWidth::W64,
            ] {
                settings.push((w.bits().to_string(), Action::Width(w), w == int.width))
            }
            settings.push((
                if int.signed {
                    tr("Mit Vorzeichen")
                } else {
                    tr("Ohne Vorzeichen")
                }
                .into(),
                Action::Sign,
                int.signed,
            ));
            self.row(p, next(), settings);
            let bases = [
                ("HEX", Base::Hex),
                (tr("DEZ"), Base::Dec),
                (tr("OKT"), Base::Oct),
                ("BIN", Base::Bin),
            ];
            let values = bases.map(|(s, b)| {
                let value = format_int(self.display.bits, b, &int, false, None);
                (format!("{s} {value}"), Action::Base(b), b == int.base)
            });
            let mut representations = next();
            representations.h += next().h + next().h;
            self.row(p, representations, values.into());
            for block in (0..width.div_ceil(16)).rev() {
                self.row(
                    p,
                    next(),
                    (16 * block..width.min(16 * (block + 1)))
                        .rev()
                        .map(|i| {
                            let on = self.display.bits & (1 << i) != 0;
                            (u8::from(on).to_string(), Action::Bit(i), on)
                        })
                        .collect(),
                );
            }
        }
        let mut keys = vec![
            vec!["%", "(", ")", "⌫"],
            vec!["AC", "²", "√", "÷"],
            vec!["7", "8", "9", "×"],
            vec!["4", "5", "6", "−"],
            vec!["1", "2", "3", "+"],
            vec!["0", "00", if separator() == ',' { "," } else { "." }, "="],
        ];
        if view == View::Code {
            keys = vec![
                vec!["A", "B", "C", "D", "E", "F"],
                vec!["AC", "(", ")", "%", "~", "⌫"],
                vec!["7", "8", "9", "&", "<<", "÷"],
                vec!["4", "5", "6", "|", ">>", "×"],
                vec!["1", "2", "3", "^", "+", "−"],
                vec!["0", "00", "="],
            ];
        }
        for row in keys {
            self.row(
                p,
                next(),
                row.into_iter()
                    .map(|s| match s {
                        "AC" => (s.into(), Action::Clear, false),
                        "⌫" => (s.into(), Action::Back, false),
                        "=" => (s.into(), Action::Equal, false),
                        _ => typed(s),
                    })
                    .collect(),
            )
        }
    }
}

impl Widget for Panel {
    fn measure(&mut self, _: &mut Cx<'_>, avail: Size) -> Size {
        avail
    }
    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        self.hits.clear();
        let t = p.theme();
        let m = &t.metrics;
        let mut area = cx.rect.inset(Insets::all(m.spacing));
        let top = m.control_height + m.spacing_small;
        let view = self.display.state.view;
        self.row(
            p,
            Rect::new(area.x, area.y, area.w, top),
            vec![
                (
                    tr("Standard").into(),
                    Action::View(View::Standard),
                    view == View::Standard,
                ),
                (
                    tr("Wissenschaftlich").into(),
                    Action::View(View::Science),
                    view == View::Science,
                ),
                (
                    tr("Programmierer").into(),
                    Action::View(View::Code),
                    view == View::Code,
                ),
                (tr("Verlauf").into(), Action::History, self.display.history),
            ],
        );
        area.y += top + m.spacing_small;
        area.h -= top + m.spacing_small;
        if self.display.history {
            let w = area.w * 0.28;
            self.history(p, Rect::new(area.right() - w, area.y, w, area.h));
            area.w -= w + m.spacing;
        }
        let h = (area.h * 0.21).min(top * 4.);
        let screen = Rect::new(area.x, area.y, area.w, h);
        p.sunken(screen, m.radius, t.palette.field);
        let inner = screen.inset(Insets::xy(m.spacing, m.spacing_small));
        let line = inner.h / 4.;
        let mut r = Rect::new(inner.x, inner.y, inner.w, line);
        let input = &self.display.input;
        let start = input.char_indices().rev().nth(79).map_or(0, |(i, _)| i);
        fit(
            p,
            r,
            &input[start..],
            t.fonts.mono,
            t.palette.text_dim,
            Align::End,
        );
        r.y += line;
        r.h = 2. * line;
        fit(
            p,
            r,
            &self.display.result,
            FontSpec {
                size: t.fonts.heading.size * 2.5,
                ..t.fonts.mono
            },
            t.palette.text,
            Align::End,
        );
        r.y += r.h;
        r.h = line;
        fit(
            p,
            r,
            &self.display.error,
            t.fonts.small,
            t.palette.pink_light,
            Align::End,
        );
        area.y += h + m.spacing_small;
        area.h -= h + m.spacing_small;
        self.draw_keys(p, area);
        if let Some((r, _)) = self.cursor.and_then(|i| self.hits.get(i)) {
            p.outline_inset(*r, m.radius, 1, t.palette.text)
        }
    }
    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        let action = match event {
            WidgetEvent::Key(k) if k.pressed && k.mods.ctrl && k.keysym.letter() == Some('v') => {
                cx.clipboard().map(|s| Action::Type(s.trim().to_owned()))
            }
            WidgetEvent::Key(k)
                if k.pressed
                    && matches!(k.keysym, Keysym::TAB | Keysym::ISO_LEFT_TAB)
                    && !self.hits.is_empty() =>
            {
                let n = self.hits.len();
                self.cursor = Some(if k.mods.shift {
                    (self.cursor.unwrap_or(0) + n - 1) % n
                } else {
                    (self.cursor.unwrap_or(n - 1) + 1) % n
                });
                cx.request_paint();
                return Response::Handled;
            }
            WidgetEvent::Key(k)
                if k.pressed
                    && (k.keysym.is_enter() || k.keysym == Keysym::SPACE)
                    && self.cursor.is_some() =>
            {
                self.cursor
                    .and_then(|i| self.hits.get(i))
                    .map(|(_, a)| a.clone())
            }
            WidgetEvent::Key(k)
                if k.pressed
                    && self.display.history
                    && matches!(k.keysym, Keysym::PAGE_UP | Keysym::PAGE_DOWN) =>
            {
                self.offset = self
                    .offset
                    .saturating_add_signed(if k.keysym == Keysym::PAGE_UP { -1 } else { 1 })
                    .min(self.display.entries.len().saturating_sub(1));
                cx.request_paint();
                return Response::Handled;
            }
            WidgetEvent::Key(k) if k.pressed => {
                self.cursor = None;
                key(&k)
            }
            WidgetEvent::PointerMove(pos) => {
                self.hover = Some(pos);
                cx.request_paint();
                None
            }
            WidgetEvent::PointerLeave => {
                self.hover = None;
                cx.request_paint();
                None
            }
            WidgetEvent::Press { pos, button, .. } => {
                self.cursor = None;
                if let Some((_, a)) = self.hits.iter().find(|(r, _)| r.contains(pos)) {
                    if button == MouseButton::Left {
                        Some(a.clone())
                    } else {
                        if let (MouseButton::Right, Action::Pick(i)) = (button, a) {
                            if let Some((_, s)) = self.display.entries.get(*i) {
                                cx.set_clipboard(s.clone())
                            }
                        }
                        None
                    }
                } else {
                    None
                }
            }
            WidgetEvent::Scroll { delta, .. } if self.display.history => {
                let (ScrollDelta::Pixels { y, .. } | ScrollDelta::Lines { y, .. }) = delta;
                self.offset = self
                    .offset
                    .saturating_add_signed(y.signum() as isize)
                    .min(self.display.entries.len().saturating_sub(1));
                cx.request_paint();
                None
            }
            _ => None,
        };
        if let Some(a) = action {
            if a == Action::Equal {
                self.offset = 0
            }
            let _ = self.send.send(a);
            Response::Handled
        } else {
            Response::Ignored
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::Model;
    use super::*;
    use pinkstar_kit::event::Modifiers;

    #[test]
    fn keyboard_and_keypad() {
        let press = |k| key(&KeyEvent::press(k, Modifiers::NONE));
        assert_eq!(press(Keysym::KP_ENTER), Some(Action::Equal));
        assert_eq!(press(Keysym::DELETE), Some(Action::Clear));
        assert_eq!(press(Keysym::ESCAPE), Some(Action::Clear));
        assert_eq!(press(Keysym::BACKSPACE), Some(Action::Back));
        assert_eq!(press(Keysym(0xffb7)), Some(Action::Type("7".into())));
        assert_eq!(press(Keysym(0xffab)), Some(Action::Type("+".into())));
        assert_eq!(
            key(&KeyEvent::press(Keysym::C, Modifiers::CTRL)),
            Some(Action::Copy)
        );
        for c in [',', '.'] {
            assert_eq!(key(&KeyEvent::typed(c)), Some(Action::Type(c.to_string())))
        }
    }
    #[test]
    fn preview_memory_history_and_modes() {
        let mut m = Model::default();
        let input = |s: &str| Action::Type(s.into());
        assert_eq!(m.apply(input("7+8")).result, "15");
        m.apply(Action::Equal);
        m.apply(Action::Store);
        m.apply(Action::Clear);
        assert_eq!(m.apply(Action::Recall).result, "15");
        m.apply(Action::View(View::Code));
        assert_eq!(m.apply(Action::Base(Base::Hex)).result, "F");
        assert_eq!(m.apply(Action::Bit(0)).bits, 14);
        assert_eq!(m.apply(Action::View(View::Standard)).result, "14");
        assert_eq!(m.apply(Action::History).entries.len(), 1);
        assert_eq!(m.apply(Action::Pick(0)).result, "15");
        assert_eq!(m.apply(Action::Copy).copy.as_deref(), Some("15"));
    }
    #[test]
    fn exact_continuation_and_error_recovery() {
        let mut m = Model::default();
        m.apply(Action::Type("1/3".into()));
        m.apply(Action::Equal);
        assert_eq!(m.apply(Action::Type("*3".into())).result, "1");
        m.apply(Action::Type("/0".into()));
        assert!(!m.apply(Action::Equal).error.is_empty());
        assert!(m.apply(Action::Clear).error.is_empty());
    }
}
