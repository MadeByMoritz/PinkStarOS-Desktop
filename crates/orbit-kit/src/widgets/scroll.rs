// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Scroll bars and the scroll area.
//!
//! [`Scroller`] keeps the offsets, paints the bars and handles the wheel,
//! the arrows, the track and the thumb. Lists, trees and the text area embed
//! it and paint only their visible part; [`ScrollArea`] wraps any widget.

use std::time::{Duration, Instant};

use crate::anim::Anim;
use crate::app::Cx;
use crate::event::{MouseButton, ScrollDelta};
use crate::geom::{Point, Rect, Size};
use crate::painter::{Direction, Painter};
use crate::theme::{PlasticKind, VisualState};
use crate::widget::{PaintCx, Response, Widget, WidgetEvent};

/// Whether an axis may get a scroll bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScrollPolicy {
    /// A bar appears when the content does not fit.
    #[default]
    Auto,
    /// The content is fitted to the view on this axis.
    Never,
}

/// Held arrows repeat after this delay ...
const REPEAT_DELAY: Duration = Duration::from_millis(400);
/// ... at this interval.
const REPEAT_INTERVAL: Duration = Duration::from_millis(50);

const H: usize = 0;
const V: usize = 1;

/// A part of a scroll bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarPart {
    Back,
    Forward,
    TrackBack,
    TrackForward,
    Thumb,
}

#[derive(Debug, Clone, Copy)]
struct Bar {
    pos: Anim,
    content: f32,
    view: f32,
    shown: bool,
    policy: ScrollPolicy,
}

impl Bar {
    fn new(policy: ScrollPolicy) -> Self {
        Self {
            pos: Anim::new(0.0),
            content: 0.0,
            view: 0.0,
            shown: false,
            policy,
        }
    }

    fn max(&self) -> f32 {
        (self.content - self.view).max(0.0)
    }
}

/// A pressed bar part.
#[derive(Debug, Clone, Copy)]
struct Held {
    axis: usize,
    part: BarPart,
    /// Pointer distance from the thumb start when the thumb was grabbed.
    grab: f32,
    pointer: Point,
    next: Instant,
}

/// Offsets and scroll bars of a scrolling widget.
#[derive(Debug, Clone)]
pub struct Scroller {
    bars: [Bar; 2],
    rect: Rect,
    view: Rect,
    scale: f32,
    thickness: f32,
    hover: Option<(usize, BarPart)>,
    held: Option<Held>,
}

impl Default for Scroller {
    fn default() -> Self {
        Self::new(ScrollPolicy::Auto, ScrollPolicy::Auto)
    }
}

