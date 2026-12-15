// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The breadcrumb bar: one button per folder from the home folder or the
//! root down to the current one. Going up keeps the deeper buttons, so
//! the way back down stays one click away. A click on the free space
//! right of the buttons turns the bar into the address field.

use std::path::Path;

use pinkstar_kit::event::MouseButton;
use pinkstar_kit::geom::{Insets, Point, Rect, Size};
use pinkstar_kit::painter::{Align, Direction, Fill, Painter};
use pinkstar_kit::widget::{CursorShape, DragPayload, PaintCx, Response};
use pinkstar_kit::{ActionKind, Cx, Widget, WidgetEvent};

use crate::location::{crumbs, Crumb, Location};

const SEG_PAD: f32 = 8.0;
const ARROW_W: f32 = 14.0;
const ICON_GAP: f32 = 5.0;
/// Width of the button that stands for hidden leading segments.
const MORE_W: f32 = 28.0;

/// The trail for `loc`: its crumbs, extended by the deeper crumbs of the
/// previous trail when `loc` lies on it. Returns the trail and the index
/// of the current segment.
pub fn merge_trail(old: &[Crumb], loc: &Location, home: &Path) -> (Vec<Crumb>, usize) {
    let new = crumbs(loc, home);
    let current = new.len().saturating_sub(1);
    let extends = old.len() > new.len()
        && old[..new.len()]
            .iter()
            .zip(&new)
            .all(|(a, b)| a.location == b.location);
    if extends {
        (old.to_vec(), current)
    } else {
        (new, current)
    }
}

/// How many leading segments to hide so the rest fits into `room`; the
/// current segment is always shown.
pub fn first_shown(widths: &[f32], current: usize, room: f32) -> usize {
    let total: f32 = widths.iter().sum();
    if total <= room {
        return 0;
    }
    let mut first = 0;
    let mut used = total + MORE_W;
    while first < current && used > room {
        used -= widths[first];
        first += 1;
    }
    first
}

#[derive(Debug, Default)]
pub struct Crumbs {
    trail: Vec<Crumb>,
    current: usize,
    home: std::path::PathBuf,
    /// Segment rectangles; hidden ones are empty.
    rects: Vec<Rect>,
    more: Option<Rect>,
    first: usize,
    hover: Option<usize>,
    drop_on: Option<usize>,
}

impl Crumbs {
    pub fn new(home: &Path) -> Self {
        Self {
            home: home.to_path_buf(),
            ..Self::default()
        }
    }

    pub fn set_location(&mut self, cx: &mut Cx<'_>, loc: &Location) {
        let (trail, current) = merge_trail(&self.trail, loc, &self.home);
        self.trail = trail;
        self.current = current;
        cx.request_layout();
        cx.request_paint();
    }

    pub fn location(&self, index: usize) -> Option<&Location> {
        self.trail.get(index).map(|c| &c.location)
    }

    fn icon(&self, i: usize) -> Option<&'static str> {
        (i == 0).then(|| self.trail[0].location.icon(&self.home))
    }

    fn at(&self, pos: Point) -> Option<usize> {
        if self.more.is_some_and(|r| r.contains(pos)) {
            return self.first.checked_sub(1);
        }
        self.rects.iter().position(|r| r.w > 0.0 && r.contains(pos))
    }
}

