// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Combo boxes: a plastic button showing the chosen item that drops down a
//! list of the others.

use std::time::Instant;

use orbit_i18n::tr;

use crate::app::{Cx, Placement};
use crate::event::{Keysym, MouseButton};
use crate::geom::{IRect, Rect, Size};
use crate::painter::{Align, Direction, Painter};
use crate::speech::Speech;
use crate::theme::{PlasticKind, VisualState};
use crate::widget::{ActionKind, PaintCx, Response, Widget, WidgetEvent, WidgetId};
use crate::widgets::menu::{Menu, MenuCommand, MenuItem};
use crate::widgets::tooltip::grid_up;
use crate::widgets::{Click, Clickable};

/// Width of the arrow part at the right end.
const ARROW_W: f32 = 20.0;

#[derive(Debug, Clone)]
pub struct ComboBox {
    items: Vec<String>,
    selected: Option<usize>,
    click: Clickable,
    popup: Option<WidgetId>,
    width: Option<f32>,
}

impl ComboBox {
    pub fn new<S: AsRef<str>>(items: &[S]) -> Self {
        Self {
            items: items.iter().map(|s| s.as_ref().to_owned()).collect(),
            selected: if items.is_empty() { None } else { Some(0) },
            click: Clickable::default(),
            popup: None,
            width: None,
        }
    }

    pub fn selected(mut self, index: usize) -> Self {
        if index < self.items.len() {
            self.selected = Some(index);
        }
        self
    }

    /// Fixed width instead of the width of the longest item.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    pub fn selection(&self) -> Option<usize> {
        self.selected
    }

    pub fn items(&self) -> &[String] {
        &self.items
    }

    pub fn is_open(&self) -> bool {
        self.popup.is_some()
    }

    pub fn set_items<S: AsRef<str>>(
        &mut self,
        cx: &mut Cx<'_>,
        items: &[S],
        selected: Option<usize>,
    ) {
        self.items = items.iter().map(|s| s.as_ref().to_owned()).collect();
        self.selected = selected.filter(|&i| i < self.items.len());
        cx.request_layout();
    }

    pub fn set_selected(&mut self, cx: &mut Cx<'_>, index: Option<usize>) {
        let index = index.filter(|&i| i < self.items.len());
        if index != self.selected {
            self.selected = index;
            cx.request_paint();
        }
    }

    fn choose(&mut self, cx: &mut Cx<'_>, index: usize) {
        if index < self.items.len() && self.selected != Some(index) {
            self.selected = Some(index);
            cx.request_paint();
            cx.emit(ActionKind::Selected(Some(index)));
        }
    }

    fn open(&mut self, cx: &mut Cx<'_>, keyboard: bool) {
        if self.popup.is_some() || self.items.is_empty() {
            return;
        }
        let items = self
            .items
            .iter()
            .enumerate()
            .map(|(i, text)| {
                // Item texts are shown as they are, not as mnemonics.
                let label = text.replace('&', "&&");
                MenuItem::check(&label, &i.to_string(), self.selected == Some(i))
            })
            .collect();
        let r = cx.rect();
        let mut menu = Menu::new(items).min_width(r.w).keyboard(keyboard);
        if let Some(i) = self.selected {
            menu = menu.highlight(i);
        }
        self.popup = Some(cx.open_popup(Box::new(menu), Placement::Below(r)));
        cx.request_paint();
    }
}

impl Widget for ComboBox {
    fn speech(&self) -> Option<Speech> {
        let state = self.selected.and_then(|i| self.items.get(i));
        let state = state.cloned().unwrap_or_default();
        Some(Speech::new("", tr("Auswahlliste"), state))
    }

