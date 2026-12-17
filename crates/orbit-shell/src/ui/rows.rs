// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Rows of the start menu and the popup lists, the popup frame and the
//! month calendar.

use orbit_i18n::tr;
use std::time::Instant;

use orbit_kit::event::{Keysym, MouseButton};
use orbit_kit::geom::{Insets, Point, Rect, Size};
use orbit_kit::painter::{Align, Direction, Fill, Painter};
use orbit_kit::speech::Speech;
use orbit_kit::text::FontSpec;
use orbit_kit::widget::{CursorShape, DragPayload, PaintCx, Response, WidgetEvent};
use orbit_kit::{ActionKind, Cx, Widget};

use super::common::{draw_icon, faded_plastic, popup_surface, IconRef, Press, Pressed};
use super::tray;
use crate::model::calendar::MonthGrid;

/// How a row looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowStyle {
    /// Section title: small bold dim text over an etched line.
    Header,
    /// A program or place in the start menu: 24 px icon, one line.
    Item,
    /// A category of all programs, with a disclosure arrow and a count.
    Category { open: bool },
    /// A search result: 32 px icon, name and description.
    Result,
    /// An entry of a popup list: 24 px icon, title and a dim subtitle.
    Entry,
}

impl RowStyle {
    pub fn height(self) -> f32 {
        match self {
            RowStyle::Header => 28.0,
            RowStyle::Item | RowStyle::Category { .. } => 32.0,
            RowStyle::Result => 44.0,
            RowStyle::Entry => 40.0,
        }
    }
}

/// One row: icon, title, optional subtitle and trailing text or icon.
/// Emits `Clicked` on a left click, `ContextMenu` on a right click and
/// `Selected(Some(0))` when the pointer enters it.
#[derive(Debug)]
pub struct ListRow {
    style: RowStyle,
    icon: Option<IconRef>,
    title: String,
    subtitle: Option<String>,
    trailing: Option<String>,
    trailing_icon: Option<IconRef>,
    selected: bool,
    /// Marks the current choice (connected network, default device).
    current: bool,
    dimmed: bool,
    /// A header without side padding, in line with controls around it.
    flush: bool,
    press: Press,
}

impl ListRow {
    pub fn new(style: RowStyle, title: &str) -> Self {
        Self {
            style,
            icon: None,
            title: title.to_owned(),
            subtitle: None,
            trailing: None,
            trailing_icon: None,
            selected: false,
            current: false,
            dimmed: false,
            flush: false,
            press: Press::default(),
        }
    }

    pub fn icon(mut self, icon: IconRef) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn subtitle(mut self, s: &str) -> Self {
        self.subtitle = (!s.is_empty()).then(|| s.to_owned());
        self
    }

    pub fn trailing(mut self, s: &str) -> Self {
        self.trailing = (!s.is_empty()).then(|| s.to_owned());
        self
    }

    pub fn trailing_icon(mut self, icon: IconRef) -> Self {
        self.trailing_icon = Some(icon);
        self
    }

    pub fn current(mut self, current: bool) -> Self {
        self.current = current;
        self
    }

    pub fn dimmed(mut self, dimmed: bool) -> Self {
        self.dimmed = dimmed;
        self
    }

