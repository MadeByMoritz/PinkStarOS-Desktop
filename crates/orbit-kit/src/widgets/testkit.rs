// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Helpers for driving an [`App`] in widget tests.

use std::time::{Duration, Instant};

use crate::app::App;
use crate::event::{Event, KeyEvent, Keysym, Modifiers, MouseButton};
use crate::geom::{Point, Size};
use crate::layout::Flex;
use crate::theme::Theme;
use crate::widget::{ActionKind, Widget, WidgetId};

/// A window of `size` whose root column holds `widget` stretched over the
/// whole window, laid out and focused.
pub fn app_with(widget: impl Widget, size: Size) -> (App, WidgetId) {
    let mut app = App::new(Theme::default(), size, 1.0).unwrap_or_else(|| panic!("frame"));
    let root = app.add(Flex::column());
    let w = app.add_child(root, widget);
    app.update_props(w, |p| p.flex = 1.0);
    app.set_root(root);
    app.render();
    app.set_focus(Some(w));
    (app, w)
}

/// Test time: every event happens a little after the previous one, far
/// enough apart that two clicks never count as a double click unless asked.
pub struct Clock(Instant);

impl Clock {
    pub fn new() -> Self {
        Self(Instant::now())
    }

    pub fn tick(&mut self) -> Instant {
        self.0 += Duration::from_millis(500);
        self.0
    }

    /// A moment shortly after the last one, for double clicks.
    pub fn soon(&mut self) -> Instant {
        self.0 += Duration::from_millis(50);
        self.0
    }
}

pub fn button(app: &mut App, pos: Point, button: MouseButton, pressed: bool, now: Instant) {
    app.handle(
        Event::PointerButton {
            pos,
            button,
            pressed,
        },
        now,
    );
}

pub fn click(app: &mut App, pos: Point, now: Instant) {
    app.handle(Event::PointerMove(pos), now);
    button(app, pos, MouseButton::Left, true, now);
    button(app, pos, MouseButton::Left, false, now);
}

/// A click with modifiers held.
pub fn click_with(app: &mut App, pos: Point, mods: Modifiers, now: Instant) {
    app.handle(Event::Modifiers(mods), now);
    click(app, pos, now);
    app.handle(Event::Modifiers(Modifiers::NONE), now);
}

/// Press at `from`, move to `to` in a few steps and release there.
pub fn drag(app: &mut App, from: Point, to: Point, now: Instant) {
    app.handle(Event::PointerMove(from), now);
    button(app, from, MouseButton::Left, true, now);
    for k in 1..=4 {
        let t = k as f32 / 4.0;
        let p = Point::new(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
        app.handle(Event::PointerMove(p), now);
    }
    button(app, to, MouseButton::Left, false, now);
}

pub fn key(app: &mut App, k: Keysym, mods: Modifiers, now: Instant) {
    app.handle(Event::Key(KeyEvent::press(k, mods)), now);
    let mut up = KeyEvent::press(k, mods);
    up.pressed = false;
    app.handle(Event::Key(up), now);
}

pub fn typed(app: &mut App, s: &str, now: Instant) {
    for c in s.chars() {
        app.handle(Event::Key(KeyEvent::typed(c)), now);
    }
}

pub fn kinds(app: &mut App) -> Vec<ActionKind> {
    app.take_actions().into_iter().map(|a| a.kind).collect()
}
