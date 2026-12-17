// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Push buttons, default buttons, toggle buttons and flat tool buttons.

use std::time::Instant;

use orbit_i18n::tr;

use crate::app::Cx;
use crate::geom::{IRect, Rect, Size};
use crate::painter::{Align, Painter};
use crate::speech::{on_off, Speech};
use crate::text::Mnemonic;
use crate::theme::PlasticKind;
use crate::widget::{ActionKind, PaintCx, Response, Widget, WidgetEvent};
use crate::widgets::tooltip::grid_up;
use crate::widgets::{Click, Clickable};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ButtonKind {
    #[default]
    Normal,
    /// Triggered by Enter in a dialog; a pink ring inside the outline.
    Default,
    /// Stays down while checked, with the pink accent line at the bottom.
    Toggle,
    /// Flat in tool bars until the pointer is over it.
    Tool,
    /// A tool button that stays down while checked, for view switches.
    ToolToggle,
}

impl ButtonKind {
    fn is_tool(self) -> bool {
        matches!(self, Self::Tool | Self::ToolToggle)
    }

    fn is_toggle(self) -> bool {
        matches!(self, Self::Toggle | Self::ToolToggle)
    }
}

#[derive(Debug, Clone)]
pub struct Button {
    label: Mnemonic,
    icon: Option<String>,
    kind: ButtonKind,
    checked: bool,
    click: Clickable,
}

impl Button {
    /// A push button; `&` marks the mnemonic.
    pub fn new(label: &str) -> Self {
        Self {
            label: Mnemonic::parse(label),
            icon: None,
            kind: ButtonKind::Normal,
            checked: false,
            click: Clickable {
                enter: true,
                ..Clickable::default()
            },
        }
    }

    /// A tool button showing only an icon; give it a tooltip.
    pub fn tool(icon: &str) -> Self {
        Self::new("").icon(icon).kind(ButtonKind::Tool)
    }

    pub fn icon(mut self, icon: &str) -> Self {
        self.icon = Some(icon.to_owned());
        self
    }

    pub fn kind(mut self, kind: ButtonKind) -> Self {
        self.kind = kind;
        self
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

    pub fn set_label(&mut self, cx: &mut Cx<'_>, label: &str) {
        self.label = Mnemonic::parse(label);
        cx.request_layout();
    }

    pub fn set_icon(&mut self, cx: &mut Cx<'_>, icon: &str) {
        if self.icon.as_deref() != Some(icon) {
            self.icon = Some(icon.to_owned());
            cx.request_layout();
            cx.request_paint();
        }
    }

    pub fn label(&self) -> &str {
        &self.label.text
    }

    fn activate(&mut self, cx: &mut Cx<'_>) {
        if self.kind.is_toggle() {
            self.checked = !self.checked;
            cx.request_paint();
            cx.emit(ActionKind::Toggled(self.checked));
        } else {
            cx.emit(ActionKind::Clicked);
        }
    }
}

impl Widget for Button {
    fn speech(&self) -> Option<Speech> {
        let state = if self.checked { on_off(true) } else { "" };
        Some(Speech::new(self.label(), tr("Knopf"), state))
    }

