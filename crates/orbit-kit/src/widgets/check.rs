// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Check boxes, radio buttons in groups and on/off switches.
//!
//! The boxes are dark sunken wells like the text fields; the only pink is
//! the mark itself, so a form full of options stays calm.

use std::time::Instant;

use orbit_i18n::tr;

use crate::anim::Anim;
use crate::app::Cx;
use crate::event::Keysym;
use crate::geom::{Rect, Size};
use crate::layout::{Axis, Flex};
use crate::painter::{Align, Fill, Painter};
use crate::speech::{on_off, Speech};
use crate::text::Mnemonic;
use crate::theme::{PlasticKind, Theme, VisualState};
use crate::widget::{ActionKind, FocusReason, PaintCx, Response, Widget, WidgetEvent, WidgetId};
use crate::widgets::{Click, Clickable};

/// Width of the indicator plus the gap before the label.
fn indicator_size(cx: &mut Cx<'_>, label: &Mnemonic, indicator: f32) -> Size {
    let theme = cx.theme().clone();
    let m = &theme.metrics;
    let text = if label.text.is_empty() {
        0.0
    } else {
        cx.text_width(&label.text, theme.fonts.ui).ceil() + m.spacing
    };
    Size::new(indicator + text, m.control_height)
}

/// Paint the label right of an indicator of width `indicator`.
fn paint_label(p: &mut Painter<'_>, cx: &PaintCx, label: &Mnemonic, indicator: f32) {
    if label.text.is_empty() {
        return;
    }
    let theme = p.theme();
    let (pal, m) = (&theme.palette, &theme.metrics);
    let r = cx.rect;
    let x = r.x + indicator + m.spacing;
    let tr = Rect::new(x, r.y, (r.right() - x).max(0.0), r.h);
    let color = if cx.disabled {
        pal.text_disabled
    } else {
        pal.text
    };
    p.text(tr, &label.text, theme.fonts.ui, color, Align::Start);
    if let (true, Some((_, a, b))) = (cx.mnemonics, label.key) {
        p.underline(tr, &label.text, (a, b), theme.fonts.ui, color);
    }
}

/// Face colour of a sunken indicator well.
fn well_face(theme: &Theme, state: VisualState) -> crate::theme::Rgba {
    let pal = &theme.palette;
    if state.disabled {
        return pal.field.mix(pal.window, 0.5);
    }
    let lit = pal
        .field
        .mix(pal.bevel_light, 0.35 * state.hover.clamp(0.0, 1.0));
    if state.pressed {
        lit.mix(pal.ink, 0.5)
    } else {
        lit
    }
}

/// A sunken well with a soft inner shadow at the top, square or round.
fn paint_well(p: &mut Painter<'_>, r: Rect, radius: f32, state: VisualState) {
    let theme = p.theme();
    p.sunken(r, radius, well_face(theme, state));
    let ink = theme.palette.ink;
    let shade = [(0.0, ink.with_alpha(110)), (0.5, ink.with_alpha(0))];
    let inner = r.inflate(-1.0);
    p.round_rect(inner, (radius - 1.0).max(0.0), Fill::Vertical(&shade));
    let h = state.hover.clamp(0.0, 1.0);
    if h > 0.0 && !state.disabled {
        let ring = theme.palette.outline_hover;
        p.outline(r, radius, ring.with_alpha((h * f32::from(ring.a)) as u8));
    }
}

fn indicator_rect(r: Rect, size: f32) -> Rect {
    Rect::new(r.x, r.y + ((r.h - size) / 2.0).round(), size, size)
}

/// A check box with a label; `&` marks the mnemonic.
#[derive(Debug, Clone)]
pub struct CheckBox {
    label: Mnemonic,
    checked: bool,
    click: Clickable,
}

impl CheckBox {
    pub fn new(label: &str) -> Self {
        Self {
            label: Mnemonic::parse(label),
            checked: false,
            click: Clickable::default(),
        }
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn is_checked(&self) -> bool {
        self.checked
    }

    pub fn set_checked(&mut self, cx: &mut Cx<'_>, checked: bool) {
        if self.checked != checked {
            self.checked = checked;
            cx.request_paint();
        }
    }
}

impl Widget for CheckBox {
    fn speech(&self) -> Option<Speech> {
        let state = on_off(self.checked);
        Some(Speech::new(&self.label.text, tr("Kästchen"), state))
    }

