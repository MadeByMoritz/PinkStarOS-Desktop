// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Splitters: two panes with a grip between them that the user drags.

use crate::app::Cx;
use crate::event::MouseButton;
use crate::geom::{Point, Rect, Size};
use crate::layout::Axis;
use crate::painter::Painter;
use crate::widget::{ActionKind, CursorShape, PaintCx, Response, Widget, WidgetEvent};

/// Two panes, the first two children, side by side (`Axis::Horizontal`) or
/// one over the other, with a grip between them.
///
/// Dragging the grip moves it and reports the size of the first pane with
/// [`ActionKind::Resized`] on release. When the splitter grows or shrinks
/// the first pane keeps its size and the second takes the difference.
pub struct Splitter {
    axis: Axis,
    /// Size of the first pane; until set, its preferred size.
    first: Option<f32>,
    /// What the first pane really has after the last layout.
    shown: f32,
    /// Shorter than this the splitter shows the second pane alone.
    alone: f32,
    single: bool,
    min: (f32, f32),
    /// Pointer offset into the grip while dragging.
    drag: Option<f32>,
    hover: bool,
    rect: Rect,
    grip: f32,
}

impl Splitter {
    pub fn new(axis: Axis) -> Self {
        Self {
            axis,
            first: None,
            shown: 0.0,
            alone: 0.0,
            single: false,
            min: (48.0, 48.0),
            drag: None,
            hover: false,
            rect: Rect::ZERO,
            grip: 8.0,
        }
    }

    /// Panes side by side.
    pub fn horizontal() -> Self {
        Self::new(Axis::Horizontal)
    }

    /// Panes one over the other.
    pub fn vertical() -> Self {
        Self::new(Axis::Vertical)
    }

    /// Initial size of the first pane.
    pub fn position(mut self, first: f32) -> Self {
        self.first = Some(first);
        self
    }

    /// Smallest sizes of the two panes along the axis.
    pub fn min_sizes(mut self, first: f32, second: f32) -> Self {
        self.min = (first.max(0.0), second.max(0.0));
        self
    }

    /// Leaves the first pane out while the splitter is shorter than
    /// `length`.
    pub fn single_below(mut self, length: f32) -> Self {
        self.alone = length;
        self
    }

    /// Chosen size of the first pane, also while there is no room for it.
    pub fn first_size(&self) -> f32 {
        self.first.unwrap_or(0.0)
    }

    /// Move the grip; reports nothing.
    pub fn set_position(&mut self, cx: &mut Cx<'_>, first: f32) {
        self.first = Some(first);
        cx.request_layout();
        cx.request_paint();
    }

    /// The grip in window coordinates.
    pub fn grip_rect(&self) -> Rect {
        if self.single {
            return Rect::ZERO;
        }
        let at = self.shown;
        let r = self.rect;
        match self.axis {
            Axis::Horizontal => Rect::new(r.x + at, r.y, self.grip, r.h),
            Axis::Vertical => Rect::new(r.x, r.y + at, r.w, self.grip),
        }
    }

    fn along(&self, s: Size) -> f32 {
        match self.axis {
            Axis::Horizontal => s.w,
            Axis::Vertical => s.h,
        }
    }

    fn coord(&self, p: Point) -> f32 {
        match self.axis {
            Axis::Horizontal => p.x,
            Axis::Vertical => p.y,
        }
    }

    fn start(&self, r: Rect) -> f32 {
        self.coord(Point::new(r.x, r.y))
    }

    /// The first pane size kept within the minimum sizes; when both do not
    /// fit the first pane gives way.
    fn clamped(&self, first: f32, total: f32) -> f32 {
        let room = (total - self.grip).max(0.0);
        let most = (room - self.min.1).max(0.0);
        first.min(most).max(self.min.0.min(most)).round()
    }
}