    pub fn flush(mut self) -> Self {
        self.flush = true;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn set_selected(&mut self, cx: &mut Cx<'_>, selected: bool) {
        if self.selected != selected {
            self.selected = selected;
            cx.request_paint();
        }
    }

    pub fn is_header(&self) -> bool {
        self.style == RowStyle::Header
    }
}

impl Widget for ListRow {
    fn speech(&self) -> Option<Speech> {
        let state = [&self.subtitle, &self.trailing];
        let state: Vec<&str> = state.into_iter().flatten().map(String::as_str).collect();
        Some(Speech::new(&self.title, "", state.join(", ")))
    }

    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let theme = cx.theme().clone();
        let w = if avail.w.is_finite() {
            avail.w
        } else {
            cx.text_width(&self.title, theme.fonts.ui) + 64.0
        };
        Size::new(w, self.style.height())
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let pal = &theme.palette;
        let r = cx.rect;
        if self.style == RowStyle::Header {
            let font = FontSpec {
                weight: 700,
                ..theme.fonts.small
            };
            let pad = if self.flush { 0.0 } else { 8.0 };
            let tr = Rect::new(r.x + pad, r.y + 6.0, r.w - 2.0 * pad, r.h - 10.0);
            p.text(tr, &self.title, font, pal.text_dim, Align::Start);
            let tw = p.measure(&self.title, font).ceil();
            let lx = tr.x + tw + 8.0;
            if lx < tr.right() {
                p.etched_h(lx, (tr.y + tr.h / 2.0).round(), tr.right() - lx);
            }
            return;
        }
        let hover = self.press.hover(cx.now);
        if self.selected {
            let look = theme.selection(true);
            p.plastic(r, theme.metrics.radius, &look);
        } else if hover > 0.0 {
            let look = faded_plastic(theme, hover * 0.8, false);
            p.plastic(r, theme.metrics.radius, &look);
        }
        let on_pink = self.selected;
        let icon_size = match self.style {
            RowStyle::Result => 32.0,
            _ => 24.0,
        };
        let mut x = r.x + 8.0;
        if let RowStyle::Category { open } = self.style {
            let ar = Rect::new(x, r.y, 10.0, r.h);
            let color = if on_pink { pal.white } else { pal.text_dim };
            let dir = if open {
                Direction::Down
            } else {
                Direction::Right
            };
            p.arrow(ar, dir, 3.0, color);
            x += 14.0;
        }
        let opacity = if self.dimmed { 0.5 } else { 1.0 };
        if let Some(icon) = &self.icon {
            let ir = Rect::new(
                x,
                (r.y + (r.h - icon_size) / 2.0).round(),
                icon_size,
                icon_size,
            );
            draw_icon(p, ir, icon, opacity);
            x = ir.right() + 8.0;
        }
        let mut right = r.right() - 8.0;
        if let Some(icon) = &self.trailing_icon {
            let ir = Rect::new(right - 16.0, (r.y + (r.h - 16.0) / 2.0).round(), 16.0, 16.0);
            draw_icon(p, ir, icon, opacity);
            right = ir.x - 6.0;
        }
        let dim = if on_pink {
            pal.pink_light
        } else {
            pal.text_dim
        };
        if let Some(t) = &self.trailing {
            let tw = p.measure(t, theme.fonts.small).ceil();
            let tr = Rect::new(right - tw, r.y, tw, r.h);
            p.text(tr, t, theme.fonts.small, dim, Align::End);
            right = tr.x - 8.0;
        }
        let shadow = on_pink.then(|| pal.wine.with_alpha(160));
        let title_color = if self.dimmed && !on_pink {
            pal.text_dim
        } else if on_pink {
            pal.white
        } else {
            pal.text
        };
        let title_font = if self.current || self.style == RowStyle::Result {
            theme.fonts.ui_bold
        } else {
            theme.fonts.ui
        };
        let w = (right - x).max(0.0);
        match &self.subtitle {
            Some(sub) => {
                let top = Rect::new(x, r.y + 3.0, w, r.h / 2.0 - 1.0);
                let bottom = Rect::new(x, r.y + r.h / 2.0, w, r.h / 2.0 - 3.0);
                p.text_shadowed(
                    top,
                    &self.title,
                    title_font,
                    title_color,
                    shadow,
                    Align::Start,
                );
                p.text(bottom, sub, theme.fonts.small, dim, Align::Start);
            }
            None => {
                let tr = Rect::new(x, r.y, w, r.h);
                p.text_shadowed(
                    tr,
                    &self.title,
                    title_font,
                    title_color,
                    shadow,
                    Align::Start,
                );
            }
        }
        if self.current && !on_pink {
            let d = p.dev(Rect::new(r.x + 2.0, r.y + 8.0, 2.0, r.h - 16.0));
            p.fill_dev(d, pal.pink);
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        if self.style == RowStyle::Header {
            return Response::Ignored;
        }
        if matches!(event, WidgetEvent::PointerEnter) {
            cx.emit(ActionKind::Selected(Some(0)));
        }
        match self.press.event(cx, &event) {
            Pressed::Click(MouseButton::Left) => {
                cx.emit(ActionKind::Clicked);
                Response::Handled
            }
            Pressed::Click(MouseButton::Right) => {
                let pos = cx.pointer().unwrap_or_else(|| cx.rect().center());
                cx.emit(ActionKind::ContextMenu { pos, row: None });
                Response::Handled
            }
            Pressed::Click(MouseButton::Middle) => Response::Handled,
            Pressed::Handled(r) => r,
            Pressed::No => Response::Ignored,
        }
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        cx.request_paint();
        self.press.animating(now)
    }

