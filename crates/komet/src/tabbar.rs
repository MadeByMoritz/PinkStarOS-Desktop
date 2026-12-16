// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The tab bar: titles on the bar, the selected one marked by a pink
//! line with a glow rising behind its title. Tabs have no frame.

use pinkstar_kit::app::Cx;
use pinkstar_kit::event::MouseButton;
use pinkstar_kit::geom::{IRect, Point, Rect, Size};
use pinkstar_kit::layout::{paint_surface, Surface};
use pinkstar_kit::painter::{Align, Painter};
use pinkstar_kit::tiny_skia::PathBuilder;
use pinkstar_kit::widget::{PaintCx, Response, Widget, WidgetEvent};
use pinkstar_kit::ActionKind;

/// Widest a tab gets, in logical pixels.
const MAX_TAB: f32 = 240.0;
/// Below this width the titles are of no use; tabs stop shrinking here
/// and the last ones are cut off.
const MIN_TAB: f32 = 72.0;
/// Size of the close cross.
const CLOSE: f32 = 16.0;
/// Alpha of the glow at the line.
const GLOW: u8 = 84;

/// A change the user asked for on the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabCommand {
    Select(usize),
    Close(usize),
    Move { from: usize, to: usize },
    New,
}

impl TabCommand {
    /// Text form carried by [`ActionKind::Menu`].
    pub fn id(self) -> String {
        match self {
            TabCommand::Select(i) => format!("tab:select:{i}"),
            TabCommand::Close(i) => format!("tab:close:{i}"),
            TabCommand::Move { from, to } => format!("tab:move:{from}:{to}"),
            TabCommand::New => "tab:new".to_owned(),
        }
    }

