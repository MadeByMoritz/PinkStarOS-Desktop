// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The strip of tabs above the folder view. Unlike the kit's page tabs it
//! holds no pages: the window swaps the view contents when a tab is
//! chosen. Tabs close with their button or the middle button, move by
//! dragging and take files dropped on them.

use std::time::Instant;

use pinkstar_kit::event::{Modifiers, MouseButton};
use pinkstar_kit::geom::{Insets, Point, Rect, Size};
use pinkstar_kit::painter::{Align, Painter};
use pinkstar_kit::widget::{DragPayload, PaintCx, Response};
use pinkstar_kit::{ActionKind, Cx, Widget, WidgetEvent};

/// Widest a tab gets; narrower ones share the room.
const TAB_MAX: f32 = 220.0;
const TAB_MIN: f32 = 72.0;
/// Room left and right of the tabs.
const INSET: f32 = 4.0;
/// The pointer moves this far before a press becomes a drag.
const DRAG_START: f32 = 6.0;
const CLOSE: f32 = 16.0;
/// Hovering a tab with files this long makes it active.
const SPRING: std::time::Duration = std::time::Duration::from_millis(600);

/// One tab as shown.
#[derive(Debug, Clone, PartialEq)]
pub struct TabInfo {
    pub title: String,
    pub icon: String,
}

/// Commands a strip sends to the window, as [`ActionKind::Menu`] text.
pub fn close_command(index: usize) -> String {
    format!("tab-close:{index}")
}

pub fn move_command(from: usize, to: usize) -> String {
    format!("tab-move:{from}:{to}")
}

