// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Ready made dialogs every application shares: message boxes with an
//! icon and a row of buttons, and the about box.
//!
//! Both are single widgets that draw their buttons themselves, so they
//! work as a popup ([`crate::App::open_popup`] with
//! [`crate::Placement::Center`]) and as the root of a dialog window alike.
//! A button reports [`ActionKind::Activated`] with its index; a popup
//! closes itself afterwards.

use pinkstar_i18n::tr;
use std::time::Instant;

use crate::anim::Anim;
use crate::app::Cx;
use crate::event::{KeyEvent, Keysym, MouseButton};
use crate::geom::{Point, Rect, Size};
use crate::painter::{Align, Painter};
use crate::text::{FontSpec, Mnemonic};
use crate::theme::{PlasticKind, VisualState};
use crate::widget::{ActionKind, PaintCx, Response, Widget, WidgetEvent};
use crate::widgets::label::wrap;
use crate::widgets::tooltip::grid_up;

/// Widest a message text gets before it wraps.
const TEXT_WIDTH: f32 = 360.0;
const ICON: f32 = 48.0;
const ABOUT_ICON: f32 = 64.0;
const PAD: f32 = 16.0;

/// What a message is about; picks the icon from the icon theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageKind {
    Question,
    Warning,
    Error,
    Info,
}

impl MessageKind {
    pub fn icon(self) -> &'static str {
        match self {
            MessageKind::Question => "dialog-question",
            MessageKind::Warning => "dialog-warning",
            MessageKind::Error => "dialog-error",
            MessageKind::Info => "dialog-information",
        }
    }
}

/// The buttons along the bottom of a dialog, all as wide as the widest.
#[derive(Debug, Clone)]
struct ButtonRow {
    labels: Vec<Mnemonic>,
    default: usize,
    cancel: Option<usize>,
    /// The button the keyboard is on.
    current: usize,
    rects: Vec<Rect>,
    hover: Option<usize>,
    fade: Anim,
    pressed: Option<(usize, bool)>,
    keyboard: bool,
}

impl ButtonRow {
    fn new(labels: &[&str]) -> Self {
        Self {
            labels: labels.iter().map(|l| Mnemonic::parse(l)).collect(),
            default: 0,
            cancel: None,
            current: 0,
            rects: Vec::new(),
            hover: None,
            fade: Anim::new(0.0),
            pressed: None,
            keyboard: false,
        }
    }

    fn size(&self, cx: &mut Cx<'_>) -> (f32, f32) {
        let m = cx.theme().metrics.clone();
        let font = cx.theme().fonts.ui;
        let w = self
            .labels
            .iter()
            .map(|l| cx.text_width(&l.text, font) + 2.0 * m.control_padding)
            .fold(m.button_min_width, f32::max);
        (grid_up(w, m.grid), m.control_height)
    }

    fn row_width(&self, cx: &mut Cx<'_>) -> f32 {
        let (w, _) = self.size(cx);
        let n = self.labels.len() as f32;
        n * w + (n - 1.0).max(0.0) * cx.theme().metrics.spacing
    }

    /// Place the buttons right-aligned along the bottom of `inner`.
    fn layout(&mut self, cx: &mut Cx<'_>, inner: Rect) {
        let (w, h) = self.size(cx);
        let gap = cx.theme().metrics.spacing;
        let mut x = inner.right() - self.row_width(cx);
        let y = inner.bottom() - h;
        self.rects = (0..self.labels.len())
            .map(|_| {
                let r = Rect::new(x.round(), y, w, h);
                x += w + gap;
                r
            })
            .collect();
    }