    fn measure(&mut self, cx: &mut Cx<'_>, _avail: Size) -> Size {
        let theme = cx.theme().clone();
        let m = &theme.metrics;
        let text = if self.label.text.is_empty() {
            0.0
        } else {
            cx.text_width(&self.label.text, theme.fonts.ui).ceil()
        };
        let icon = match (&self.icon, text > 0.0) {
            (Some(_), true) => m.icon_small + m.spacing_small,
            (Some(_), false) => m.icon_small,
            (None, _) => 0.0,
        };
        if self.kind.is_tool() {
            let pad = if text > 0.0 {
                m.spacing
            } else {
                m.spacing_small
            };
            let w = grid_up(icon + text + 2.0 * pad, m.grid);
            return Size::new(w.max(m.control_height), m.control_height);
        }
        let w = grid_up(icon + text + 2.0 * m.control_padding, m.grid);
        Size::new(w.max(m.button_min_width), m.control_height)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let (pal, m) = (&theme.palette, &theme.metrics);
        let r = cx.rect;
        let mut state = self.click.visual(cx.now, cx.disabled);
        let checked = self.kind.is_toggle() && self.checked;
        state.pressed |= checked;
        let flat = self.kind.is_tool() && state.hover <= 0.0 && !state.pressed;
        let plastic = theme.plastic(PlasticKind::Button, state);
        if !flat {
            let mut look = plastic;
            if self.kind.is_tool() && !state.pressed {
                // Tool buttons fade in from the bar instead of popping up.
                let a = state.hover.clamp(0.0, 1.0);
                look.top = look.top.fade(a);
                look.mid = look.mid.fade(a);
                look.bottom = look.bottom.fade(a);
                look.outline = look.outline.fade(a);
                look.sheen_top = (f32::from(look.sheen_top) * a) as u8;
                look.gloss_line = (f32::from(look.gloss_line) * a) as u8;
            }
            p.plastic(r, m.radius, &look);
        }
        if self.kind == ButtonKind::Default && !cx.disabled {
            p.outline_inset(r, m.radius, 1, pal.pink.with_alpha(220));
        }
        if checked {
            let d = p.dev(r);
            let h = p.hair();
            let line = p.px(m.accent_line);
            let corner = p.px(m.radius);
            p.fill_dev(
                IRect::new(d.x + corner, d.bottom() - h - line, d.w - 2 * corner, line),
                pal.pink,
            );
        }
        // Content: icon and label centred together; pressed content moves
        // down one pixel like a real key.
        let shift = if state.pressed { 1.0 } else { 0.0 };
        let font = theme.fonts.ui;
        let text_w = if self.label.text.is_empty() {
            0.0
        } else {
            p.measure(&self.label.text, font).ceil()
        };
        let icon_w = if self.icon.is_some() {
            m.icon_small
        } else {
            0.0
        };
        let gap = if icon_w > 0.0 && text_w > 0.0 {
            m.spacing_small
        } else {
            0.0
        };
        let total = icon_w + gap + text_w;
        let mut x = (r.x + (r.w - total) / 2.0)
            .round()
            .max(r.x + m.spacing_small);
        let y = r.y + shift;
        if let Some(icon) = &self.icon {
            let s = m.icon_small;
            let ir = Rect::new(x, (y + (r.h - s) / 2.0).round(), s, s);
            p.icon(ir, icon, if cx.disabled { 0.4 } else { 1.0 });
            x += s + gap;
        }
        if text_w > 0.0 {
            let tr = Rect::new(x, y, (r.right() - m.spacing_small - x).max(0.0), r.h);
            p.text_shadowed(
                tr,
                &self.label.text,
                font,
                plastic.text,
                if flat { None } else { plastic.text_shadow },
                Align::Start,
            );
            if let (true, Some((_, a, b))) = (cx.mnemonics, self.label.key) {
                p.underline(tr, &self.label.text, (a, b), font, plastic.text);
            }
        }
        if cx.focus_visible {
            p.focus_ring(r, m.radius);
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        match self.click.event(cx, &event) {
            Click::Activated => {
                self.activate(cx);
                Response::Handled
            }
            Click::Handled(r) => r,
            Click::Ignored => Response::Ignored,
        }
    }

    fn focusable(&self) -> bool {
        !self.kind.is_tool()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::event::{Event, KeyEvent, Keysym, Modifiers, MouseButton};
    use crate::geom::Point;
    use crate::theme::Theme;

    fn app_with(button: Button) -> (App, crate::widget::WidgetId) {
        let mut app = App::new(Theme::default(), Size::new(200.0, 60.0), 1.0)
            .unwrap_or_else(|| panic!("frame"));
        let root = app.add(crate::layout::Flex::row().cross(crate::layout::CrossAlign::Start));
        let b = app.add_child(root, button);
        app.set_root(root);
        app.render();
        (app, b)
    }

    fn press(app: &mut App, pos: Point, pressed: bool) {
        app.handle(
            Event::PointerButton {
                pos,
                button: MouseButton::Left,
                pressed,
            },
            Instant::now(),
        );
    }

    #[test]
    fn measures_on_the_grid_with_a_minimum_width() {
        let (app, b) = app_with(Button::new("&OK"));
        let r = app.rect(b).unwrap_or_default();
        assert_eq!((r.w, r.h), (80.0, 24.0));
        let (app, b) = app_with(Button::new("Ein ziemlich langer Knopf"));
        let r = app.rect(b).unwrap_or_default();
        assert!(r.w > 80.0 && r.w % 4.0 == 0.0, "{r:?}");
    }

    #[test]
    fn click_space_and_mnemonic_activate() {
        let (mut app, b) = app_with(Button::new("&Speichern"));
        let pos = Point::new(10.0, 10.0);
        app.handle(Event::PointerMove(pos), Instant::now());
        press(&mut app, pos, true);
        press(&mut app, pos, false);
        let t = Instant::now();
        app.handle(
            Event::Key(KeyEvent::press(Keysym::SPACE, Modifiers::NONE)),
            t,
        );
        let mut up = KeyEvent::press(Keysym::SPACE, Modifiers::NONE);
        up.pressed = false;
        app.handle(Event::Key(up), t);
        app.handle(Event::Key(KeyEvent::press(Keysym(0x73), Modifiers::ALT)), t);
        let actions = app.take_actions();
        assert_eq!(actions.len(), 3, "{actions:?}");
        assert!(actions
            .iter()
            .all(|a| a.source == b && a.kind == ActionKind::Clicked));
        assert_eq!(app.focus(), Some(b));
    }

    #[test]
    fn release_outside_does_not_click() {
        let (mut app, _) = app_with(Button::new("OK"));
        press(&mut app, Point::new(10.0, 10.0), true);
        app.handle(Event::PointerMove(Point::new(150.0, 50.0)), Instant::now());
        press(&mut app, Point::new(150.0, 50.0), false);
        assert!(app.take_actions().is_empty());
    }

    #[test]
    fn toggle_buttons_flip() {
        let (mut app, b) = app_with(Button::new("Fett").kind(ButtonKind::Toggle));
        let pos = Point::new(10.0, 10.0);
        press(&mut app, pos, true);
        press(&mut app, pos, false);
        assert_eq!(app.widget::<Button>(b).map(Button::is_checked), Some(true));
        assert_eq!(
            app.take_actions().first().map(|a| a.kind.clone()),
            Some(ActionKind::Toggled(true))
        );
    }

    #[test]
    fn tool_toggles_are_small_unfocusable_and_flip() {
        let (mut app, b) = app_with(Button::tool("view-list").kind(ButtonKind::ToolToggle));
        let r = app.rect(b).unwrap_or_default();
        assert_eq!((r.w, r.h), (24.0, 24.0));
        let pos = Point::new(10.0, 10.0);
        press(&mut app, pos, true);
        press(&mut app, pos, false);
        assert_eq!(app.widget::<Button>(b).map(Button::is_checked), Some(true));
        assert_eq!(app.focus(), None);
        assert_eq!(
            app.take_actions().first().map(|a| a.kind.clone()),
            Some(ActionKind::Toggled(true))
        );
    }
}