impl Widget for Splitter {
    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        self.grip = cx.theme().metrics.splitter;
        let kids = cx.children();
        let a = kids.first().map_or(Size::ZERO, |&c| cx.measure(c, avail));
        let b = kids.get(1).map_or(Size::ZERO, |&c| cx.measure(c, avail));
        let first = self.first.unwrap_or(self.along(a)).max(self.min.0);
        let second = self.along(b).max(self.min.1);
        match self.axis {
            Axis::Horizontal => Size::new(first + self.grip + second, a.h.max(b.h)),
            Axis::Vertical => Size::new(a.w.max(b.w), first + self.grip + second),
        }
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        self.grip = cx.theme().metrics.splitter;
        self.rect = rect;
        let kids = cx.children();
        let total = self.along(rect.size());
        self.single = total < self.alone;
        if let Some(&c) = kids.first() {
            if self.alone > 0.0 {
                cx.set_hidden(c, self.single);
            }
        }
        if self.single {
            if let Some(&c) = kids.get(1) {
                cx.place(c, rect);
            }
            return;
        }
        let wanted = match self.first {
            Some(f) => f,
            None => {
                let a = kids
                    .first()
                    .map_or(Size::ZERO, |&c| cx.measure(c, rect.size()));
                self.along(a)
            }
        };
        self.first = Some(wanted);
        let first = self.clamped(wanted, total);
        self.shown = first;
        let second = (total - first - self.grip).max(0.0);
        let (a, b) = match self.axis {
            Axis::Horizontal => (
                Rect::new(rect.x, rect.y, first, rect.h),
                Rect::new(rect.x + first + self.grip, rect.y, second, rect.h),
            ),
            Axis::Vertical => (
                Rect::new(rect.x, rect.y, rect.w, first),
                Rect::new(rect.x, rect.y + first + self.grip, rect.w, second),
            ),
        };
        for (i, c) in kids.into_iter().enumerate() {
            let r = match i {
                0 => a,
                1 => b,
                // Only two panes; more children stay out of sight.
                _ => Rect::ZERO,
            };
            cx.place(c, r);
        }
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let pal = &p.theme().palette;
        let g = self.grip_rect();
        if (self.hover || self.drag.is_some()) && !cx.disabled {
            p.fill_rect(g, pal.hover);
        }
        if self.single {
            return;
        }
        p.grip(g, self.axis == Axis::Horizontal);
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        match event {
            WidgetEvent::PointerMove(pos) => {
                if let Some(off) = self.drag {
                    let start = self.start(self.rect);
                    let total = self.along(self.rect.size());
                    let first = self.clamped(self.coord(pos) - off - start, total);
                    if first != self.shown || Some(first) != self.first {
                        self.first = Some(first);
                        self.shown = first;
                        cx.request_layout();
                        cx.request_paint();
                    }
                } else {
                    let hover = self.grip_rect().contains(pos);
                    if hover != self.hover {
                        self.hover = hover;
                        cx.request_paint();
                    }
                }
                Response::Handled
            }
            WidgetEvent::PointerLeave => {
                if self.hover && self.drag.is_none() {
                    self.hover = false;
                    cx.request_paint();
                }
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                ..
            } => {
                let g = self.grip_rect();
                if !g.contains(pos) {
                    return Response::Ignored;
                }
                self.drag = Some(self.coord(pos) - self.start(g));
                cx.request_paint();
                Response::Capture
            }
            WidgetEvent::Release {
                button: MouseButton::Left,
                inside,
                ..
            } => {
                if self.drag.take().is_some() {
                    self.hover = inside && self.hover;
                    cx.emit(ActionKind::Resized(self.first_size()));
                    cx.request_paint();
                }
                Response::Handled
            }
            _ => Response::Ignored,
        }
    }

    fn cursor(&self, pos: Point) -> CursorShape {
        if self.drag.is_some() || self.grip_rect().contains(pos) {
            match self.axis {
                Axis::Horizontal => CursorShape::ResizeHorizontal,
                Axis::Vertical => CursorShape::ResizeVertical,
            }
        } else {
            CursorShape::Default
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::event::Event;
    use crate::layout::Flex;
    use crate::widget::WidgetId;
    use crate::widgets::testkit::{app_with, drag, kinds, Clock};

    fn setup(splitter: Splitter) -> (App, WidgetId, [WidgetId; 2]) {
        let (mut app, id) = app_with(splitter, Size::new(400.0, 200.0));
        let a = app.add_child(id, Flex::column());
        let b = app.add_child(id, Flex::column());
        app.render();
        (app, id, [a, b])
    }

    fn rect(app: &App, id: WidgetId) -> Rect {
        app.rect(id).unwrap_or_else(|| panic!("no rect"))
    }

    #[test]
    fn dragging_the_grip_resizes_the_panes() {
        let (mut app, id, [a, b]) = setup(Splitter::horizontal().position(120.0));
        let mut t = Clock::new();
        assert_eq!(rect(&app, a), Rect::new(0.0, 0.0, 120.0, 200.0));
        assert_eq!(rect(&app, b), Rect::new(128.0, 0.0, 272.0, 200.0));
        app.handle(Event::PointerMove(Point::new(125.0, 50.0)), t.tick());
        assert_eq!(app.cursor(), CursorShape::ResizeHorizontal);
        drag(
            &mut app,
            Point::new(125.0, 50.0),
            Point::new(205.0, 90.0),
            t.tick(),
        );
        assert_eq!(kinds(&mut app), [ActionKind::Resized(200.0)]);
        assert_eq!(rect(&app, a).w, 200.0);
        assert_eq!(rect(&app, b), Rect::new(208.0, 0.0, 192.0, 200.0));
        let first = app.widget::<Splitter>(id).map(Splitter::first_size);
        assert_eq!(first, Some(200.0));
    }

    #[test]
    fn panes_keep_their_minimum_sizes() {
        let splitter = Splitter::vertical().position(60.0).min_sizes(40.0, 80.0);
        let (mut app, _, [a, b]) = setup(splitter);
        let mut t = Clock::new();
        assert_eq!(rect(&app, b).y, 68.0);
        drag(
            &mut app,
            Point::new(200.0, 64.0),
            Point::new(200.0, 0.0),
            t.tick(),
        );
        assert_eq!(rect(&app, a).h, 40.0);
        drag(
            &mut app,
            Point::new(200.0, 44.0),
            Point::new(200.0, 400.0),
            t.tick(),
        );
        assert_eq!(rect(&app, a).h, 112.0);
        assert_eq!(rect(&app, b).h, 80.0);
        assert_eq!(
            kinds(&mut app),
            [ActionKind::Resized(40.0), ActionKind::Resized(112.0)]
        );
    }

    #[test]
    fn the_second_pane_takes_window_resizes() {
        let (mut app, _, [a, b]) = setup(Splitter::horizontal().position(150.0));
        let mut t = Clock::new();
        app.handle(Event::Resize { w: 600.0, h: 200.0 }, t.tick());
        app.render();
        assert_eq!(rect(&app, a).w, 150.0);
        assert_eq!(rect(&app, b).w, 442.0);
        // Too narrow for both minimums: the first pane gives way.
        app.handle(Event::Resize { w: 120.0, h: 200.0 }, t.tick());
        app.render();
        assert_eq!(rect(&app, a).w, 64.0);
        assert_eq!(rect(&app, b).w, 48.0);
        // With room again it gets back what it had.
        app.handle(Event::Resize { w: 600.0, h: 200.0 }, t.tick());
        app.render();
        assert_eq!(rect(&app, a).w, 150.0);
    }

    #[test]
    fn a_short_splitter_shows_the_second_pane_alone() {
        let splitter = Splitter::horizontal().position(150.0).single_below(360.0);
        let (mut app, _, [a, b]) = setup(splitter);
        let mut t = Clock::new();
        assert_eq!(rect(&app, a).w, 150.0);
        app.handle(Event::Resize { w: 300.0, h: 200.0 }, t.tick());
        app.render();
        assert_eq!(rect(&app, b), Rect::new(0.0, 0.0, 300.0, 200.0));
        assert!(app.props(a).is_some_and(|p| p.hidden));
        app.handle(Event::Resize { w: 400.0, h: 200.0 }, t.tick());
        app.render();
        app.render();
        assert_eq!(rect(&app, a).w, 150.0);
        assert!(app.props(a).is_some_and(|p| !p.hidden));
    }
}