    fn paint(&self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let (pal, m) = (&theme.palette, &theme.metrics);
        for (i, (label, &r)) in self.labels.iter().zip(&self.rects).enumerate() {
            let state = VisualState {
                hover: if self.hover == Some(i) {
                    self.fade.value(cx.now)
                } else {
                    0.0
                },
                pressed: self.pressed == Some((i, true)),
                disabled: cx.disabled,
            };
            let look = theme.plastic(PlasticKind::Button, state);
            p.plastic(r, m.radius, &look);
            if i == self.default && !cx.disabled {
                p.outline_inset(r, m.radius, 1, pal.pink.with_alpha(220));
            }
            let shift = if state.pressed { 1.0 } else { 0.0 };
            let tr = Rect::new(r.x, r.y + shift, r.w, r.h);
            p.text_shadowed(
                tr,
                &label.text,
                theme.fonts.ui,
                look.text,
                look.text_shadow,
                Align::Center,
            );
            if let (true, Some((_, a, b))) = (cx.mnemonics, label.key) {
                let font = theme.fonts.ui;
                let w = p.measure(&label.text, font).ceil();
                let lr = Rect::new((r.x + (r.w - w) / 2.0).round(), tr.y, w, tr.h);
                p.underline(lr, &label.text, (a, b), font, look.text);
            }
            if self.keyboard && i == self.current && cx.window_active {
                p.focus_ring(r, m.radius);
            }
        }
    }

    fn at(&self, pos: Point) -> Option<usize> {
        self.rects.iter().position(|r| r.contains(pos))
    }

    /// Handles an event; returns the button to activate, if any.
    fn event(&mut self, cx: &mut Cx<'_>, event: &WidgetEvent) -> (Response, Option<usize>) {
        match event {
            WidgetEvent::PointerMove(pos) => {
                let hover = self.at(*pos);
                if let Some((i, inside)) = self.pressed {
                    let now = self.rects.get(i).is_some_and(|r| r.contains(*pos));
                    if now != inside {
                        self.pressed = Some((i, now));
                        cx.request_paint();
                    }
                }
                if hover != self.hover {
                    self.hover = hover;
                    self.fade = Anim::new(0.0);
                    if self.fade.set(1.0, cx.now(), cx.theme().fast()) {
                        cx.animate();
                    }
                    cx.request_paint();
                }
                (Response::Handled, None)
            }
            WidgetEvent::PointerLeave => {
                self.hover = None;
                cx.request_paint();
                (Response::Handled, None)
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                ..
            } => match self.at(*pos) {
                Some(i) => {
                    self.pressed = Some((i, true));
                    self.keyboard = false;
                    cx.request_paint();
                    (Response::Capture, None)
                }
                None => (Response::Handled, None),
            },
            WidgetEvent::Release {
                button: MouseButton::Left,
                ..
            } => {
                let hit = self.pressed.take().filter(|p| p.1).map(|p| p.0);
                cx.request_paint();
                (Response::Handled, hit)
            }
            WidgetEvent::Key(k) if k.pressed => self.key(cx, k),
            WidgetEvent::Mnemonic(c) => {
                let hit = self
                    .labels
                    .iter()
                    .position(|l| l.key.map(|k| k.0) == Some(*c));
                (Response::Handled, hit)
            }
            _ => (Response::Ignored, None),
        }
    }

    fn key(&mut self, cx: &mut Cx<'_>, k: &KeyEvent) -> (Response, Option<usize>) {
        let n = self.labels.len();
        if n == 0 {
            return (Response::Ignored, None);
        }
        let back = k.keysym == Keysym::ISO_LEFT_TAB || (k.keysym == Keysym::TAB && k.mods.shift);
        let step = match k.keysym {
            Keysym::LEFT | Keysym::UP => Some(n - 1),
            _ if back => Some(n - 1),
            Keysym::RIGHT | Keysym::DOWN | Keysym::TAB => Some(1),
            _ => None,
        };
        if let Some(s) = step {
            self.current = (self.current + s) % n;
            self.keyboard = true;
            cx.request_paint();
            return (Response::Handled, None);
        }
        match k.keysym {
            s if s.is_enter() => (
                Response::Handled,
                Some(if self.keyboard {
                    self.current
                } else {
                    self.default
                }),
            ),
            Keysym::SPACE => (Response::Handled, Some(self.current)),
            Keysym::ESCAPE => (Response::Handled, Some(self.cancel.unwrap_or(usize::MAX))),
            _ => (Response::Ignored, None),
        }
    }

