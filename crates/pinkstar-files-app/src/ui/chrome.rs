// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The frame of the main window: a root that turns unhandled keys into
//! commands, and a menu bar whose menus can be replaced.

use std::time::Instant;

use pinkstar_kit::geom::{Point, Rect, Size};
use pinkstar_kit::painter::Painter;
use pinkstar_kit::widget::{CursorShape, DragPayload, PaintCx, Response};
use pinkstar_kit::widgets::MenuBar;
use pinkstar_kit::{ActionKind, Cx, Widget, WidgetEvent};

use super::keys;

/// Holds the window content. Keys nobody else wanted bubble up to here
/// and leave as [`ActionKind::Menu`] commands.
#[derive(Debug, Default)]
pub struct Root;

impl Widget for Root {
    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        match cx.children().first() {
            Some(&c) => cx.measure(c, avail),
            None => Size::ZERO,
        }
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        for c in cx.children() {
            cx.place(c, rect);
        }
    }

    fn paint(&mut self, _p: &mut Painter<'_>, _cx: &PaintCx) {}

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        let WidgetEvent::Key(k) = event else {
            return Response::Ignored;
        };
        match keys::command(&k) {
            Some(cmd) => {
                cx.emit(ActionKind::Menu(cmd.to_owned()));
                Response::Handled
            }
            None => Response::Ignored,
        }
    }
}

/// A [`MenuBar`] whose menus follow the state of the window: entries are
/// enabled, checked and labelled anew whenever something changes. A
/// replacement waits while a menu is open, so it does not change under
/// the pointer.
#[derive(Debug)]
pub struct DynMenuBar {
    inner: MenuBar,
    pending: Option<MenuBar>,
}

impl DynMenuBar {
    pub fn new(bar: MenuBar) -> Self {
        Self {
            inner: bar,
            pending: None,
        }
    }

    pub fn set(&mut self, cx: &mut Cx<'_>, bar: MenuBar) {
        if self.inner.open_menu().is_some() {
            self.pending = Some(bar);
        } else {
            self.inner = bar;
            cx.request_layout();
        }
    }
}

impl Widget for DynMenuBar {
    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        self.inner.measure(cx, avail)
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        self.inner.layout(cx, rect);
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        self.inner.paint(p, cx);
    }

    fn paint_over(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        self.inner.paint_over(p, cx);
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        let r = self.inner.event(cx, event);
        if self.inner.open_menu().is_none() {
            if let Some(bar) = self.pending.take() {
                self.inner = bar;
                cx.request_layout();
            }
        }
        r
    }

    fn focusable(&self) -> bool {
        self.inner.focusable()
    }

    fn has_mnemonic(&self, c: char) -> bool {
        self.inner.has_mnemonic(c)
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        self.inner.animate(cx, now)
    }

    fn accepts_drop(&self, payload: &DragPayload) -> bool {
        self.inner.accepts_drop(payload)
    }

    fn cursor(&self, pos: Point) -> CursorShape {
        self.inner.cursor(pos)
    }

    fn shows_mnemonics(&self) -> bool {
        self.inner.shows_mnemonics()
    }

    fn ime_cursor(&self) -> Option<Rect> {
        self.inner.ime_cursor()
    }
}