    pub fn parse(id: &str) -> Option<TabCommand> {
        let mut parts = id.strip_prefix("tab:")?.split(':');
        let name = parts.next()?;
        let mut number = || parts.next()?.parse::<usize>().ok();
        let command = match name {
            "select" => TabCommand::Select(number()?),
            "close" => TabCommand::Close(number()?),
            "move" => TabCommand::Move {
                from: number()?,
                to: number()?,
            },
            "new" => TabCommand::New,
            _ => return None,
        };
        parts.next().is_none().then_some(command)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Tab {
    title: String,
    /// The bell rang while the tab was not selected.
    bell: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Press {
    index: usize,
    start_x: f32,
    dragging: bool,
    on_close: bool,
}

#[derive(Debug, Default)]
pub struct TabBar {
    tabs: Vec<Tab>,
    active: usize,
    hover: Option<usize>,
    hover_close: bool,
    press: Option<Press>,
    rects: Vec<Rect>,
}

impl TabBar {
    pub fn new() -> TabBar {
        TabBar::default()
    }

    pub fn count(&self) -> usize {
        self.tabs.len()
    }

    pub fn active(&self) -> usize {
        self.active
    }

    pub fn titles(&self) -> Vec<&str> {
        self.tabs.iter().map(|t| t.title.as_str()).collect()
    }

    /// Replaces all tabs.
    pub fn set_tabs(&mut self, cx: &mut Cx<'_>, titles: &[String], active: usize) {
        let old = std::mem::take(&mut self.tabs);
        self.tabs = titles
            .iter()
            .enumerate()
            .map(|(i, title)| Tab {
                title: title.clone(),
                bell: i != active && old.get(i).is_some_and(|t| t.bell && t.title == *title),
            })
            .collect();
        self.active = active.min(self.tabs.len().saturating_sub(1));
        self.place(cx.rect());
        cx.request_paint();
    }

    pub fn set_title(&mut self, cx: &mut Cx<'_>, index: usize, title: &str) {
        if let Some(tab) = self.tabs.get_mut(index) {
            if tab.title != title {
                tab.title = title.to_owned();
                cx.request_paint();
            }
        }
    }

    pub fn set_bell(&mut self, cx: &mut Cx<'_>, index: usize) {
        if index != self.active {
            if let Some(tab) = self.tabs.get_mut(index) {
                tab.bell = true;
                cx.request_paint();
            }
        }
    }

    fn place(&mut self, rect: Rect) {
        let n = self.tabs.len().max(1) as f32;
        let width = (rect.w / n).clamp(MIN_TAB, MAX_TAB).floor();
        self.rects = (0..self.tabs.len())
            .map(|i| Rect::new(rect.x + i as f32 * width, rect.y, width, rect.h))
            .collect();
    }

    fn tab_at(&self, pos: Point) -> Option<usize> {
        self.rects.iter().position(|r| r.contains(pos))
    }

    /// The slot a dragged tab belongs to at pointer position `x`.
    fn slot(&self, x: f32) -> usize {
        let Some(first) = self.rects.first() else {
            return 0;
        };
        let i = ((x - first.x) / first.w.max(1.0)).floor().max(0.0) as usize;
        i.min(self.tabs.len().saturating_sub(1))
    }

    fn close_rect(tab: Rect) -> Rect {
        Rect::new(
            tab.right() - CLOSE - 8.0,
            tab.y + ((tab.h - CLOSE) / 2.0).round(),
            CLOSE,
            CLOSE,
        )
    }

    fn set_hover(&mut self, cx: &mut Cx<'_>, pos: Option<Point>) {
        let hover = pos.and_then(|p| self.tab_at(p));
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

impl Widget for TabBar {
    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let h = cx.theme().metrics.tab_height + 2.0;
        Size::new(if avail.w.is_finite() { avail.w } else { 320.0 }, h)
    }

    fn layout(&mut self, _cx: &mut Cx<'_>, rect: Rect) {
        self.place(rect);
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let (pal, m) = (&theme.palette, &theme.metrics);
        let font = theme.fonts.ui;
        paint_surface(p, Surface::Chrome, cx.rect);
        p.push_clip(cx.rect);
        for (i, (tab, &r)) in self.tabs.iter().zip(&self.rects).enumerate() {
            let active = i == self.active;
            let hovered = self.hover == Some(i);
            let close = Self::close_rect(r);
            let text = Rect::new(r.x + 12.0, r.y, (close.x - r.x - 16.0).max(0.0), r.h - 2.0);
            if active {
                // The glow starts behind the middle of the title and
                // gets stronger down to the line.
                let d = p.dev(r);
                let hair = p.hair();
                let line = p.px(m.accent_line).max(hair);
                let bottom = d.bottom() - hair;
                let mid = p.dev(Rect::new(r.x, r.y + r.h * 0.35, 1.0, 1.0)).y;
                p.fill_dev_gradient(
                    IRect::new(d.x, mid, d.w, (bottom - line - mid).max(0)),
                    &[
                        (0.0, pal.pink.with_alpha(0)),
                        (1.0, pal.pink.with_alpha(GLOW)),
                    ],
                );
                p.fill_dev(IRect::new(d.x, bottom - line, d.w, line), pal.pink);
            }
            let color = if active {
                pal.text
            } else if hovered {
                pal.text.mix(pal.text_dim, 0.3)
            } else {
                pal.text_dim
            };
            let shadow = active.then(|| pal.ink.with_alpha(200));
            if tab.bell && !active {
                let dot = Rect::new(r.x + 4.0, r.y + (r.h / 2.0).round() - 3.0, 4.0, 4.0);
                p.round_rect(dot, 2.0, pinkstar_kit::painter::Fill::Solid(pal.pink));
            }
            p.text_shadowed(text, &tab.title, font, color, shadow, Align::Center);
            if active || hovered {
                let over = hovered && self.hover_close;
                if over {
                    let fill = pal.hover.mix(pal.pink, 0.4);
                    p.round_rect(close, 3.0, pinkstar_kit::painter::Fill::Solid(fill));
                }
                let c = close.center();
                let arm = 3.5;
                let mut cross = PathBuilder::new();
                cross.move_to(c.x - arm, c.y - arm);
                cross.line_to(c.x + arm, c.y + arm);
                cross.move_to(c.x + arm, c.y - arm);
                cross.line_to(c.x - arm, c.y + arm);
                if let Some(path) = cross.finish() {
                    let ink = if over { pal.white } else { color };
                    p.stroke_path(&path, 1.5, ink);
                }
            }
        }
        p.pop_clip();
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        match event {
            WidgetEvent::PointerMove(pos) => {
                if let Some(press) = &mut self.press {
                    let threshold = cx.theme().metrics.drag_threshold;
                    if !press.dragging && (pos.x - press.start_x).abs() > threshold {
                        press.dragging = true;
                    }
                    let press = *press;
                    if press.dragging && !press.on_close {
                        let to = self.slot(pos.x);
                        if to != press.index {
                            cx.emit(ActionKind::Menu(
                                TabCommand::Move {
                                    from: press.index,
                                    to,
                                }
                                .id(),
                            ));
                            if let Some(p) = &mut self.press {
                                p.index = to;
                            }
                        }
                    }
                } else {
                    self.set_hover(cx, Some(pos));
                }
                Response::Handled
            }
            WidgetEvent::PointerLeave => {
                self.set_hover(cx, None);
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                clicks,
                ..
            } => {
                let Some(i) = self.tab_at(pos) else {
                    if clicks == 2 {
                        cx.emit(ActionKind::Menu(TabCommand::New.id()));
                    }
                    return Response::Handled;
                };
                let on_close = Self::close_rect(self.rects[i]).contains(pos);
                self.press = Some(Press {
                    index: i,
                    start_x: pos.x,
                    dragging: false,
                    on_close,
                });
                if !on_close && i != self.active {
                    cx.emit(ActionKind::Menu(TabCommand::Select(i).id()));
                }
                Response::Capture
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Middle,
                ..
            } => {
                if let Some(i) = self.tab_at(pos) {
                    cx.emit(ActionKind::Menu(TabCommand::Close(i).id()));
                }
                Response::Handled
            }
            WidgetEvent::Release {
                pos,
                button: MouseButton::Left,
                ..
            } => {
                if let Some(press) = self.press.take() {
                    let still = self.rects.get(press.index).map(|&r| Self::close_rect(r));
                    if press.on_close && still.is_some_and(|r| r.contains(pos)) {
                        cx.emit(ActionKind::Menu(TabCommand::Close(press.index).id()));
                    }
                }
                self.set_hover(cx, Some(pos));
                Response::Handled
            }
            _ => Response::Ignored,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use pinkstar_kit::event::Event;
    use pinkstar_kit::theme::Theme;
    use pinkstar_kit::{App, WidgetId};
    use std::time::Instant;

    fn app(titles: &[&str], active: usize) -> (App, WidgetId) {
        let mut app = App::new(Theme::default(), Size::new(400.0, 40.0), 1.0).unwrap();
        let id = app.add(TabBar::new());
        app.set_root(id);
        app.render();
        let titles: Vec<String> = titles.iter().map(|t| (*t).to_owned()).collect();
        app.with_widget::<TabBar, _>(id, |t, cx| t.set_tabs(cx, &titles, active));
        app.render();
        (app, id)
    }

    fn commands(app: &mut App) -> Vec<TabCommand> {
        app.take_actions()
            .into_iter()
            .filter_map(|a| match a.kind {
                ActionKind::Menu(id) => TabCommand::parse(&id),
                _ => None,
            })
            .collect()
    }

    fn button(app: &mut App, x: f32, button: MouseButton, pressed: bool) {
        let pos = Point::new(x, 20.0);
        app.handle(Event::PointerMove(pos), Instant::now());
        app.handle(
            Event::PointerButton {
                pos,
                button,
                pressed,
            },
            Instant::now(),
        );
    }

    #[test]
    fn commands_round_trip() {
        for c in [
            TabCommand::Select(3),
            TabCommand::Close(0),
            TabCommand::Move { from: 2, to: 5 },
            TabCommand::New,
        ] {
            assert_eq!(TabCommand::parse(&c.id()), Some(c));
        }
        assert_eq!(TabCommand::parse("tab:select"), None);
        assert_eq!(TabCommand::parse("tab:select:1:2"), None);
        assert_eq!(TabCommand::parse("copy"), None);
    }

    #[test]
    fn click_selects_and_middle_click_closes() {
        let (mut app, _) = app(&["eins", "zwei", "drei"], 0);
        // Three tabs share 400 px: 133 px each.
        button(&mut app, 200.0, MouseButton::Left, true);
        button(&mut app, 200.0, MouseButton::Left, false);
        assert_eq!(commands(&mut app), [TabCommand::Select(1)]);
        button(&mut app, 300.0, MouseButton::Middle, true);
        assert_eq!(commands(&mut app), [TabCommand::Close(2)]);
    }

    #[test]
    fn close_cross_closes_on_release() {
        let (mut app, _) = app(&["eins", "zwei"], 0);
        // Tabs are 200 px wide; the cross sits 8 px from the right edge.
        button(&mut app, 180.0, MouseButton::Left, true);
        assert_eq!(commands(&mut app), []);
        button(&mut app, 180.0, MouseButton::Left, false);
        assert_eq!(commands(&mut app), [TabCommand::Close(0)]);
    }

    #[test]
    fn dragging_moves_the_tab_slot_by_slot() {
        let (mut app, id) = app(&["a", "b", "c", "d"], 0);
        button(&mut app, 50.0, MouseButton::Left, true);
        app.handle(Event::PointerMove(Point::new(160.0, 20.0)), Instant::now());
        assert_eq!(commands(&mut app), [TabCommand::Move { from: 0, to: 1 }]);
        app.handle(Event::PointerMove(Point::new(170.0, 20.0)), Instant::now());
        assert_eq!(commands(&mut app), []);
        app.handle(Event::PointerMove(Point::new(390.0, 20.0)), Instant::now());
        assert_eq!(commands(&mut app), [TabCommand::Move { from: 1, to: 3 }]);
        button(&mut app, 390.0, MouseButton::Left, false);
        assert_eq!(commands(&mut app), []);
        assert_eq!(app.widget::<TabBar>(id).unwrap().count(), 4);
    }

    #[test]
    fn selected_tab_has_a_pink_line_and_no_frame() {
        let (app, _) = app(&["eins", "zwei"], 1);
        let frame = app.frame();
        let px = |x: u32, y: u32| {
            let c = frame.pixel(x, y).unwrap();
            (c.red(), c.green(), c.blue())
        };
        let pink = Theme::default().palette.pink;
        let h = frame.height();
        let line_y = (0..h)
            .rev()
            .find(|&y| px(300, y) == (pink.r, pink.g, pink.b));
        assert!(line_y.is_some(), "pink line under the selected tab");
        assert!(
            (0..h).all(|y| px(100, y) != (pink.r, pink.g, pink.b)),
            "no line under the other"
        );
        // Glow: above the line the selected tab is pinker than the other.
        let y = line_y.unwrap() - 4;
        assert!(px(300, y).0 > px(100, y).0 + 10);
        // No frame: the top rows of both tabs look the same.
        assert_eq!(px(300, 2), px(100, 2));
    }

    #[test]
    fn bell_marks_only_other_tabs() {
        let (mut app, id) = app(&["eins", "zwei"], 0);
        app.with_widget::<TabBar, _>(id, |t, cx| {
            t.set_bell(cx, 0);
            t.set_bell(cx, 1);
        });
        let t = app.widget::<TabBar>(id).unwrap();
        assert!(!t.tabs[0].bell && t.tabs[1].bell);
    }
}