    fn cursor(&self, _pos: Point) -> CursorShape {
        CursorShape::Pointer
    }
}

// --- popup frame ----------------------------------------------------------

/// A popup over the bar: shadow, raised face, a title and one content child
/// (usually a column).
#[derive(Debug)]
pub struct PopupFrame {
    title: String,
    width: f32,
    padding: f32,
}

/// Room for the shadow around the face.
pub const POPUP_MARGIN: f32 = 6.0;
const TITLE_H: f32 = 36.0;

impl PopupFrame {
    pub fn new(title: &str, width: f32) -> Self {
        Self {
            title: title.to_owned(),
            width,
            padding: 12.0,
        }
    }

    /// Space between the face and the content (12 px by default).
    pub fn padding(mut self, padding: f32) -> Self {
        self.padding = padding;
        self
    }

    /// Total width including the shadow margin.
    pub fn outer_width(&self) -> f32 {
        self.width + 2.0 * POPUP_MARGIN
    }

    fn face(&self, r: Rect) -> Rect {
        r.inset(Insets::all(POPUP_MARGIN))
    }

    fn top(&self) -> f32 {
        if self.title.is_empty() {
            self.padding
        } else {
            TITLE_H + 4.0
        }
    }

    fn content(&self, r: Rect) -> Rect {
        let f = self.face(r);
        let (top, pad) = (self.top(), self.padding);
        Rect::new(f.x + pad, f.y + top, f.w - 2.0 * pad, f.h - top - pad)
    }
}

impl Widget for PopupFrame {
    fn measure(&mut self, cx: &mut Cx<'_>, _avail: Size) -> Size {
        let top = self.top();
        let inner_w = self.width - 2.0 * self.padding;
        let h = match cx.children().first() {
            Some(&c) => cx.measure(c, Size::new(inner_w, f32::INFINITY)).h,
            None => 0.0,
        };
        Size::new(
            self.outer_width(),
            (top + h + self.padding + 2.0 * POPUP_MARGIN).ceil(),
        )
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        let content = self.content(rect);
        if let Some(&c) = cx.children().first() {
            cx.place(c, content);
        }
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let f = self.face(cx.rect);
        popup_surface(p, f);
        if !self.title.is_empty() {
            let theme = p.theme();
            let tr = Rect::new(f.x + 12.0, f.y + 4.0, f.w - 24.0, TITLE_H - 6.0);
            p.text(
                tr,
                &self.title,
                theme.fonts.ui_bold,
                theme.palette.white,
                Align::Start,
            );
            p.etched_h(f.x + 12.0, f.y + TITLE_H, f.w - 24.0);
        }
    }

    fn accepts_drop(&self, payload: &DragPayload) -> bool {
        tray::is_symbol(payload)
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        // Clicks on the face stay in the popup.
        match event {
            WidgetEvent::Drop { payload, .. } => {
                cx.emit(tray::drop_command(usize::MAX, &payload.data));
                Response::Handled
            }
            WidgetEvent::Press { .. } | WidgetEvent::Release { .. } => Response::Handled,
            _ => Response::Ignored,
        }
    }
}

// --- calendar -----------------------------------------------------------

const CELL_W: f32 = 32.0;
const CELL_H: f32 = 26.0;
const WEEK_W: f32 = 32.0;
const HEAD_H: f32 = 32.0;

/// The month view with ISO weeks; arrows in the header step months and
/// emit `ValueChanged(-1 / 1)`, the title goes back to today
/// (`ValueChanged(0)`).
#[derive(Debug)]
pub struct CalendarView {
    grid: MonthGrid,
    hot: Option<u8>,
}

impl CalendarView {
    pub fn new(grid: MonthGrid) -> Self {
        Self { grid, hot: None }
    }

    pub fn set_grid(&mut self, cx: &mut Cx<'_>, grid: MonthGrid) {
        if self.grid != grid {
            self.grid = grid;
            cx.request_paint();
        }
    }

    fn arrows(r: Rect) -> (Rect, Rect) {
        (
            Rect::new(r.x, r.y + 4.0, 24.0, 24.0),
            Rect::new(r.right() - 24.0, r.y + 4.0, 24.0, 24.0),
        )
    }