/// Start and length of a thumb on a track.
fn thumb_span(
    track_start: f32,
    track_len: f32,
    view: f32,
    content: f32,
    pos: f32,
    min: f32,
) -> (f32, f32) {
    if content <= 0.0 || track_len <= 0.0 {
        return (track_start, 0.0);
    }
    let len = (track_len * view / content).clamp(min.min(track_len), track_len);
    let max = (content - view).max(0.0);
    let t = if max > 0.0 {
        (pos / max).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (track_start + ((track_len - len) * t).round(), len.round())
}

impl Scroller {
    pub fn new(horizontal: ScrollPolicy, vertical: ScrollPolicy) -> Self {
        Self {
            bars: [Bar::new(horizontal), Bar::new(vertical)],
            rect: Rect::ZERO,
            view: Rect::ZERO,
            scale: 1.0,
            thickness: 16.0,
            hover: None,
            held: None,
        }
    }

    /// Scrolls up and down only.
    pub fn vertical() -> Self {
        Self::new(ScrollPolicy::Never, ScrollPolicy::Auto)
    }

    /// Lay the bars out for a widget at `rect` with `content` to show and
    /// return the viewport. A bar appears when the content does not fit;
    /// since a bar takes room from the other axis, both are decided
    /// together.
    pub fn set_geometry(&mut self, cx: &Cx<'_>, rect: Rect, content: Size) -> Rect {
        let bar = cx.theme().metrics.scrollbar;
        self.thickness = bar;
        self.scale = cx.scale();
        let can = |a: usize| self.bars[a].policy == ScrollPolicy::Auto;
        let mut show_v = can(V) && content.h > rect.h;
        let mut show_h = can(H) && content.w > rect.w - if show_v { bar } else { 0.0 };
        if show_h && !show_v {
            show_v = can(V) && content.h > rect.h - bar;
        }
        if show_v && !show_h {
            show_h = can(H) && content.w > rect.w - bar;
        }
        self.rect = rect;
        self.view = Rect::new(
            rect.x,
            rect.y,
            (rect.w - if show_v { bar } else { 0.0 }).max(0.0),
            (rect.h - if show_h { bar } else { 0.0 }).max(0.0),
        );
        let sizes = [
            (content.w, self.view.w, show_h),
            (content.h, self.view.h, show_v),
        ];
        for (b, (content, view, shown)) in self.bars.iter_mut().zip(sizes) {
            b.content = content;
            b.view = view;
            b.shown = shown;
            let max = b.max();
            if b.pos.target() > max {
                b.pos.jump(max);
            }
        }
        self.view
    }

    pub fn view(&self) -> Rect {
        self.view
    }

    /// Current offset, snapped to device pixels so content never lands
    /// between pixels while it glides.
    pub fn offset(&self, now: Instant) -> Point {
        let s = self.scale.max(0.01);
        let snap = |v: f32| (v * s).round() / s;
        Point::new(
            snap(self.bars[H].pos.value(now)),
            snap(self.bars[V].pos.value(now)),
        )
    }

    /// Where the offset is heading.
    pub fn target(&self) -> Point {
        Point::new(self.bars[H].pos.target(), self.bars[V].pos.target())
    }

    pub fn max(&self) -> Point {
        Point::new(self.bars[H].max(), self.bars[V].max())
    }

    /// Whether a bar is shown on the vertical (or horizontal) axis.
    pub fn has_bar(&self, vertical: bool) -> bool {
        self.bars[usize::from(vertical)].shown
    }

    fn set_axis(&mut self, cx: &mut Cx<'_>, axis: usize, to: f32, glide: bool) -> bool {
        let bar = &mut self.bars[axis];
        let to = to.clamp(0.0, bar.max()).round();
        let duration = if glide {
            cx.theme().fast()
        } else {
            Duration::ZERO
        };
        if !bar.pos.set(to, cx.now(), duration) {
            return false;
        }
        if glide {
            cx.animate();
        }
        cx.request_paint();
        true
    }

    /// Scroll to an offset; `glide` animates. Returns whether it moved.
    pub fn scroll_to(&mut self, cx: &mut Cx<'_>, to: Point, glide: bool) -> bool {
        let x = self.set_axis(cx, H, to.x, glide);
        let y = self.set_axis(cx, V, to.y, glide);
        x || y
    }

    pub fn scroll_by(&mut self, cx: &mut Cx<'_>, delta: Point, glide: bool) -> bool {
        let t = self.target();
        self.scroll_to(cx, Point::new(t.x + delta.x, t.y + delta.y), glide)
    }

    /// Scroll the least distance that shows `r` (content coordinates).
    pub fn ensure_visible(&mut self, cx: &mut Cx<'_>, r: Rect, glide: bool) -> bool {
        let t = self.target();
        let fit = |pos: f32, start: f32, len: f32, view: f32| {
            if start < pos || len > view {
                start
            } else if start + len > pos + view {
                start + len - view
            } else {
                pos
            }
        };
        let to = Point::new(
            fit(t.x, r.x, r.w, self.view.w),
            fit(t.y, r.y, r.h, self.view.h),
        );
        self.scroll_to(cx, to, glide)
    }

    fn bar_rect(&self, axis: usize) -> Rect {
        let (r, v, b) = (self.rect, self.view, self.thickness);
        if axis == V {
            Rect::new(v.right(), r.y, b, v.h)
        } else {
            Rect::new(r.x, v.bottom(), v.w, b)
        }
    }

    /// Arrow buttons and the track between them.
    fn parts(&self, axis: usize) -> (Rect, Rect, Rect) {
        let r = self.bar_rect(axis);
        let b = self.thickness;
        if axis == V {
            let back = Rect::new(r.x, r.y, r.w, b.min(r.h / 2.0));
            let fwd = Rect::new(r.x, r.bottom() - back.h, r.w, back.h);
            (
                back,
                fwd,
                Rect::new(r.x, back.bottom(), r.w, (r.h - 2.0 * back.h).max(0.0)),
            )
        } else {
            let back = Rect::new(r.x, r.y, b.min(r.w / 2.0), r.h);
            let fwd = Rect::new(r.right() - back.w, r.y, back.w, r.h);
            (
                back,
                fwd,
                Rect::new(back.right(), r.y, (r.w - 2.0 * back.w).max(0.0), r.h),
            )
        }
    }

    fn thumb(&self, axis: usize, now: Instant) -> Option<Rect> {
        let (_, _, track) = self.parts(axis);
        let bar = &self.bars[axis];
        let min = self.thickness * 1.5;
        if axis == V {
            if track.h < min {
                return None;
            }
            let (y, h) = thumb_span(
                track.y,
                track.h,
                bar.view,
                bar.content,
                bar.pos.value(now),
                min,
            );
            Some(Rect::new(track.x, y, track.w, h))
        } else {
            if track.w < min {
                return None;
            }
            let (x, w) = thumb_span(
                track.x,
                track.w,
                bar.view,
                bar.content,
                bar.pos.value(now),
                min,
            );
            Some(Rect::new(x, track.y, w, track.h))
        }
    }

    /// The bar part under `pos`.
    pub fn part_at(&self, pos: Point, now: Instant) -> Option<(usize, BarPart)> {
        for axis in [V, H] {
            if !self.bars[axis].shown || !self.bar_rect(axis).contains(pos) {
                continue;
            }
            let (back, fwd, _) = self.parts(axis);
            if back.contains(pos) {
                return Some((axis, BarPart::Back));
            }
            if fwd.contains(pos) {
                return Some((axis, BarPart::Forward));
            }
            let thumb = self.thumb(axis, now)?;
            if thumb.contains(pos) {
                return Some((axis, BarPart::Thumb));
            }
            let before = if axis == V {
                pos.y < thumb.y
            } else {
                pos.x < thumb.x
            };
            return Some((
                axis,
                if before {
                    BarPart::TrackBack
                } else {
                    BarPart::TrackForward
                },
            ));
        }
        None
    }

    /// Whether `pos` is on a bar or the corner between them.
    pub fn on_bars(&self, pos: Point) -> bool {
        self.rect.contains(pos) && !self.view.contains(pos)
    }

    fn step(&mut self, cx: &mut Cx<'_>, axis: usize, part: BarPart) {
        let m = &cx.theme().metrics;
        let (line, page) = (
            m.row_height,
            (self.bars[axis].view - m.row_height).max(m.row_height),
        );
        let d = match part {
            BarPart::Back => -line,
            BarPart::Forward => line,
            BarPart::TrackBack => -page,
            BarPart::TrackForward => page,
            BarPart::Thumb => return,
        };
        let mut delta = Point::new(0.0, 0.0);
        if axis == V {
            delta.y = d;
        } else {
            delta.x = d;
        }
        self.scroll_by(cx, delta, false);
    }

    fn drag_thumb(&mut self, cx: &mut Cx<'_>, axis: usize, pointer: Point, grab: f32) {
        let now = cx.now();
        let (_, _, track) = self.parts(axis);
        let Some(thumb) = self.thumb(axis, now) else {
            return;
        };
        let (p, start, room) = if axis == V {
            (pointer.y, track.y, track.h - thumb.h)
        } else {
            (pointer.x, track.x, track.w - thumb.w)
        };
        if room <= 0.0 {
            return;
        }
        let t = ((p - grab - start) / room).clamp(0.0, 1.0);
        let to = t * self.bars[axis].max();
        self.set_axis(cx, axis, to, false);
    }

    /// Handle wheel and bar input. `None` means the event is not for the
    /// bars and the widget handles it itself.
    pub fn event(&mut self, cx: &mut Cx<'_>, event: &WidgetEvent) -> Option<Response> {
        let now = cx.now();
        match event {
            WidgetEvent::Scroll { delta, .. } => {
                let step = cx.theme().metrics.wheel_step;
                let (mut d, glide) = match *delta {
                    ScrollDelta::Lines { x, y } => (Point::new(x * step, y * step), true),
                    ScrollDelta::Pixels { x, y } => (Point::new(x, y), false),
                };
                // Shift turns the wheel sideways, and so does content that
                // only scrolls sideways.
                let sideways = cx.mods().shift || (!self.bars[V].shown && self.bars[H].shown);
                if sideways && d.x == 0.0 {
                    d = Point::new(d.y, 0.0);
                }
                // At the end the wheel goes on to an outer scroll area.
                self.scroll_by(cx, d, glide).then_some(Response::Handled)
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                ..
            } => {
                let (axis, part) = self.part_at(*pos, now)?;
                let grab = match (part, self.thumb(axis, now)) {
                    (BarPart::Thumb, Some(t)) if axis == V => pos.y - t.y,
                    (BarPart::Thumb, Some(t)) => pos.x - t.x,
                    _ => 0.0,
                };
                self.held = Some(Held {
                    axis,
                    part,
                    grab,
                    pointer: *pos,
                    next: now + REPEAT_DELAY,
                });
                self.step(cx, axis, part);
                if part != BarPart::Thumb {
                    cx.animate();
                }
                cx.request_paint();
                Some(Response::Capture)
            }
            WidgetEvent::Press { pos, .. } if self.on_bars(*pos) => Some(Response::Handled),
            WidgetEvent::PointerMove(pos) => {
                if let Some(held) = &mut self.held {
                    held.pointer = *pos;
                    let (axis, part, grab) = (held.axis, held.part, held.grab);
                    if part == BarPart::Thumb {
                        self.drag_thumb(cx, axis, *pos, grab);
                    }
                    return Some(Response::Handled);
                }
                let hover = self.part_at(*pos, now);
                if hover != self.hover {
                    self.hover = hover;
                    cx.request_paint();
                }
                hover.map(|_| Response::Handled)
            }
            WidgetEvent::Release {
                button: MouseButton::Left,
                ..
            } if self.held.is_some() => {
                self.held = None;
                cx.request_paint();
                Some(Response::Handled)
            }
            WidgetEvent::PointerLeave => {
                if self.hover.take().is_some() {
                    cx.request_paint();
                }
                None
            }
            _ => None,
        }
    }

    /// One animation frame: the glide and held arrows or track.
    pub fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        let gliding = self.bars.iter().any(|b| b.pos.running(now));
        if gliding {
            cx.request_paint();
        }
        let Some(held) = self.held else {
            return gliding;
        };
        if held.part == BarPart::Thumb {
            return gliding;
        }
        if now >= held.next {
            // Paging stops once the thumb reaches the pointer.
            if self.part_at(held.pointer, now) == Some((held.axis, held.part)) {
                self.step(cx, held.axis, held.part);
            }
            if let Some(h) = &mut self.held {
                h.next = now + REPEAT_INTERVAL;
            }
        }
        true
    }

    /// Whether the glide or a held arrow still needs frames.
    pub fn running(&self, now: Instant) -> bool {
        self.bars.iter().any(|b| b.pos.running(now))
            || self.held.is_some_and(|h| h.part != BarPart::Thumb)
    }

    /// Paint the bars and the corner between them.
    pub fn paint(&self, p: &mut Painter<'_>, now: Instant, disabled: bool) {
        let theme = p.theme();
        let pal = &theme.palette;
        if self.bars[H].shown && self.bars[V].shown {
            let corner = Rect::new(
                self.view.right(),
                self.view.bottom(),
                self.thickness,
                self.thickness,
            );
            p.fill_rect(corner, pal.window);
        }
        for axis in [H, V] {
            if !self.bars[axis].shown {
                continue;
            }
            let bar = self.bar_rect(axis);
            p.fill_rect(bar, pal.field);
            // A dark seam between the content and the bar.
            let seam = if axis == V {
                Rect::new(bar.x, bar.y, 1.0, bar.h)
            } else {
                Rect::new(bar.x, bar.y, bar.w, 1.0)
            };
            let d = p.dev(seam);
            let hair = p.hair();
            let seam = if axis == V {
                crate::geom::IRect::new(d.x, d.y, hair, d.h)
            } else {
                crate::geom::IRect::new(d.x, d.y, d.w, hair)
            };
            p.fill_dev(seam, pal.outline);
            // A soft inner shadow beside the seam sinks the track.
            let inner = if axis == V {
                crate::geom::IRect::new(seam.x + hair, seam.y, hair, seam.h)
            } else {
                crate::geom::IRect::new(seam.x, seam.y + hair, seam.w, hair)
            };
            p.fill_dev(inner, pal.ink.with_alpha(90));
            let (back, fwd, _) = self.parts(axis);
            let state = |part: BarPart| {
                let held = self.held.is_some_and(|h| h.axis == axis && h.part == part);
                let hover = self.hover == Some((axis, part)) || held;
                VisualState {
                    hover: if hover { 1.0 } else { 0.0 },
                    pressed: held && part != BarPart::Thumb,
                    disabled,
                }
            };
            let (dir_back, dir_fwd) = if axis == V {
                (Direction::Up, Direction::Down)
            } else {
                (Direction::Left, Direction::Right)
            };
            for (r, part, dir) in [
                (back, BarPart::Back, dir_back),
                (fwd, BarPart::Forward, dir_fwd),
            ] {
                let s = state(part);
                let look = theme.plastic(PlasticKind::Button, s);
                p.plastic(r.inflate(-1.0), 2.0, &look);
                let shift = if s.pressed { 1.0 } else { 0.0 };
                p.arrow(r.translate(shift, shift), dir, 4.0, look.text);
            }
            if let Some(thumb) = self.thumb(axis, now) {
                let s = state(BarPart::Thumb);
                let look = theme.plastic(PlasticKind::Thumb, s);
                let t = thumb.inflate(-1.0);
                p.plastic(t, 3.0, &look);
                let long = if axis == V { t.h } else { t.w };
                if long >= 3.0 * self.thickness / 2.0 + 4.0 && !disabled {
                    p.grip(t, axis == H);
                }
            }
        }
    }
}