    fn has_mnemonic(&self, c: char) -> bool {
        self.labels.iter().any(|l| l.key.map(|k| k.0) == Some(c))
    }
}

/// Report a chosen button and close the popup the dialog sits in.
fn finish(cx: &mut Cx<'_>, button: usize) {
    if button == usize::MAX {
        cx.emit(ActionKind::Cancelled);
    } else {
        cx.emit(ActionKind::Activated(button));
    }
    let id = cx.id();
    cx.close_popup(id);
}

/// A message with an icon, a bold title, a wrapped text and buttons.
///
/// Enter takes the default button (or the one chosen with the arrows or
/// Tab), Escape the cancel button or [`ActionKind::Cancelled`], Alt plus
/// the underlined letter any button (`"&Löschen"`).
#[derive(Debug, Clone)]
pub struct MessageDialog {
    kind: MessageKind,
    title: String,
    text: String,
    lines: Vec<String>,
    buttons: ButtonRow,
}

impl MessageDialog {
    pub fn new(kind: MessageKind, title: &str, text: &str) -> Self {
        Self {
            kind,
            title: title.to_owned(),
            text: text.to_owned(),
            lines: Vec::new(),
            buttons: ButtonRow::new(&[tr("OK")]),
        }
    }

    /// Button labels from left to right, with `&` before mnemonics.
    pub fn buttons(mut self, labels: &[&str]) -> Self {
        let (d, c) = (self.buttons.default, self.buttons.cancel);
        self.buttons = ButtonRow::new(labels);
        self.buttons.default = d.min(labels.len().saturating_sub(1));
        self.buttons.cancel = c.filter(|&c| c < labels.len());
        self.buttons.current = self.buttons.default;
        self
    }

    pub fn default_button(mut self, index: usize) -> Self {
        self.buttons.default = index;
        self.buttons.current = index;
        self
    }

    pub fn cancel_button(mut self, index: usize) -> Self {
        self.buttons.cancel = Some(index);
        self
    }

    pub fn kind(&self) -> MessageKind {
        self.kind
    }

    fn fonts(cx: &Cx<'_>) -> (FontSpec, FontSpec) {
        let f = &cx.theme().fonts;
        (f.ui_bold, f.ui)
    }
}

impl Widget for MessageDialog {
    fn measure(&mut self, cx: &mut Cx<'_>, _avail: Size) -> Size {
        let m = cx.theme().metrics.clone();
        let (bold, ui) = Self::fonts(cx);
        self.lines = wrap(&mut cx.resources().text, &self.text, ui, TEXT_WIDTH);
        let mut text_w = cx.text_width(&self.title, bold);
        for l in &self.lines {
            text_w = text_w.max(cx.text_width(l, ui));
        }
        let text_w = text_w.min(TEXT_WIDTH);
        let text_h = bold.line_height() + m.spacing + self.lines.len() as f32 * ui.line_height();
        let body_w = ICON + PAD + text_w;
        let w = body_w.max(self.buttons.row_width(cx)) + 2.0 * PAD;
        let h = text_h.max(ICON) + PAD + m.control_height + 2.0 * PAD;
        Size::new(grid_up(w, m.grid), grid_up(h, m.grid))
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        self.buttons.layout(cx, rect.inflate(-PAD));
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let (pal, m) = (&theme.palette, &theme.metrics);
        let r = cx.rect;
        p.raised(r, pal.window);
        let inner = r.inflate(-PAD);
        p.icon(
            Rect::new(inner.x, inner.y, ICON, ICON),
            self.kind.icon(),
            1.0,
        );
        let (bold, ui) = (theme.fonts.ui_bold, theme.fonts.ui);
        let x = inner.x + ICON + PAD;
        let w = inner.right() - x;
        let mut y = inner.y + 4.0;
        p.text(
            Rect::new(x, y, w, bold.line_height()),
            &self.title,
            bold,
            pal.text,
            Align::Start,
        );
        y += bold.line_height() + m.spacing;
        for line in &self.lines {
            p.text(
                Rect::new(x, y, w, ui.line_height()),
                line,
                ui,
                pal.text_dim.mix(pal.text, 0.5),
                Align::Start,
            );
            y += ui.line_height();
        }
        self.buttons.paint(p, cx);
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        let (r, hit) = self.buttons.event(cx, &event);
        if let Some(b) = hit {
            finish(cx, b);
        }
        r
    }