    fn part_at(r: Rect, pos: Point) -> Option<u8> {
        let (a, b) = Self::arrows(r);
        if a.contains(pos) {
            Some(0)
        } else if b.contains(pos) {
            Some(2)
        } else if Rect::new(a.right(), r.y, b.x - a.right(), HEAD_H).contains(pos) {
            Some(1)
        } else {
            None
        }
    }
}

impl Widget for CalendarView {
    fn measure(&mut self, _cx: &mut Cx<'_>, _avail: Size) -> Size {
        Size::new(WEEK_W + 7.0 * CELL_W, HEAD_H + 4.0 + CELL_H * 7.0)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let pal = &theme.palette;
        let r = cx.rect;
        let (prev, next) = Self::arrows(r);
        for (i, a) in [(0u8, prev), (2u8, next)] {
            let look = faded_plastic(theme, if self.hot == Some(i) { 1.0 } else { 0.6 }, false);
            p.plastic(a, theme.metrics.radius, &look);
            let dir = if i == 0 {
                Direction::Left
            } else {
                Direction::Right
            };
            p.arrow(a, dir, 4.0, pal.text);
        }
        let title_color = if self.hot == Some(1) {
            pal.pink_light
        } else {
            pal.white
        };
        p.text(
            Rect::new(prev.right(), r.y, next.x - prev.right(), HEAD_H),
            &self.grid.title(),
            theme.fonts.ui_bold,
            title_color,
            Align::Center,
        );
        let top = r.y + HEAD_H + 4.0;
        let small = theme.fonts.small;
        p.text(
            Rect::new(r.x, top, WEEK_W, CELL_H),
            tr("KW"),
            small,
            pal.text_disabled,
            Align::Center,
        );
        for (i, (d, weekend)) in self.grid.weekdays().into_iter().enumerate() {
            let cr = Rect::new(r.x + WEEK_W + i as f32 * CELL_W, top, CELL_W, CELL_H);
            let color = if weekend {
                pal.pink_light
            } else {
                pal.text_dim
            };
            p.text(
                cr,
                tr(d),
                FontSpec {
                    weight: 700,
                    ..small
                },
                color,
                Align::Center,
            );
        }
        p.etched_h(r.x, top + CELL_H, r.w);
        for (wi, week) in self.grid.weeks.iter().enumerate() {
            let y = top + CELL_H * (wi as f32 + 1.0) + 1.0;
            p.text(
                Rect::new(r.x, y, WEEK_W, CELL_H),
                &week.number.to_string(),
                small,
                pal.text_disabled,
                Align::Center,
            );
            for (di, day) in week.days.iter().enumerate() {
                let cr = Rect::new(r.x + WEEK_W + di as f32 * CELL_W, y, CELL_W, CELL_H);
                let text = day.day.to_string();
                if day.today {
                    let look = theme.selection(true);
                    p.plastic(cr.inflate(-2.0), theme.metrics.radius, &look);
                    p.text_shadowed(
                        cr,
                        &text,
                        theme.fonts.ui_bold,
                        pal.white,
                        Some(pal.wine),
                        Align::Center,
                    );
                    continue;
                }
                let color = if !day.current {
                    pal.text_disabled
                } else if day.weekend {
                    pal.pink_light
                } else {
                    pal.text
                };
                p.text(cr, &text, theme.fonts.ui, color, Align::Center);
            }
        }
        let _ = Fill::Solid(pal.ink);
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        let r = cx.rect();
        match event {
            WidgetEvent::PointerMove(pos) => {
                let hot = Self::part_at(r, pos);
                if hot != self.hot {
                    self.hot = hot;
                    cx.request_paint();
                }
                Response::Handled
            }
            WidgetEvent::PointerLeave => {
                self.hot = None;
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                ..
            } => {
                if let Some(part) = Self::part_at(r, pos) {
                    cx.emit(ActionKind::ValueChanged(f64::from(part) - 1.0));
                }
                Response::Handled
            }
            WidgetEvent::Scroll { delta, .. } => {
                let y = match delta {
                    orbit_kit::event::ScrollDelta::Lines { y, .. } => y,
                    orbit_kit::event::ScrollDelta::Pixels { y, .. } => y / 48.0,
                };
                if y.abs() >= 0.5 {
                    cx.emit(ActionKind::ValueChanged(f64::from(y.signum())));
                }
                Response::Handled
            }
            WidgetEvent::Key(k) if k.pressed => {
                let step = match k.keysym {
                    Keysym::PAGE_UP | Keysym::LEFT => -1.0,
                    Keysym::PAGE_DOWN | Keysym::RIGHT => 1.0,
                    Keysym::HOME => 0.0,
                    _ => return Response::Ignored,
                };
                cx.emit(ActionKind::ValueChanged(step));
                Response::Handled
            }
            _ => Response::Ignored,
        }
    }

    fn focusable(&self) -> bool {
        true
    }
}
