// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The scrolled viewport of a page.
//!
//! The kit's `ScrollArea` places its child only when the child's rectangle
//! changes. A page that is shorter than the window keeps its rectangle
//! while rows are added, shown or hidden inside it, so those changes were
//! never laid out. This viewport places its child on every layout pass and
//! otherwise works the same, on top of the kit's `Scroller`.

use std::time::Instant;

use pinkstar_kit::app::Cx;
use pinkstar_kit::geom::{Rect, Size};
use pinkstar_kit::painter::Painter;
use pinkstar_kit::widget::{PaintCx, Response, Widget, WidgetEvent};
use pinkstar_kit::widgets::Scroller;

#[derive(Debug, Clone)]
pub struct PageScroll {
    scroller: Scroller,
    /// Size of the child at the last layout.
    content: Size,
}

impl Default for PageScroll {
    fn default() -> Self {
        Self::new()
    }
}

impl PageScroll {
    /// The child is fitted to the width and scrolls up and down.
    pub fn new() -> Self {
        Self {
            scroller: Scroller::vertical(),
            content: Size::ZERO,
        }
    }

    fn measure_child(&self, cx: &mut Cx<'_>, width: f32) -> Size {
        match cx.children().first() {
            Some(&child) => cx.measure(child, Size::new(width, f32::INFINITY)),
            None => Size::ZERO,
        }
    }

    /// Where the child goes: the viewport moved by the scroll offset, at
    /// least as large as the viewport.
    fn child_rect(&self, now: Instant) -> Rect {
        let view = self.scroller.view();
        let off = self.scroller.offset(now);
        Rect::new(
            view.x - off.x,
            view.y - off.y,
            self.content.w.max(view.w),
            self.content.h.max(view.h),
        )
    }

    fn place_child(&mut self, cx: &mut Cx<'_>, always: bool) {
        let Some(&child) = cx.children().first() else {
            return;
        };
        let r = self.child_rect(cx.now());
        if always || cx.child_rect(child) != r {
            cx.place(child, r);
        }
    }
}

impl Widget for PageScroll {
    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let content = self.measure_child(cx, avail.w);
        let bar = cx.theme().metrics.scrollbar;
        Size::new((content.w + bar).min(avail.w), content.h.min(avail.h))
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        let mut content = self.measure_child(cx, rect.w);
        let view = self.scroller.set_geometry(cx, rect, content);
        if view.w < rect.w {
            // The bar took room: fit the child to what is left.
            content = self.measure_child(cx, view.w);
            self.scroller.set_geometry(cx, rect, content);
        }
        self.content = content;
        cx.set_clip(Some(self.scroller.view()));
        self.place_child(cx, true);
    }

    fn paint(&mut self, _p: &mut Painter<'_>, _cx: &PaintCx) {}

    fn paint_over(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        self.scroller.paint(p, cx.now, cx.disabled);
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        if let WidgetEvent::EnsureVisible(r) = event {
            let view = self.scroller.view();
            let off = self.scroller.target();
            let local = Rect::new(r.x - view.x + off.x, r.y - view.y + off.y, r.w, r.h);
            if self.scroller.ensure_visible(cx, local.inflate(4.0), true) {
                self.place_child(cx, false);
            }
            return Response::Handled;
        }
        let response = self.scroller.event(cx, &event);
        self.place_child(cx, false);
        response.unwrap_or(Response::Ignored)
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        let running = self.scroller.animate(cx, now);
        self.place_child(cx, false);
        running
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinkstar_kit::layout::{Flex, Spacer};
    use pinkstar_kit::theme::Theme;
    use pinkstar_kit::App;

    fn app() -> (App, pinkstar_kit::WidgetId) {
        let mut app = App::new(Theme::default(), Size::new(200.0, 300.0), 1.0)
            .unwrap_or_else(|| panic!("frame"));
        let area = app.add(PageScroll::new());
        let col = app.add_child(area, Flex::column());
        app.add_child(col, Spacer::new(50.0, 40.0));
        app.set_root(area);
        app.render();
        (app, col)
    }

    #[test]
    fn rows_added_to_a_short_page_are_laid_out() {
        let (mut app, col) = app();
        // The page is shorter than the window before and after, so its own
        // rectangle stays the same.
        let before = app.rect(col);
        let late = app.add_child(col, Spacer::new(50.0, 30.0));
        app.render();
        assert_eq!(app.rect(col), before);
        let r = app.rect(late).unwrap_or_default();
        assert_eq!((r.y, r.h), (40.0, 30.0));
    }

    #[test]
    fn tall_pages_get_room_beside_the_bar() {
        let (mut app, col) = app();
        app.add_child(col, Spacer::new(50.0, 900.0));
        app.render();
        let r = app.rect(col).unwrap_or_default();
        assert_eq!(r.h, 940.0);
        assert!(r.w < 200.0);
    }
}
