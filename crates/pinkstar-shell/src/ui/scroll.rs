// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! A vertical scroll container for lists whose rows are replaced often
//! (start menu). Unlike the kit's scroll area it lays its child out on
//! every layout pass, so new rows in a column of unchanged size are placed
//! too.

use std::time::Instant;

use pinkstar_kit::geom::{Rect, Size};
use pinkstar_kit::painter::Painter;
use pinkstar_kit::widget::{PaintCx, Response, WidgetEvent};
use pinkstar_kit::widgets::Scroller;
use pinkstar_kit::{Cx, Widget};

#[derive(Debug, Default)]
pub struct ScrollColumn {
    scroller: Scroller,
}

impl ScrollColumn {
    pub fn new() -> Self {
        Self {
            scroller: Scroller::vertical(),
        }
    }

    fn content(cx: &mut Cx<'_>, width: f32) -> Size {
        match cx.children().first() {
            Some(&c) => cx.measure(c, Size::new(width, f32::INFINITY)),
            None => Size::ZERO,
        }
    }

    fn place_child(&self, cx: &mut Cx<'_>) {
        let Some(&child) = cx.children().first() else {
            return;
        };
        let view = self.scroller.view();
        let off = self.scroller.offset(cx.now());
        let h = Self::content(cx, view.w).h.max(view.h);
        cx.place(child, Rect::new(view.x, view.y - off.y, view.w, h));
    }
}

impl Widget for ScrollColumn {
    fn measure(&mut self, _cx: &mut Cx<'_>, avail: Size) -> Size {
        avail
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        let content = Self::content(cx, rect.w);
        let view = self.scroller.set_geometry(cx, rect, content);
        if view.w < rect.w {
            let content = Self::content(cx, view.w);
            self.scroller.set_geometry(cx, rect, content);
        }
        cx.set_clip(Some(self.scroller.view()));
        self.place_child(cx);
    }

    fn paint(&mut self, _p: &mut Painter<'_>, _cx: &PaintCx) {}

    fn paint_over(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        self.scroller.paint(p, cx.now, cx.disabled);
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        if let WidgetEvent::EnsureVisible(r) = event {
            let view = self.scroller.view();
            let off = self.scroller.target();
            let local = Rect::new(r.x - view.x, r.y - view.y + off.y, r.w, r.h);
            if self.scroller.ensure_visible(cx, local.inflate(4.0), true) {
                cx.request_layout();
            }
            return Response::Handled;
        }
        let response = self.scroller.event(cx, &event);
        if response.is_some() {
            cx.request_layout();
        }
        response.unwrap_or(Response::Ignored)
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        let running = self.scroller.animate(cx, now);
        cx.request_layout();
        running
    }
}