    fn focusable(&self) -> bool {
        true
    }

    fn has_mnemonic(&self, c: char) -> bool {
        self.buttons.has_mnemonic(c)
    }

    fn shows_mnemonics(&self) -> bool {
        true
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        cx.request_paint();
        self.buttons.fade.running(now)
    }
}

/// What an about box tells.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AboutInfo {
    pub name: String,
    pub version: String,
    /// Icon of the application in the icon theme.
    pub icon: String,
    pub description: String,
    pub copyright: String,
    pub license: String,
    pub website: String,
}

/// The about box: icon, name in the display face, version, a short
/// description and the fine print, with one button to close it.
#[derive(Debug, Clone)]
pub struct AboutDialog {
    info: AboutInfo,
    lines: Vec<String>,
    buttons: ButtonRow,
}

impl AboutDialog {
    pub fn new(info: AboutInfo) -> Self {
        let mut buttons = ButtonRow::new(&[tr("&Schließen")]);
        buttons.cancel = Some(0);
        Self {
            info,
            lines: Vec::new(),
            buttons,
        }
    }

    fn fine_print(&self) -> Vec<&str> {
        [&self.info.copyright, &self.info.license, &self.info.website]
            .into_iter()
            .map(String::as_str)
            .filter(|s| !s.is_empty())
            .collect()
    }
}