    fn measure(&mut self, cx: &mut Cx<'_>, _avail: Size) -> Size {
        let theme = cx.theme().clone();
        let m = &theme.metrics;
        let w = match self.width {
            Some(w) => w,
            None => {
                let text = self
                    .items
                    .iter()
                    .map(|s| cx.text_width(s, theme.fonts.ui).ceil())
                    .fold(0.0, f32::max);
                grid_up(text + m.control_padding + m.spacing + ARROW_W, m.grid)
                    .max(m.button_min_width)
            }
        };
        Size::new(w, m.control_height)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let (pal, m) = (&theme.palette, &theme.metrics);
        let r = cx.rect;
        let mut state: VisualState = self.click.visual(cx.now, cx.disabled);
        state.pressed |= self.popup.is_some();
        let look = theme.plastic(PlasticKind::Button, state);
        p.plastic(r, m.radius, &look);
        // A seam between the text and the arrow, cut into the plastic.
        let d = p.dev(r);
        let h = p.hair();
        let seam = p.dev(Rect::new(r.right() - ARROW_W, r.y, 1.0, r.h)).x;
        let inset = p.px(4.0);
        p.fill_dev(
            IRect::new(seam, d.y + inset, h, d.h - 2 * inset),
            pal.ink.with_alpha(150),
        );
        p.fill_dev(
            IRect::new(seam + h, d.y + inset, h, d.h - 2 * inset),
            pal.white.with_alpha(28),
        );
        let shift = if state.pressed { 1.0 } else { 0.0 };
        let arrow = Rect::new(r.right() - ARROW_W, r.y + shift, ARROW_W, r.h);
        p.arrow(arrow, Direction::Down, 4.0, look.text);
        if let Some(text) = self.selected.and_then(|i| self.items.get(i)) {
            let tr = Rect::new(
                r.x + m.control_padding - 4.0,
                r.y + shift,
                r.w - (m.control_padding - 4.0) - ARROW_W - m.spacing_small,
                r.h,
            );
            p.text_shadowed(
                tr,
                text,
                theme.fonts.ui,
                look.text,
                look.text_shadow,
                Align::Start,
            );
        }
        if cx.focus_visible {
            p.focus_ring(r, m.radius);
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        match event {
            // Combo boxes drop down on press, like menus.
            WidgetEvent::Press {
                button: MouseButton::Left,
                ..
            } => {
                self.open(cx, false);
                Response::Capture
            }
            WidgetEvent::Key(k) if k.pressed && !k.mods.ctrl => {
                let n = self.items.len();
                let next = match k.keysym {
                    Keysym::DOWN if k.mods.alt => {
                        self.open(cx, true);
                        return Response::Handled;
                    }
                    Keysym::SPACE => {
                        self.open(cx, true);
                        return Response::Handled;
                    }
                    Keysym::UP => self.selected.map(|i| i.saturating_sub(1)),
                    Keysym::DOWN => Some(self.selected.map_or(0, |i| (i + 1).min(n - 1))),
                    Keysym::HOME => Some(0),
                    Keysym::END => n.checked_sub(1),
                    _ => return Response::Ignored,
                };
                if let Some(i) = next.filter(|_| n > 0) {
                    self.choose(cx, i);
                }
                Response::Handled
            }
            WidgetEvent::Message(msg) => {
                if let Some(MenuCommand(command)) = msg.downcast_ref::<MenuCommand>() {
                    if let Ok(i) = command.parse::<usize>() {
                        self.choose(cx, i);
                    }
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
                    self.open(cx, true);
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
    use crate::app::App;
    use crate::event::{Event, KeyEvent, Modifiers};
    use crate::geom::Point;
    use crate::layout::{CrossAlign, Flex};
    use crate::theme::Theme;

    fn app_with(combo: ComboBox) -> (App, WidgetId) {
        let mut app = App::new(Theme::default(), Size::new(400.0, 300.0), 1.0)
            .unwrap_or_else(|| panic!("frame"));
        let root = app.add(Flex::column().cross(CrossAlign::Start));
        let c = app.add_child(root, combo);
        app.set_root(root);
        app.render();
        app.set_focus(Some(c));
        (app, c)
    }

    fn key(app: &mut App, sym: Keysym, mods: Modifiers) {
        app.handle(Event::Key(KeyEvent::press(sym, mods)), Instant::now());
    }

    fn selected(app: &App, c: WidgetId) -> Option<usize> {
        app.widget::<ComboBox>(c).and_then(ComboBox::selection)
    }

    #[test]
    fn arrows_change_the_selection_without_opening() {
        let (mut app, c) = app_with(ComboBox::new(&["Liste", "Symbole", "Details"]));
        key(&mut app, Keysym::DOWN, Modifiers::NONE);
        key(&mut app, Keysym::DOWN, Modifiers::NONE);
        key(&mut app, Keysym::DOWN, Modifiers::NONE);
        assert_eq!(selected(&app, c), Some(2));
        key(&mut app, Keysym::HOME, Modifiers::NONE);
        assert_eq!(selected(&app, c), Some(0));
        assert_eq!(app.popup_count(), 0);
        let actions: Vec<_> = app.take_actions().into_iter().map(|a| a.kind).collect();
        assert_eq!(
            actions,
            vec![
                ActionKind::Selected(Some(1)),
                ActionKind::Selected(Some(2)),
                ActionKind::Selected(Some(0)),
            ]
        );
    }

    #[test]
    fn the_list_drops_down_and_picks() {
        let (mut app, c) = app_with(ComboBox::new(&["Liste", "Symbole", "Details"]).selected(1));
        key(&mut app, Keysym::DOWN, Modifiers::ALT);
        assert_eq!(app.popup_count(), 1);
        assert!(app.widget::<ComboBox>(c).is_some_and(ComboBox::is_open));
        key(&mut app, Keysym::DOWN, Modifiers::NONE);
        key(&mut app, Keysym::RETURN, Modifiers::NONE);
        assert_eq!(app.popup_count(), 0);
        assert_eq!(selected(&app, c), Some(2));
        assert!(!app.widget::<ComboBox>(c).is_some_and(ComboBox::is_open));
        // A press opens it again; the list starts below the box.
        let pos = Point::new(10.0, 10.0);
        app.handle(
            Event::PointerButton {
                pos,
                button: MouseButton::Left,
                pressed: true,
            },
            Instant::now(),
        );
        assert_eq!(app.popup_count(), 1);
    }

    #[test]
    fn long_list_keeps_open_and_scrolls_both_ways() {
        use crate::event::ScrollDelta;
        for (down, up, high) in [(100.0, 0.0, true), (100.0, -100.0, false)] {
            let labels: Vec<_> = (0..100).map(|i| i.to_string()).collect();
            let (mut app, c) = app_with(ComboBox::new(&labels));
            let pos = Point::new(12.0, 12.0);
            let click = |app: &mut App| {
                for pressed in [true, false] {
                    app.handle(
                        Event::PointerButton {
                            pos,
                            button: MouseButton::Left,
                            pressed,
                        },
                        Instant::now(),
                    );
                    app.render();
                }
            };
            click(&mut app);
            assert_eq!(app.popup_count(), 1);
            for y in [down, up] {
                app.handle(
                    Event::Scroll {
                        pos,
                        delta: ScrollDelta::Lines { x: 0.0, y },
                    },
                    Instant::now(),
                );
                app.render();
            }
            click(&mut app);
            assert_eq!(app.popup_count(), 0);
            assert_eq!(selected(&app, c).is_some_and(|i| i > 80), high);
        }
    }

    #[test]
    fn a_popup_stays_open_when_its_list_picks() {
        let (mut app, _) = app_with(ComboBox::new(&["Liste"]));
        let at = Placement::At(Point::new(20.0, 20.0));
        let popup = app.open_popup(Flex::column(), at);
        let c = app.add_child(popup, ComboBox::new(&["Bildschirm", "Fenster"]).selected(0));
        app.render();
        app.set_focus(Some(c));
        key(&mut app, Keysym::DOWN, Modifiers::ALT);
        assert_eq!(app.popup_count(), 2);
        key(&mut app, Keysym::DOWN, Modifiers::NONE);
        key(&mut app, Keysym::RETURN, Modifiers::NONE);
        assert_eq!(selected(&app, c), Some(1));
        assert_eq!(app.popup_count(), 1);
    }

    #[test]
    fn ampersands_are_shown_literally() {
        let (mut app, c) = app_with(ComboBox::new(&["Bilder & Musik"]));
        key(&mut app, Keysym::SPACE, Modifiers::NONE);
        let label = app
            .widget::<ComboBox>(c)
            .and_then(|b| b.popup)
            .and_then(|m| app.widget::<Menu>(m))
            .and_then(|m| m.items().first().map(|i| i.label().to_owned()));
        assert_eq!(label.as_deref(), Some("Bilder & Musik"));
    }
}