impl Widget for Crumbs {
    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let h = cx.theme().metrics.control_height;
        Size::new(avail.w.min(400.0), h)
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        let theme = cx.theme().clone();
        let font = theme.fonts.ui;
        let icon = theme.metrics.icon_small;
        let widths: Vec<f32> = (0..self.trail.len())
            .map(|i| {
                let text = cx.text_width(&self.trail[i].label, font).ceil();
                let ic = if self.icon(i).is_some() {
                    icon + ICON_GAP
                } else {
                    0.0
                };
                let arrow = if i + 1 < self.trail.len() {
                    ARROW_W
                } else {
                    0.0
                };
                text + ic + 2.0 * SEG_PAD + arrow
            })
            .collect();
        let inner = rect.inset(Insets::xy(3.0, 2.0));
        self.first = first_shown(&widths, self.current, inner.w);
        let mut x = inner.x;
        self.more = None;
        if self.first > 0 {
            self.more = Some(Rect::new(x, inner.y, MORE_W, inner.h));
            x += MORE_W;
        }
        self.rects = widths
            .iter()
            .enumerate()
            .map(|(i, &w)| {
                if i < self.first {
                    return Rect::ZERO;
                }
                // The arrow after a segment belongs to it for hit tests
                // but is drawn outside the button.
                let r = Rect::new(x, inner.y, w, inner.h);
                x += w;
                r
            })
            .collect();
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let (pal, m) = (&theme.palette, &theme.metrics);
        p.sunken(cx.rect, m.radius, pal.field);
        let font = theme.fonts.ui;
        if let Some(r) = self.more {
            let hover = self.hover.is_some() && self.hover == self.first.checked_sub(1);
            if hover {
                p.round_rect(r, m.radius - 2.0, Fill::Solid(pal.hover));
            }
            p.text(r, "…", font, pal.text_dim, Align::Center);
        }
        for (i, &r) in self.rects.iter().enumerate() {
            if r.w <= 0.0 {
                continue;
            }
            let last = i + 1 == self.trail.len();
            let button = Rect::new(r.x, r.y, r.w - if last { 0.0 } else { ARROW_W }, r.h);
            if i == self.current {
                let look = theme.row_selection(false, cx.window_active);
                let r = button.inset(Insets::xy(0.0, 1.0));
                p.row_selection(r, m.radius - 1.0, &look, false, false);
            } else if self.hover == Some(i) {
                p.round_rect(
                    button.inset(Insets::xy(0.0, 1.0)),
                    m.radius - 2.0,
                    Fill::Solid(pal.hover),
                );
            }
            if self.drop_on == Some(i) {
                p.drop_highlight(button.inset(Insets::xy(0.0, 1.0)), m.radius - 2.0);
            }
            let mut tx = button.x + SEG_PAD;
            if let Some(icon) = self.icon(i) {
                let s = m.icon_small;
                p.icon(
                    Rect::new(tx, r.y + ((r.h - s) / 2.0).round(), s, s),
                    icon,
                    1.0,
                );
                tx += s + ICON_GAP;
            }
            let color = if i == self.current {
                pal.selection_text
            } else if i > self.current {
                pal.text_dim
            } else {
                pal.text
            };
            p.text(
                Rect::new(tx, r.y, button.right() - tx, r.h),
                &self.trail[i].label,
                font,
                color,
                Align::Start,
            );
            if !last {
                let a = Rect::new(button.right(), r.y, ARROW_W, r.h);
                p.arrow(a, Direction::Right, 6.0, pal.text_dim);
            }
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        match event {
            WidgetEvent::PointerMove(pos) => {
                let h = self.at(pos);
                if h != self.hover {
                    self.hover = h;
                    cx.request_paint();
                }
                Response::Handled
            }
            WidgetEvent::PointerLeave => {
                self.hover = None;
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                ..
            } => {
                match self.at(pos) {
                    Some(i) => cx.emit(ActionKind::Activated(i)),
                    None => cx.emit(ActionKind::Menu("location".to_owned())),
                }
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Middle,
                ..
            } => {
                if let Some(i) = self.at(pos) {
                    cx.emit(ActionKind::Menu(format!("crumb-tab:{i}")));
                }
                Response::Handled
            }
            WidgetEvent::DragEnter(_) => Response::Handled,
            WidgetEvent::DragMove(pos) => {
                let on = self.at(pos).filter(|&i| i != self.current);
                if on != self.drop_on {
                    self.drop_on = on;
                    cx.request_paint();
                }
                Response::Handled
            }
            WidgetEvent::DragLeave => {
                self.drop_on = None;
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::Drop { payload, pos } => {
                self.drop_on = None;
                cx.request_paint();
                if let Some(i) = self.at(pos) {
                    cx.emit(ActionKind::Dropped(payload, Some(i)));
                }
                Response::Handled
            }
            _ => Response::Ignored,
        }
    }

    fn accepts_drop(&self, payload: &DragPayload) -> bool {
        payload.mime == "text/uri-list"
    }

    fn cursor(&self, pos: Point) -> CursorShape {
        if self.at(pos).is_some() {
            CursorShape::Default
        } else {
            CursorShape::Text
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn dir(p: &str) -> Location {
        Location::Dir(PathBuf::from(p))
    }

    #[test]
    fn going_up_keeps_the_way_down() {
        let home = Path::new("/home/u");
        let (t, cur) = merge_trail(&[], &dir("/home/u/a/b"), home);
        assert_eq!(t.len(), 3);
        assert_eq!(cur, 2);
        let (t2, cur) = merge_trail(&t, &dir("/home/u/a"), home);
        assert_eq!(t2.len(), 3);
        assert_eq!(cur, 1);
        // A side step replaces the deeper part.
        let (t3, cur) = merge_trail(&t2, &dir("/home/u/c"), home);
        assert_eq!(t3.len(), 2);
        assert_eq!(cur, 1);
        assert_eq!(t3[1].label, "c");
        let (t4, _) = merge_trail(&t3, &Location::Trash, home);
        assert_eq!(t4.len(), 1);
    }

    #[test]
    fn hides_leading_segments_first() {
        let w = [100.0, 80.0, 80.0, 80.0];
        assert_eq!(first_shown(&w, 3, 400.0), 0);
        assert_eq!(first_shown(&w, 3, 300.0), 1);
        assert_eq!(first_shown(&w, 3, 200.0), 2);
        // The current segment always stays.
        assert_eq!(first_shown(&w, 1, 50.0), 1);
    }
}