impl Widget for AboutDialog {
    fn measure(&mut self, cx: &mut Cx<'_>, _avail: Size) -> Size {
        let theme = cx.theme().clone();
        let (m, f) = (&theme.metrics, &theme.fonts);
        let title = FontSpec::display(22.0, true);
        self.lines = wrap(
            &mut cx.resources().text,
            &self.info.description,
            f.ui,
            TEXT_WIDTH,
        );
        let fine = self.fine_print().len() as f32;
        let h = ABOUT_ICON
            + m.spacing
            + title.line_height()
            + f.small.line_height()
            + m.spacing
            + self.lines.len() as f32 * f.ui.line_height()
            + m.spacing
            + fine * f.small.line_height()
            + PAD
            + m.control_height;
        Size::new(TEXT_WIDTH + 2.0 * PAD, grid_up(h + 2.0 * PAD, m.grid))
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        let inner = rect.inflate(-PAD);
        self.buttons.layout(cx, inner);
        // One button sits in the middle.
        if let Some(b) = self.buttons.rects.first_mut() {
            b.x = (inner.x + (inner.w - b.w) / 2.0).round();
        }
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let (pal, m, f) = (&theme.palette, &theme.metrics, &theme.fonts);
        let r = cx.rect;
        p.raised(r, pal.window);
        let inner = r.inflate(-PAD);
        let icon = Rect::new(
            (inner.center().x - ABOUT_ICON / 2.0).round(),
            inner.y,
            ABOUT_ICON,
            ABOUT_ICON,
        );
        p.icon(icon, &self.info.icon, 1.0);
        let mut y = icon.bottom() + m.spacing;
        let line = |p: &mut Painter<'_>, text: &str, font: FontSpec, color, y: &mut f32| {
            p.text(
                Rect::new(inner.x, *y, inner.w, font.line_height()),
                text,
                font,
                color,
                Align::Center,
            );
            *y += font.line_height();
        };
        let title = FontSpec::display(22.0, true);
        line(p, &self.info.name, title, pal.text, &mut y);
        let version = tr!("Version {nummer}", nummer = self.info.version);
        line(p, &version, f.small, pal.pink.mix(pal.text, 0.3), &mut y);
        y += m.spacing;
        for l in &self.lines {
            line(p, l, f.ui, pal.text, &mut y);
        }
        y += m.spacing;
        for l in self.fine_print() {
            line(p, l, f.small, pal.text_dim, &mut y);
        }
        self.buttons.paint(p, cx);
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        let (r, hit) = self.buttons.event(cx, &event);
        if hit.is_some() {
            finish(cx, 0);
        }
        r
    }

    fn focusable(&self) -> bool {
        true
    }

    fn has_mnemonic(&self, c: char) -> bool {
        self.buttons.has_mnemonic(c)
    }

    fn shows_mnemonics(&self) -> bool {
        true
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        cx.request_paint();
        self.buttons.fade.running(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{Event, Modifiers};
    use crate::widgets::testkit::{app_with, click, key, kinds, Clock};
    use crate::{App, Placement};

    fn question() -> MessageDialog {
        MessageDialog::new(
            MessageKind::Question,
            "Prozess beenden?",
            "Nicht gespeicherte Daten von „firefox“ gehen verloren.",
        )
        .buttons(&["&Beenden", "&Abbrechen"])
        .default_button(1)
        .cancel_button(1)
    }

    #[test]
    fn keys_pick_buttons() {
        let (mut app, _) = app_with(question(), Size::new(480.0, 200.0));
        let mut t = Clock::new();
        key(&mut app, Keysym::RETURN, Modifiers::NONE, t.tick());
        key(&mut app, Keysym::ESCAPE, Modifiers::NONE, t.tick());
        key(&mut app, Keysym::LEFT, Modifiers::NONE, t.tick());
        key(&mut app, Keysym::RETURN, Modifiers::NONE, t.tick());
        key(&mut app, Keysym(u32::from('b')), Modifiers::ALT, t.tick());
        assert_eq!(
            kinds(&mut app),
            [1, 1, 0, 0].map(ActionKind::Activated).to_vec()
        );
    }

    #[test]
    fn a_popup_closes_after_a_click() {
        let mut app = App::new(crate::theme::Theme::default(), Size::new(640.0, 400.0), 1.0)
            .unwrap_or_else(|| panic!("frame"));
        let root = app.add(crate::layout::Flex::column());
        app.set_root(root);
        app.render();
        let popup = app.open_popup(question(), Placement::Center);
        app.render();
        let r = app.rect(popup).unwrap_or_else(|| panic!("rect"));
        assert!(r.w >= ICON + TEXT_WIDTH / 2.0);
        let ok = app
            .widget::<MessageDialog>(popup)
            .map(|d| d.buttons.rects[0].center())
            .unwrap_or_else(|| panic!("dialog"));
        let mut t = Clock::new();
        app.handle(Event::PointerMove(ok), t.tick());
        click(&mut app, ok, t.tick());
        assert_eq!(kinds(&mut app), [ActionKind::Activated(0)]);
        assert_eq!(app.popup_count(), 0);
    }

    #[test]
    fn about_closes_with_escape() {
        let info = AboutInfo {
            name: "Rechner".into(),
            version: "0.1.0".into(),
            icon: "accessories-calculator".into(),
            description: "Rechnet.".into(),
            ..AboutInfo::default()
        };
        let (mut app, _) = app_with(AboutDialog::new(info), Size::new(400.0, 400.0));
        key(
            &mut app,
            Keysym::ESCAPE,
            Modifiers::NONE,
            Clock::new().tick(),
        );
        assert_eq!(kinds(&mut app), [ActionKind::Activated(0)]);
    }
}