    fn measure(&mut self, cx: &mut Cx<'_>, _avail: Size) -> Size {
        let s = cx.theme().metrics.check_size;
        indicator_size(cx, &self.label, s)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let (pal, m) = (&theme.palette, &theme.metrics);
        let state = self.click.visual(cx.now, cx.disabled);
        let b = indicator_rect(cx.rect, m.check_size);
        paint_well(p, b, 2.0, state);
        if self.checked {
            let mark = b.inflate(-2.0);
            if cx.disabled {
                p.check_mark(mark, pal.text_disabled);
            } else {
                p.check_mark(mark.translate(0.0, 1.0), pal.wine);
                p.check_mark(mark, pal.pink);
            }
        }
        paint_label(p, cx, &self.label, m.check_size);
        if cx.focus_visible {
            p.focus_ring(b, 2.0);
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        match self.click.event(cx, &event) {
            Click::Activated => {
                self.checked = !self.checked;
                cx.request_paint();
                cx.emit(ActionKind::Toggled(self.checked));
                Response::Handled
            }
            Click::Handled(r) => r,
            Click::Ignored => Response::Ignored,
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn has_mnemonic(&self, c: char) -> bool {
        self.label.char() == Some(c)
    }

    fn shows_mnemonics(&self) -> bool {
        self.label.key.is_some()
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        self.click.animate(cx, now)
    }
}

/// Messages between radio buttons and their group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RadioMsg {
    Picked(WidgetId),
    SetChecked(bool),
}

/// A radio button; put it into a [`RadioGroup`], which keeps exactly one
/// of its radios checked.
#[derive(Debug, Clone)]
pub struct Radio {
    label: Mnemonic,
    checked: bool,
    click: Clickable,
}

impl Radio {
    pub fn new(label: &str) -> Self {
        Self {
            label: Mnemonic::parse(label),
            checked: false,
            click: Clickable::default(),
        }
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn is_checked(&self) -> bool {
        self.checked
    }
}

impl Widget for Radio {
    fn speech(&self) -> Option<Speech> {
        let state = if self.checked { tr("Gewählt") } else { "" };
        Some(Speech::new(&self.label.text, tr("Auswahl"), state))
    }

    fn measure(&mut self, cx: &mut Cx<'_>, _avail: Size) -> Size {
        let s = cx.theme().metrics.check_size;
        indicator_size(cx, &self.label, s)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let m = &theme.metrics;
        let state = self.click.visual(cx.now, cx.disabled);
        let s = m.check_size;
        let b = indicator_rect(cx.rect, s);
        paint_well(p, b, s / 2.0, state);
        if self.checked {
            let dot = b.inflate(-4.0);
            let look = theme.plastic(
                PlasticKind::Accent,
                VisualState {
                    disabled: cx.disabled,
                    ..VisualState::default()
                },
            );
            p.plastic(dot, dot.w / 2.0, &look);
        }
        paint_label(p, cx, &self.label, s);
        if cx.focus_visible {
            p.focus_ring(b, s / 2.0);
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        if let WidgetEvent::Message(m) = &event {
            if let Some(RadioMsg::SetChecked(c)) = m.downcast_ref::<RadioMsg>() {
                if self.checked != *c {
                    self.checked = *c;
                    cx.request_paint();
                }
                return Response::Handled;
            }
        }
        match self.click.event(cx, &event) {
            Click::Activated => {
                if let Some(parent) = cx.parent() {
                    let id = cx.id();
                    cx.send(parent, Box::new(RadioMsg::Picked(id)));
                }
                Response::Handled
            }
            Click::Handled(r) => r,
            Click::Ignored => Response::Ignored,
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn has_mnemonic(&self, c: char) -> bool {
        self.label.char() == Some(c)
    }

    fn shows_mnemonics(&self) -> bool {
        self.label.key.is_some()
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        self.click.animate(cx, now)
    }
}

/// Lays out radios in a row or column and keeps one of them checked.
/// Arrow keys move the choice.
#[derive(Debug, Clone)]
pub struct RadioGroup {
    flex: Flex,
    selected: Option<usize>,
}

impl RadioGroup {
    pub fn new(axis: Axis) -> Self {
        Self {
            flex: Flex::new(axis).spacing(4.0),
            selected: None,
        }
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// Check the radio at `index` (none for `None`).
    pub fn select(&mut self, cx: &mut Cx<'_>, index: Option<usize>) {
        self.selected = index;
        for (i, child) in cx.children().into_iter().enumerate() {
            cx.send(child, Box::new(RadioMsg::SetChecked(Some(i) == index)));
        }
    }
}

impl Widget for RadioGroup {
    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        self.flex.measure(cx, avail)
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        self.flex.layout(cx, rect);
    }

    fn paint(&mut self, _p: &mut Painter<'_>, _cx: &PaintCx) {}

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        match event {
            WidgetEvent::Message(m) => {
                let Some(RadioMsg::Picked(id)) = m.downcast_ref::<RadioMsg>().copied() else {
                    return Response::Ignored;
                };
                let index = cx.children().iter().position(|&c| c == id);
                if index.is_some() {
                    self.select(cx, index);
                    cx.emit(ActionKind::Selected(index));
                }
                Response::Handled
            }
            WidgetEvent::Key(k) if k.pressed => {
                let children = cx.children();
                let Some(current) = children.iter().position(|&c| cx.is_focused(c)) else {
                    return Response::Ignored;
                };
                let n = children.len();
                let next = match k.keysym {
                    Keysym::DOWN | Keysym::RIGHT => (current + 1) % n,
                    Keysym::UP | Keysym::LEFT => (current + n - 1) % n,
                    _ => return Response::Ignored,
                };
                if let Some(&target) = children.get(next) {
                    cx.focus(target, FocusReason::Keyboard);
                    self.select(cx, Some(next));
                    cx.emit(ActionKind::Selected(Some(next)));
                }
                Response::Handled
            }
            _ => Response::Ignored,
        }
    }
}

/// An on/off switch: a sunken track that turns pink, with a glass knob that
/// slides across.
#[derive(Debug, Clone)]
pub struct Switch {
    label: Mnemonic,
    on: bool,
    knob: Anim,
    click: Clickable,
}

impl Switch {
    pub fn new(label: &str) -> Self {
        Self {
            label: Mnemonic::parse(label),
            on: false,
            knob: Anim::new(0.0),
            click: Clickable::default(),
        }
    }

    pub fn on(mut self, on: bool) -> Self {
        self.on = on;
        self.knob.jump(if on { 1.0 } else { 0.0 });
        self
    }

    pub fn is_on(&self) -> bool {
        self.on
    }

    pub fn set_on(&mut self, cx: &mut Cx<'_>, on: bool) {
        if self.on == on {
            return;
        }
        self.on = on;
        let duration = cx.theme().fast();
        if self
            .knob
            .set(if on { 1.0 } else { 0.0 }, cx.now(), duration)
        {
            cx.animate();
        }
        cx.request_paint();
    }
}

impl Widget for Switch {
    fn speech(&self) -> Option<Speech> {
        let state = on_off(self.on);
        Some(Speech::new(&self.label.text, tr("Schalter"), state))
    }

    fn measure(&mut self, cx: &mut Cx<'_>, _avail: Size) -> Size {
        let w = cx.theme().metrics.switch_width;
        indicator_size(cx, &self.label, w)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let m = &theme.metrics;
        let state = self.click.visual(cx.now, cx.disabled);
        let (w, h) = (m.switch_width, m.switch_height);
        let r = cx.rect;
        let track = Rect::new(r.x, r.y + ((r.h - h) / 2.0).round(), w, h);
        let t = self.knob.value(cx.now).clamp(0.0, 1.0);
        paint_well(
            p,
            track,
            h / 2.0,
            VisualState {
                pressed: false,
                ..state
            },
        );
        if t > 0.0 {
            let mut look = theme.plastic(
                PlasticKind::Accent,
                VisualState {
                    disabled: cx.disabled,
                    ..VisualState::default()
                },
            );
            look.top = look.top.fade(t);
            look.mid = look.mid.fade(t);
            look.bottom = look.bottom.fade(t);
            look.outline = look.outline.fade(t);
            look.sheen_top = (f32::from(look.sheen_top) * t) as u8;
            look.sheen_bottom = (f32::from(look.sheen_bottom) * t) as u8;
            look.gloss_line = 0;
            look.shade_line = look.shade_line.fade(t);
            p.plastic(track, h / 2.0, &look);
        }
        let k = h - 4.0;
        let x = (track.x + 2.0 + t * (w - 4.0 - k)).round();
        let knob = Rect::new(x, track.y + 2.0, k, k);
        let glass = theme.plastic(PlasticKind::Glass, state);
        p.plastic(knob, k / 2.0, &glass);
        paint_label(p, cx, &self.label, w);
        if cx.focus_visible {
            p.focus_ring(track, h / 2.0);
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        match self.click.event(cx, &event) {
            Click::Activated => {
                let on = !self.on;
                self.set_on(cx, on);
                cx.emit(ActionKind::Toggled(on));
                Response::Handled
            }
            Click::Handled(r) => r,
            Click::Ignored => Response::Ignored,
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn has_mnemonic(&self, c: char) -> bool {
        self.label.char() == Some(c)
    }

    fn shows_mnemonics(&self) -> bool {
        self.label.key.is_some()
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        let hover = self.click.animate(cx, now);
        hover || self.knob.running(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::event::{Event, KeyEvent, Modifiers, MouseButton};
    use crate::geom::Point;
    use crate::layout::CrossAlign;

    fn click(app: &mut App, pos: Point) {
        for pressed in [true, false] {
            app.handle(
                Event::PointerButton {
                    pos,
                    button: MouseButton::Left,
                    pressed,
                },
                Instant::now(),
            );
        }
    }

    fn new_app() -> App {
        App::new(Theme::default(), Size::new(300.0, 200.0), 1.0).unwrap_or_else(|| panic!("frame"))
    }

    #[test]
    fn check_box_toggles() {
        let mut app = new_app();
        let root = app.add(Flex::column().cross(CrossAlign::Start));
        let c = app.add_child(root, CheckBox::new("&Ton"));
        app.set_root(root);
        app.render();
        click(&mut app, Point::new(4.0, 12.0));
        assert_eq!(
            app.widget::<CheckBox>(c).map(CheckBox::is_checked),
            Some(true)
        );
        assert_eq!(
            app.take_actions().first().map(|a| a.kind.clone()),
            Some(ActionKind::Toggled(true))
        );
    }

    #[test]
    fn radio_group_keeps_one_checked() {
        let mut app = new_app();
        let group = app.add(RadioGroup::new(Axis::Vertical));
        let a = app.add_child(group, Radio::new("A").checked(true));
        let b = app.add_child(group, Radio::new("B"));
        app.set_root(group);
        app.render();
        let rb = app.rect(b).unwrap_or_default();
        click(&mut app, Point::new(rb.x + 4.0, rb.y + 10.0));
        assert_eq!(app.widget::<Radio>(a).map(Radio::is_checked), Some(false));
        assert_eq!(app.widget::<Radio>(b).map(Radio::is_checked), Some(true));
        let actions = app.take_actions();
        assert_eq!(
            actions.last().map(|x| (x.source, x.kind.clone())),
            Some((group, ActionKind::Selected(Some(1))))
        );
        app.handle(
            Event::Key(KeyEvent::press(Keysym::DOWN, Modifiers::NONE)),
            Instant::now(),
        );
        assert_eq!(app.focus(), Some(a));
        assert_eq!(app.widget::<Radio>(a).map(Radio::is_checked), Some(true));
        assert_eq!(
            app.widget::<RadioGroup>(group)
                .and_then(RadioGroup::selected),
            Some(0)
        );
    }

    #[test]
    fn switch_slides_and_reports() {
        let mut app = new_app();
        let root = app.add(Flex::column().cross(CrossAlign::Start));
        let s = app.add_child(root, Switch::new("WLAN"));
        app.set_root(root);
        app.render();
        click(&mut app, Point::new(10.0, 12.0));
        assert_eq!(app.widget::<Switch>(s).map(Switch::is_on), Some(true));
        assert!(app.animating());
        let later = Instant::now() + std::time::Duration::from_millis(500);
        app.tick(later);
        assert!(!app.animating());
    }
}