/// Shows one child larger than itself through a scrolled viewport.
#[derive(Debug, Clone)]
pub struct ScrollArea {
    scroller: Scroller,
}

impl ScrollArea {
    /// The child is fitted to the width and scrolls up and down.
    pub fn vertical() -> Self {
        Self {
            scroller: Scroller::vertical(),
        }
    }

    /// The child keeps its natural size and scrolls both ways.
    pub fn both() -> Self {
        Self {
            scroller: Scroller::new(ScrollPolicy::Auto, ScrollPolicy::Auto),
        }
    }

    pub fn scroller(&self) -> &Scroller {
        &self.scroller
    }

    fn fits_width(&self) -> bool {
        self.scroller.bars[H].policy == ScrollPolicy::Never
    }

    fn content(&self, cx: &mut Cx<'_>, width: f32) -> Size {
        let Some(&child) = cx.children().first() else {
            return Size::ZERO;
        };
        let avail = if self.fits_width() {
            Size::new(width, f32::INFINITY)
        } else {
            Size::new(f32::INFINITY, f32::INFINITY)
        };
        cx.measure(child, avail)
    }

    /// Where the child lies for the current scroll position.
    fn child_target(&self, cx: &Cx<'_>) -> Rect {
        let view = self.scroller.view();
        let off = self.scroller.offset(cx.now());
        let content = Size::new(
            self.scroller.bars[H].content.max(view.w),
            self.scroller.bars[V].content.max(view.h),
        );
        Rect::new(view.x - off.x, view.y - off.y, content.w, content.h)
    }