/// Reads a command of [`close_command`] or [`move_command`].
pub fn parse_command(cmd: &str) -> Option<TabCommand> {
    if let Some(i) = cmd.strip_prefix("tab-close:") {
        return i.parse().ok().map(TabCommand::Close);
    }
    let rest = cmd.strip_prefix("tab-move:")?;
    let (a, b) = rest.split_once(':')?;
    Some(TabCommand::Move(a.parse().ok()?, b.parse().ok()?))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabCommand {
    Close(usize),
    Move(usize, usize),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Press {
    index: usize,
    start: Point,
    on_close: bool,
    dragging: bool,
}

#[derive(Debug, Default)]
pub struct TabStrip {
    tabs: Vec<TabInfo>,
    active: usize,
    rects: Vec<Rect>,
    hover: Option<usize>,
    hover_close: bool,
    press: Option<Press>,
    drop_on: Option<usize>,
    drop_since: Option<Instant>,
}

/// Width of every tab for `n` tabs in `room`.
pub fn tab_width(n: usize, room: f32) -> f32 {
    if n == 0 {
        return 0.0;
    }
    (room / n as f32).clamp(TAB_MIN, TAB_MAX).floor()
}

impl TabStrip {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_tabs(&mut self, cx: &mut Cx<'_>, tabs: Vec<TabInfo>, active: usize) {
        if tabs.len() != self.tabs.len() {
            cx.request_layout();
        }
        self.tabs = tabs;
        self.active = active;
        cx.request_paint();
    }

    pub fn tab_rect(&self, index: usize) -> Option<Rect> {
        self.rects.get(index).copied()
    }

    fn place(&mut self, rect: Rect) {
        let w = tab_width(self.tabs.len(), rect.w - 2.0 * INSET);
        self.rects = (0..self.tabs.len())
            .map(|i| Rect::new(rect.x + INSET + i as f32 * w, rect.y + 2.0, w, rect.h - 2.0))
            .collect();
    }

    fn at(&self, pos: Point) -> Option<usize> {
        self.rects.iter().position(|r| r.contains(pos))
    }

    fn close_rect(r: Rect) -> Rect {
        Rect::new(
            r.right() - CLOSE - 6.0,
            r.y + ((r.h - CLOSE) / 2.0).round(),
            CLOSE,
            CLOSE,
        )
    }

    /// Where a dragged tab lands: the slot under the pointer.
    fn slot(&self, x: f32) -> usize {
        let n = self.rects.len();
        self.rects
            .iter()
            .position(|r| x < r.right())
            .unwrap_or(n.saturating_sub(1))
    }

    fn set_hover(&mut self, cx: &mut Cx<'_>, pos: Option<Point>) {
        let hover = pos.and_then(|p| self.at(p));
        let on_close = match (hover, pos) {
            (Some(i), Some(p)) => Self::close_rect(self.rects[i]).contains(p),
            _ => false,
        };
        if hover != self.hover || on_close != self.hover_close {
            self.hover = hover;
            self.hover_close = on_close;
            cx.request_paint();
        }
    }
}

impl Widget for TabStrip {
    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let h = cx.theme().metrics.tab_height;
        Size::new(avail.w.min(1e6), h)
    }

    fn layout(&mut self, _cx: &mut Cx<'_>, rect: Rect) {
        self.place(rect);
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let (pal, m) = (&theme.palette, &theme.metrics);
        let font = theme.fonts.ui;
        let rest_top = pal.window.mix(pal.raised_mid, 0.35);
        let rest_bottom = pal.window.mix(pal.ink, 0.3);
        // The line the active tab opens into.
        let base = Rect::new(cx.rect.x, cx.rect.bottom() - 1.0, cx.rect.w, 1.0);
        p.fill_rect(base, pal.bevel_dark);
        for (i, (tab, &r)) in self.tabs.iter().zip(&self.rects).enumerate() {
            let active = i == self.active;
            if active {
                let top = pal.panel.mix(pal.white, 0.08);
                p.tab(r, m.radius, &[(0.0, top), (0.6, pal.panel)], true);
                let d = p.dev(r);
                let inset = p.px(m.radius);
                let line = p.px(m.accent_line);
                p.fill_dev(
                    pinkstar_kit::geom::IRect::new(
                        d.x + inset,
                        d.y + p.hair(),
                        d.w - 2 * inset,
                        line,
                    ),
                    pal.pink,
                );
            } else {
                let lit = if self.hover == Some(i) { 0.6 } else { 0.0 };
                let top = rest_top.mix(pal.raised_top, lit);
                p.tab(r, m.radius, &[(0.0, top), (1.0, rest_bottom)], false);
            }
            if self.drop_on == Some(i) {
                p.drop_highlight(r.inset(Insets::all(1.0)), m.radius);
            }
            let s = m.icon_small;
            let icon = Rect::new(r.x + 8.0, r.y + ((r.h - s) / 2.0).round(), s, s);
            p.icon(icon, &tab.icon, 1.0);
            let close = Self::close_rect(r);
            let text = Rect::new(
                icon.right() + 6.0,
                r.y,
                (close.x - icon.right() - 10.0).max(0.0),
                r.h,
            );
            let color = if active {
                pal.text
            } else {
                pal.text_dim
                    .mix(pal.text, if self.hover == Some(i) { 1.0 } else { 0.0 })
            };
            p.text(text, &tab.title, font, color, Align::Start);
            if active || self.hover == Some(i) {
                if self.hover == Some(i) && self.hover_close {
                    p.round_rect(
                        close,
                        3.0,
                        pinkstar_kit::painter::Fill::Solid(pal.hover.mix(pal.pink, 0.4)),
                    );
                }
                p.icon(close.inset(Insets::all(2.0)), "window-close", 0.85);
            }
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        match event {
            WidgetEvent::PointerMove(pos) => {
                if let Some(mut press) = self.press {
                    if !press.dragging && (pos.x - press.start.x).abs() > DRAG_START {
                        press.dragging = true;
                    }
                    if press.dragging && !press.on_close {
                        let to = self.slot(pos.x);
                        if to != press.index {
                            cx.emit(ActionKind::Menu(move_command(press.index, to)));
                            press.index = to;
                        }
                    }
                    self.press = Some(press);
                }
                self.set_hover(cx, Some(pos));
                Response::Handled
            }
            WidgetEvent::PointerLeave => {
                self.set_hover(cx, None);
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                mods,
                ..
            } => {
                let Some(i) = self.at(pos) else {
                    return Response::Handled;
                };
                let on_close = Self::close_rect(self.rects[i]).contains(pos);
                self.press = Some(Press {
                    index: i,
                    start: pos,
                    on_close,
                    dragging: false,
                });
                if !on_close && i != self.active && mods == Modifiers::NONE {
                    self.active = i;
                    cx.emit(ActionKind::Selected(Some(i)));
                    cx.request_paint();
                }
                Response::Capture
            }
            WidgetEvent::Release {
                pos,
                button: MouseButton::Left,
                ..
            } => {
                if let Some(press) = self.press.take() {
                    if press.on_close && Self::close_rect(self.rects[press.index]).contains(pos) {
                        cx.emit(ActionKind::Menu(close_command(press.index)));
                    }
                }
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Middle,
                ..
            } => {
                if let Some(i) = self.at(pos) {
                    cx.emit(ActionKind::Menu(close_command(i)));
                }
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Right,
                ..
            } => {
                let row = self.at(pos);
                let at = Point::new(pos.x, pos.y);
                cx.emit(ActionKind::ContextMenu { pos: at, row });
                Response::Handled
            }
            WidgetEvent::DragEnter(_) => Response::Handled,
            WidgetEvent::DragMove(pos) => {
                let on = self.at(pos);
                if on != self.drop_on {
                    self.drop_on = on;
                    self.drop_since = on.map(|_| cx.now());
                    cx.request_paint();
                    cx.animate();
                }
                Response::Handled
            }
            WidgetEvent::DragLeave => {
                self.drop_on = None;
                self.drop_since = None;
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::Drop { payload, pos } => {
                self.drop_on = None;
                self.drop_since = None;
                cx.request_paint();
                if let Some(i) = self.at(pos) {
                    cx.emit(ActionKind::Dropped(payload, Some(i)));
                }
                Response::Handled
            }
            _ => Response::Ignored,
        }
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        // Files held over a tab for a moment open it, so they can be
        // dropped into a folder of that tab.
        match (self.drop_on, self.drop_since) {
            (Some(i), Some(t)) if now.duration_since(t) >= SPRING => {
                self.drop_since = None;
                if i != self.active {
                    self.active = i;
                    cx.emit(ActionKind::Selected(Some(i)));
                    cx.request_paint();
                }
                false
            }
            (Some(_), Some(_)) => true,
            _ => false,
        }
    }

    fn accepts_drop(&self, payload: &DragPayload) -> bool {
        payload.mime == "text/uri-list"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_round_trip() {
        assert_eq!(parse_command(&close_command(3)), Some(TabCommand::Close(3)));
        assert_eq!(
            parse_command(&move_command(1, 4)),
            Some(TabCommand::Move(1, 4))
        );
        assert_eq!(parse_command("tab-move:1"), None);
        assert_eq!(parse_command("copy"), None);
    }

    #[test]
    fn tabs_share_the_room_within_bounds() {
        assert_eq!(tab_width(2, 1000.0), TAB_MAX);
        assert_eq!(tab_width(4, 400.0), 100.0);
        assert_eq!(tab_width(20, 400.0), TAB_MIN);
        assert_eq!(tab_width(0, 400.0), 0.0);
    }

    #[test]
    fn slots_follow_the_pointer() {
        let mut s = TabStrip::new();
        s.tabs = vec![
            TabInfo {
                title: "a".into(),
                icon: "folder".into()
            };
            3
        ];
        s.place(Rect::new(0.0, 0.0, 308.0, 30.0));
        assert_eq!(s.slot(10.0), 0);
        assert_eq!(s.slot(150.0), 1);
        assert_eq!(s.slot(900.0), 2);
        assert_eq!(s.at(Point::new(150.0, 10.0)), Some(1));
    }
}
