// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The root of the window: tab bar on top, the selected terminal in the
//! middle, the search bar below.

use pinkstar_kit::app::Cx;
use pinkstar_kit::event::Keysym;
use pinkstar_kit::geom::{Rect, Size};
use pinkstar_kit::painter::Painter;
use pinkstar_kit::widget::{PaintCx, Response, Widget, WidgetEvent, WidgetId};
use pinkstar_kit::ActionKind;

use crate::keymap::shortcut;

/// Command the shell sends when Escape reaches it while the search bar
/// is open.
pub const SEARCH_CLOSE: &str = "search:close";

#[derive(Debug, Default)]
pub struct Shell {
    tab_bar: Option<WidgetId>,
    search_bar: Option<WidgetId>,
    active: Option<WidgetId>,
    show_tabs: bool,
    show_search: bool,
}

impl Shell {
    pub fn new() -> Shell {
        Shell::default()
    }

    pub fn set_bars(&mut self, tab_bar: WidgetId, search_bar: WidgetId) {
        self.tab_bar = Some(tab_bar);
        self.search_bar = Some(search_bar);
    }

    /// The terminal to show; all other terminals are hidden.
    pub fn set_active(&mut self, cx: &mut Cx<'_>, view: Option<WidgetId>) {
        if self.active != view {
            self.active = view;
            cx.request_layout();
        }
    }

    pub fn show_tabs(&mut self, cx: &mut Cx<'_>, show: bool) {
        if self.show_tabs != show {
            self.show_tabs = show;
            cx.request_layout();
        }
    }

    pub fn show_search(&mut self, cx: &mut Cx<'_>, show: bool) {
        if self.show_search != show {
            self.show_search = show;
            cx.request_layout();
        }
    }

    pub fn search_shown(&self) -> bool {
        self.show_search
    }
}

impl Widget for Shell {
    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let mut size = Size::new(0.0, 0.0);
        for child in cx.children() {
            let shown = (Some(child) == self.tab_bar && self.show_tabs)
                || (Some(child) == self.search_bar && self.show_search)
                || Some(child) == self.active;
            if shown {
                let s = cx.measure_hidden(child, Size::new(avail.w, f32::INFINITY));
                size.w = size.w.max(s.w);
                size.h += s.h;
            }
        }
        Size::new(
            if avail.w.is_finite() { avail.w } else { size.w },
            if avail.h.is_finite() { avail.h } else { size.h },
        )
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        let mut top = rect.y;
        let mut bottom = rect.bottom();
        let bars = [
            (self.tab_bar, self.show_tabs, true),
            (self.search_bar, self.show_search, false),
        ];
        for (bar, show, at_top) in bars {
            let Some(bar) = bar else {
                continue;
            };
            cx.set_hidden(bar, !show);
            if !show {
                cx.place(bar, Rect::new(rect.x, rect.y, 0.0, 0.0));
                continue;
            }
            let h = cx
                .measure(bar, Size::new(rect.w, f32::INFINITY))
                .h
                .min(rect.h / 2.0);
            if at_top {
                cx.place(bar, Rect::new(rect.x, top, rect.w, h));
                top += h;
            } else {
                bottom -= h;
                cx.place(bar, Rect::new(rect.x, bottom, rect.w, h));
            }
        }
        for child in cx.children() {
            if Some(child) == self.tab_bar || Some(child) == self.search_bar {
                continue;
            }
            let shown = Some(child) == self.active;
            cx.set_hidden(child, !shown);
            if shown {
                cx.place(
                    child,
                    Rect::new(rect.x, top, rect.w, (bottom - top).max(0.0)),
                );
            } else {
                cx.place(child, Rect::new(rect.x, top, 0.0, 0.0));
            }
        }
    }

    fn paint(&mut self, _p: &mut Painter<'_>, _cx: &PaintCx) {}

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        // Keys the search field did not use: window shortcuts work from
        // there too, and Escape closes the bar.
        let WidgetEvent::Key(key) = event else {
            return Response::Ignored;
        };
        if !key.pressed {
            return Response::Ignored;
        }
        if let Some(command) = shortcut(&key) {
            cx.emit(ActionKind::Menu(command.id().to_owned()));
            return Response::Handled;
        }
        if key.keysym == Keysym::ESCAPE && self.show_search {
            cx.emit(ActionKind::Menu(SEARCH_CLOSE.to_owned()));
            return Response::Handled;
        }
        Response::Ignored
    }
}