    /// Follow the scroll position; a child that did not move stays as it is.
    fn place_child(&mut self, cx: &mut Cx<'_>) {
        let Some(&child) = cx.children().first() else {
            return;
        };
        let r = self.child_target(cx);
        if cx.child_rect(child) != r {
            cx.place(child, r);
        }
    }
}

impl Widget for ScrollArea {
    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let content = self.content(cx, avail.w);
        let bar = cx.theme().metrics.scrollbar;
        // Prefer showing everything, but never ask for more than there is.
        let w = if self.fits_width() {
            content.w + bar
        } else {
            content.w
        };
        Size::new(w.min(avail.w), content.h.min(avail.h))
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        let mut content = self.content(cx, rect.w);
        let view = self.scroller.set_geometry(cx, rect, content);
        if self.fits_width() && view.w < rect.w {
            // The vertical bar took room: fit the child to what is left.
            content = self.content(cx, view.w);
            self.scroller.set_geometry(cx, rect, content);
        }
        cx.set_clip(Some(self.scroller.view()));
        // A layout pass always goes down to the child: its content may have
        // changed even when its own rectangle did not.
        if let Some(&child) = cx.children().first() {
            let r = self.child_target(cx);
            cx.place(child, r);
        }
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
                self.place_child(cx);
            }
            return Response::Handled;
        }
        let response = self.scroller.event(cx, &event);
        self.place_child(cx);
        response.unwrap_or(Response::Ignored)
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        let running = self.scroller.animate(cx, now);
        self.place_child(cx);
        running
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::event::Event;
    use crate::layout::{Flex, Spacer};
    use crate::theme::Theme;

    #[test]
    fn thumb_spans_the_visible_part() {
        assert_eq!(thumb_span(0.0, 100.0, 50.0, 200.0, 0.0, 10.0), (0.0, 25.0));
        assert_eq!(
            thumb_span(0.0, 100.0, 50.0, 200.0, 150.0, 10.0),
            (75.0, 25.0)
        );
        // Tiny thumbs grow to the minimum.
        assert_eq!(thumb_span(0.0, 100.0, 1.0, 10000.0, 0.0, 24.0), (0.0, 24.0));
    }

    fn app() -> (App, crate::WidgetId, crate::WidgetId) {
        let mut app = App::new(Theme::default(), Size::new(200.0, 100.0), 1.0)
            .unwrap_or_else(|| panic!("frame"));
        let area = app.add(ScrollArea::vertical());
        let col = app.add_child(area, Flex::column());
        app.add_child(col, Spacer::new(50.0, 400.0));
        app.set_root(area);
        app.render();
        (app, area, col)
    }

    #[test]
    fn content_is_fitted_beside_the_bar() {
        let (app, _, col) = app();
        let r = app.rect(col).unwrap_or_default();
        assert_eq!((r.x, r.y, r.w, r.h), (0.0, 0.0, 184.0, 400.0));
    }

    #[test]
    fn wheel_glides_and_stops_at_the_end() {
        let (mut app, _, col) = app();
        let t = Instant::now();
        let wheel = |app: &mut App, y: f32, t| {
            app.handle(
                Event::Scroll {
                    pos: Point::new(50.0, 50.0),
                    delta: ScrollDelta::Lines { x: 0.0, y },
                },
                t,
            )
        };
        wheel(&mut app, 1.0, t);
        assert!(app.animating());
        app.tick(t + Duration::from_secs(1));
        assert_eq!(app.rect(col).map(|r| r.y), Some(-48.0));
        for _ in 0..20 {
            wheel(&mut app, 1.0, t + Duration::from_secs(1));
        }
        app.tick(t + Duration::from_secs(2));
        assert_eq!(app.rect(col).map(|r| r.y), Some(-300.0));
    }

    #[test]
    fn dragging_the_thumb_scrolls_proportionally() {
        let (mut app, _, col) = app();
        let t = Instant::now();
        let press = |app: &mut App, y: f32, pressed| {
            app.handle(
                Event::PointerButton {
                    pos: Point::new(192.0, y),
                    button: MouseButton::Left,
                    pressed,
                },
                t,
            )
        };
        // Track 16..84, thumb 25 % of 68 = 17 long at the top.
        press(&mut app, 20.0, true);
        app.handle(Event::PointerMove(Point::new(192.0, 20.0 + 51.0)), t);
        press(&mut app, 71.0, false);
        assert_eq!(app.rect(col).map(|r| r.y), Some(-300.0));
    }

    /// A block of plain colour, to find a widget in the rendered frame.
    struct Swatch(f32, crate::theme::Rgba);

    impl Widget for Swatch {
        fn measure(&mut self, _cx: &mut Cx<'_>, avail: Size) -> Size {
            Size::new(avail.w.min(1000.0), self.0)
        }

        fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
            p.fill_rect(cx.rect, self.1);
        }
    }

    #[test]
    fn short_content_that_grows_is_laid_out_and_painted() {
        use crate::theme::Rgba;
        let mut app = App::new(Theme::default(), Size::new(200.0, 100.0), 1.0)
            .unwrap_or_else(|| panic!("frame"));
        let area = app.add(ScrollArea::vertical());
        let col = app.add_child(area, Flex::column());
        app.add_child(col, Swatch(20.0, Rgba::rgb(0, 255, 0)));
        app.set_root(area);
        app.render();
        // The column already fills the view, so growing it within the view
        // keeps its rect; its new sections must be laid out all the same.
        let before = app.rect(col);
        let red = app.add_child(col, Swatch(30.0, Rgba::rgb(255, 0, 0)));
        app.render();
        assert_eq!(app.rect(col), before);
        let r = app.rect(red).unwrap_or_default();
        assert_eq!((r.x, r.y, r.w, r.h), (0.0, 20.0, 200.0, 30.0));
        let px = app.frame().pixel(100, 35).map(|c| (c.red(), c.green()));
        assert_eq!(px, Some((255, 0)));
    }

    #[test]
    fn arrows_step_and_repeat_while_held() {
        let (mut app, _, col) = app();
        let t = Instant::now();
        let down = Point::new(192.0, 92.0);
        app.handle(
            Event::PointerButton {
                pos: down,
                button: MouseButton::Left,
                pressed: true,
            },
            t,
        );
        assert_eq!(app.rect(col).map(|r| r.y), Some(-24.0));
        app.tick(t + Duration::from_millis(450));
        assert_eq!(app.rect(col).map(|r| r.y), Some(-48.0));
        app.handle(
            Event::PointerButton {
                pos: down,
                button: MouseButton::Left,
                pressed: false,
            },
            t + Duration::from_millis(460),
        );
        app.tick(t + Duration::from_millis(600));
        assert!(!app.animating());
    }
}
