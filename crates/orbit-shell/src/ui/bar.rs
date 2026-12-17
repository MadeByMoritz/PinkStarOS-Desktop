// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The widgets on the panel bar: desktop switcher, window list, status and
//! tray buttons, clock, the "show desktop" strip and the panel root that
//! arranges them around the centred start orb.

use std::time::{Duration, Instant};

use orbit_kit::event::{MouseButton, ScrollDelta};
use orbit_kit::geom::{IRect, Point, Rect, Size};
use orbit_kit::painter::{Align, Painter};
use orbit_kit::text::FontSpec;
use orbit_kit::theme::{PlasticKind, VisualState};
use orbit_kit::widget::{CursorShape, DragPayload, PaintCx, Response, WidgetEvent};
use orbit_kit::{ActionKind, Cx, Widget, WidgetId};

use super::common::{
    badge, bar_surface, centered, draw_icon, faded_plastic, tool_face, IconRef, Press, Pressed,
    BAR_HEIGHT, ORB,
};
use super::tray;
use crate::model::tasks::{page_tasks, DesktopCell, TaskPages};

/// Width of the search field left of the orb.
pub const SEARCH_WIDTH: f32 = 150.0;
const SEARCH_HEIGHT: f32 = 28.0;
const SWITCH_CELL: Size = Size::new(15.0, 24.0);
const TASK_HEIGHT: f32 = 32.0;
const TASK_MAX: f32 = 200.0;
const TASK_MIN_LABEL: f32 = 96.0;
/// Width of an entry without its title.
const TASK_ICON_ONLY: f32 = 32.0;
const TASK_GAP: f32 = 4.0;
/// Width of the page indicator (arrow, dot, arrow).
const PAGER: f32 = 18.0;
/// Touchpad pixels that flip one page.
const PAGE_SCROLL: f32 = 40.0;
const STRIP: f32 = 10.0;
/// One pulse of an urgent window entry and how many it does.
const PULSE: Duration = Duration::from_millis(1200);
const PULSES: u32 = 4;

fn wheel_steps(delta: ScrollDelta) -> f32 {
    match delta {
        ScrollDelta::Lines { y, .. } => y,
        ScrollDelta::Pixels { y, .. } => y / 48.0,
    }
}

// --- desktop switcher -------------------------------------------------

/// Numbered cells in a sunken well; the active one is pink plastic,
/// occupied ones show their number bright with a dot below.
#[derive(Debug, Default)]
pub struct DesktopSwitcher {
    cells: Vec<DesktopCell>,
    hot: Option<usize>,
    pressed: Option<usize>,
    /// Accumulated touchpad scrolling.
    wheel: f32,
}

impl DesktopSwitcher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_cells(&mut self, cx: &mut Cx<'_>, cells: Vec<DesktopCell>) {
        if self.cells != cells {
            if self.cells.len() != cells.len() {
                self.hot = None;
                self.pressed = None;
                cx.request_layout();
            }
            self.cells = cells;
            cx.request_paint();
        }
    }

    fn cell_rect(&self, r: Rect, i: usize) -> Rect {
        Rect::new(
            r.x + 2.0 + i as f32 * SWITCH_CELL.w,
            r.y + ((r.h - SWITCH_CELL.h) / 2.0).round(),
            SWITCH_CELL.w,
            SWITCH_CELL.h,
        )
    }

    fn index_at(&self, r: Rect, pos: Point) -> Option<usize> {
        (0..self.cells.len()).find(|&i| self.cell_rect(r, i).contains(pos))
    }
}

impl Widget for DesktopSwitcher {
    fn measure(&mut self, _cx: &mut Cx<'_>, _avail: Size) -> Size {
        Size::new(
            self.cells.len() as f32 * SWITCH_CELL.w + 4.0,
            SWITCH_CELL.h + 4.0,
        )
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let pal = &theme.palette;
        let r = cx.rect;
        p.sunken(r, theme.metrics.radius, pal.field);
        let font = theme.fonts.small;
        let bold = FontSpec {
            weight: 700,
            ..font
        };
        for (i, c) in self.cells.iter().enumerate() {
            let cr = self.cell_rect(r, i);
            let hot = self.hot == Some(i);
            if c.active {
                let look = theme.plastic(
                    PlasticKind::Accent,
                    VisualState {
                        hover: if hot { 0.6 } else { 0.0 },
                        pressed: false,
                        disabled: false,
                    },
                );
                p.plastic(cr.inflate(-1.0), 3.0, &look);
            } else if hot || self.pressed == Some(i) {
                let look = faded_plastic(theme, 1.0, self.pressed == Some(i));
                p.plastic(cr.inflate(-1.0), 3.0, &look);
            } else if c.urgent {
                p.round_rect(
                    cr.inflate(-1.0),
                    3.0,
                    orbit_kit::painter::Fill::Solid(pal.pink.with_alpha(70)),
                );
            }
            let color = if c.active {
                pal.white
            } else if c.occupied {
                pal.text
            } else {
                pal.text_disabled
            };
            let label = Rect::new(cr.x, cr.y - 2.0, cr.w, cr.h);
            let f = if c.occupied || c.active { bold } else { font };
            if c.active {
                p.text_shadowed(
                    label,
                    &c.index.to_string(),
                    f,
                    color,
                    Some(pal.wine.with_alpha(190)),
                    Align::Center,
                );
            } else {
                p.text(label, &c.index.to_string(), f, color, Align::Center);
            }
            if c.occupied {
                let dot_color = if c.active { pal.white } else { pal.pink };
                let d = p.dev(Rect::new(
                    cr.x + cr.w / 2.0 - 1.0,
                    cr.bottom() - 5.0,
                    2.0,
                    2.0,
                ));
                p.fill_dev(d, dot_color);
            }
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        let r = cx.rect();
        match event {
            WidgetEvent::PointerMove(pos) => {
                let hot = self.index_at(r, pos);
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
                self.pressed = self.index_at(r, pos);
                cx.request_paint();
                Response::Capture
            }
            WidgetEvent::Release { pos, .. } => {
                let pressed = self.pressed.take();
                if pressed.is_some() && pressed == self.index_at(r, pos) {
                    if let Some(i) = pressed {
                        cx.emit(ActionKind::Activated(i));
                    }
                }
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::Scroll { delta, .. } => {
                self.wheel += wheel_steps(delta);
                while self.wheel.abs() >= 1.0 {
                    let step = self.wheel.signum();
                    self.wheel -= step;
                    cx.emit(ActionKind::ValueChanged(f64::from(step)));
                }
                Response::Handled
            }
            _ => Response::Ignored,
        }
    }

    fn cursor(&self, _pos: Point) -> CursorShape {
        CursorShape::Pointer
    }
}

// --- window list ----------------------------------------------------------

/// What the window list shows of one window.
#[derive(Debug, Clone, PartialEq)]
pub struct TaskView {
    pub id: u64,
    pub title: String,
    pub icon: IconRef,
    pub active: bool,
    pub minimized: bool,
    pub urgent: bool,
}

/// The entries of the active desktop: plastic buttons that shrink while
/// there is room. When there are too many they are split into pages; the
/// mouse wheel flips through them and an indicator (arrow, dot, arrow) at
/// the end shows where the rest is.
#[derive(Debug, Default)]
pub struct TaskList {
    tasks: Vec<TaskView>,
    fit: Option<TaskPages>,
    page: usize,
    /// Entry whose page is shown at the next layout (the newly active one).
    reveal: Option<usize>,
    /// Touchpad scroll not yet turned into a page flip.
    scroll: f32,
    hot: Option<usize>,
    pressed: Option<(usize, MouseButton)>,
    /// When each urgent window started pulsing.
    urgent_since: Vec<(u64, Instant)>,
    /// Entries show their icon only.
    icons_only: bool,
}

/// Slot of the page indicator in hit tests.
const PAGER_SLOT: usize = usize::MAX;

impl TaskList {
    pub fn new() -> Self {
        Self::default()
    }

    /// Show window titles, or only the icons.
    pub fn set_titles(&mut self, cx: &mut Cx<'_>, titles: bool) {
        if self.icons_only == titles {
            self.icons_only = !titles;
            self.fit = None;
            cx.request_layout();
            cx.request_paint();
        }
    }

    pub fn tasks(&self) -> &[TaskView] {
        &self.tasks
    }

    pub fn set_tasks(&mut self, cx: &mut Cx<'_>, tasks: Vec<TaskView>) {
        if self.tasks == tasks {
            return;
        }
        let now = cx.now();
        self.urgent_since
            .retain(|(id, _)| tasks.iter().any(|t| t.id == *id && t.urgent));
        for t in tasks.iter().filter(|t| t.urgent) {
            if !self.urgent_since.iter().any(|(id, _)| *id == t.id) {
                self.urgent_since.push((t.id, now));
                cx.animate();
            }
        }
        let active = |list: &[TaskView]| list.iter().find(|t| t.active).map(|t| t.id);
        if active(&tasks) != active(&self.tasks) || tasks.len() > self.tasks.len() {
            // Follow the focus, and show a window that was just opened.
            self.reveal = tasks.iter().position(|t| t.active);
        }
        self.tasks = tasks;
        self.fit = None;
        self.hot = None;
        cx.request_layout();
        cx.request_paint();
    }

    fn fit(&self, w: f32) -> TaskPages {
        let (max, min) = if self.icons_only {
            (TASK_ICON_ONLY, TASK_ICON_ONLY)
        } else {
            (TASK_MAX, TASK_MIN_LABEL)
        };
        page_tasks(self.tasks.len(), w, max, min, PAGER, TASK_GAP)
    }

    /// The page in view and how many there are.
    pub fn page(&self) -> (usize, usize) {
        let pages = self.fit.map_or(1, |f| f.pages.max(1));
        (self.page.min(pages - 1), pages)
    }

    /// Flip `by` pages; returns whether the page changed.
    fn flip(&mut self, by: isize) -> bool {
        let (page, pages) = self.page();
        let to = page.saturating_add_signed(by).min(pages - 1);
        self.page = to;
        to != page
    }

    /// Where the page indicator sits inside `r`, if there are pages.
    pub fn pager_rect(&self, r: Rect) -> Option<Rect> {
        self.slots(r)
            .into_iter()
            .find(|(i, _)| *i == PAGER_SLOT)
            .map(|(_, s)| s)
    }

    fn slots(&self, r: Rect) -> Vec<(usize, Rect)> {
        let fit = self.fit.unwrap_or_else(|| self.fit(r.w));
        if fit.per_page == 0 {
            return Vec::new();
        }
        let y = r.y + ((r.h - TASK_HEIGHT) / 2.0).round();
        let page = self.page.min(fit.pages.saturating_sub(1));
        let first = page * fit.per_page;
        let last = (first + fit.per_page).min(self.tasks.len());
        let mut out: Vec<(usize, Rect)> = (first..last)
            .enumerate()
            .map(|(k, i)| {
                (
                    i,
                    Rect::new(
                        r.x + k as f32 * (fit.width + TASK_GAP),
                        y,
                        fit.width,
                        TASK_HEIGHT,
                    ),
                )
            })
            .collect();
        if fit.pages > 1 {
            let x = r.x + fit.per_page as f32 * (fit.width + TASK_GAP);
            out.push((PAGER_SLOT, Rect::new(x, y, PAGER, TASK_HEIGHT)));
        }
        out
    }

    /// Arrow up, dot, arrow down: the arrows light up where more entries
    /// wait, the dot marks that the list is split at all.
    fn paint_pager(&self, p: &mut Painter<'_>, r: Rect, hot: bool) {
        use orbit_kit::painter::Direction;
        let pal = p.theme().palette.clone();
        let (page, pages) = self.page();
        let third = (r.h / 3.0).floor();
        let lit = if hot { pal.white } else { pal.text };
        let off = pal.text_dim.fade(0.45);
        let up = Rect::new(r.x, r.y, r.w, third);
        let down = Rect::new(r.x, r.bottom() - third, r.w, third);
        p.arrow(up, Direction::Up, 4.0, if page > 0 { lit } else { off });
        p.arrow(
            down,
            Direction::Down,
            4.0,
            if page + 1 < pages { lit } else { off },
        );
        let dot = centered(r, 5.0);
        p.round_rect(dot, 2.5, orbit_kit::painter::Fill::Solid(pal.pink));
    }

    fn slot_at(&self, r: Rect, pos: Point) -> Option<(usize, Rect)> {
        self.slots(r).into_iter().find(|(_, s)| s.contains(pos))
    }

    fn pulse(&self, id: u64, now: Instant) -> f32 {
        let Some((_, since)) = self.urgent_since.iter().find(|(i, _)| *i == id) else {
            return 0.0;
        };
        let t = now.saturating_duration_since(*since);
        if t >= PULSE * PULSES {
            // After pulsing it stays tinted until the window is seen.
            return 0.55;
        }
        let phase = t.as_secs_f32() / PULSE.as_secs_f32() * std::f32::consts::TAU;
        0.55 - 0.45 * phase.cos()
    }

    fn paint_task(&self, p: &mut Painter<'_>, r: Rect, t: &TaskView, hot: bool, now: Instant) {
        let theme = p.theme();
        let pal = &theme.palette;
        let m = &theme.metrics;
        let pressed = self.pressed.is_some_and(|(i, b)| {
            b == MouseButton::Left && self.tasks.get(i).is_some_and(|x| x.id == t.id)
        });
        let sunk = t.active || pressed;
        let rest = if t.minimized { 0.35 } else { 0.7 };
        let look = faded_plastic(theme, if hot { 1.0 } else { rest }, sunk);
        p.plastic(r, m.radius, &look);
        let pulse = if t.urgent { self.pulse(t.id, now) } else { 0.0 };
        if pulse > 0.0 {
            let mut pink = theme.plastic(PlasticKind::Accent, VisualState::default());
            pink.top = pink.top.fade(pulse);
            pink.mid = pink.mid.fade(pulse);
            pink.bottom = pink.bottom.fade(pulse);
            pink.outline = pink.outline.fade(pulse);
            pink.sheen_top = (f32::from(pink.sheen_top) * pulse) as u8;
            pink.gloss_line = (f32::from(pink.gloss_line) * pulse) as u8;
            p.plastic(r, m.radius, &pink);
        }
        if t.active {
            let d = p.dev(r);
            let h = p.hair();
            let line = p.px(m.accent_line);
            let corner = p.px(m.radius);
            p.fill_dev(
                IRect::new(d.x + corner, d.bottom() - h - line, d.w - 2 * corner, line),
                pal.pink,
            );
        }
        let shift = if sunk { 1.0 } else { 0.0 };
        let opacity = if t.minimized { 0.5 } else { 1.0 };
        let icon = Rect::new(
            r.x + 8.0,
            (r.y + (r.h - 16.0) / 2.0 + shift).round(),
            16.0,
            16.0,
        );
        draw_icon(p, icon, &t.icon, opacity);
        if !self.icons_only {
            let tr = Rect::new(
                icon.right() + 6.0,
                r.y + shift,
                r.right() - icon.right() - 14.0,
                r.h,
            );
            let color = if t.minimized {
                pal.text_dim
            } else if t.active {
                pal.white
            } else {
                pal.text
            };
            let font = if t.active {
                theme.fonts.ui_bold
            } else {
                theme.fonts.ui
            };
            p.text_shadowed(
                tr,
                &t.title,
                font,
                color,
                Some(pal.ink.with_alpha(200)),
                Align::Start,
            );
        }
    }
}

impl Widget for TaskList {
    fn measure(&mut self, _cx: &mut Cx<'_>, avail: Size) -> Size {
        let w = if avail.w.is_finite() { avail.w } else { 0.0 };
        Size::new(w, TASK_HEIGHT)
    }

    fn layout(&mut self, _cx: &mut Cx<'_>, rect: Rect) {
        let fit = self.fit(rect.w);
        self.fit = Some(fit);
        if let Some(i) = self.reveal.take() {
            if let Some(page) = i.checked_div(fit.per_page) {
                self.page = page;
            }
        }
        self.page = self.page.min(fit.pages.saturating_sub(1));
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        for (i, r) in self.slots(cx.rect) {
            let hot = self.hot == Some(i);
            if i == PAGER_SLOT {
                self.paint_pager(p, r, hot);
            } else if let Some(t) = self.tasks.get(i) {
                self.paint_task(p, r, t, hot, cx.now);
            }
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        let r = cx.rect();
        match event {
            WidgetEvent::PointerMove(pos) => {
                let hot = self.slot_at(r, pos).map(|(i, _)| i);
                if hot != self.hot {
                    self.hot = hot;
                    cx.request_paint();
                }
                Response::Handled
            }
            WidgetEvent::PointerLeave => {
                if self.hot.take().is_some() {
                    cx.request_paint();
                }
                Response::Handled
            }
            WidgetEvent::Press { pos, button, .. } => match self.slot_at(r, pos) {
                Some((i, _)) => {
                    self.pressed = Some((i, button));
                    cx.request_paint();
                    Response::Capture
                }
                None => Response::Ignored,
            },
            WidgetEvent::Release { pos, button, .. } => {
                let pressed = self.pressed.take();
                cx.request_paint();
                let Some((i, b)) = pressed else {
                    return Response::Handled;
                };
                let Some((at, slot)) = self.slot_at(r, pos) else {
                    return Response::Handled;
                };
                if at != i || b != button {
                    return Response::Handled;
                }
                if i == PAGER_SLOT {
                    // Upper half goes back, lower half goes on.
                    let by = if pos.y < slot.y + slot.h / 2.0 { -1 } else { 1 };
                    if self.flip(by) {
                        self.hot = None;
                    }
                    return Response::Handled;
                }
                let Some(id) = self.tasks.get(i).map(|t| t.id) else {
                    return Response::Handled;
                };
                match button {
                    MouseButton::Left => cx.emit(ActionKind::Activated(i)),
                    MouseButton::Middle => cx.emit(ActionKind::Menu(format!("close:{id}"))),
                    MouseButton::Right => cx.emit(ActionKind::ContextMenu { pos, row: Some(i) }),
                }
                Response::Handled
            }
            WidgetEvent::Scroll { delta, .. } => {
                if self.page().1 < 2 {
                    return Response::Ignored;
                }
                let by = match delta {
                    ScrollDelta::Lines { y, .. } if y != 0.0 => y.signum() as isize,
                    ScrollDelta::Lines { .. } => 0,
                    ScrollDelta::Pixels { y, .. } => {
                        self.scroll += y;
                        let steps = (self.scroll / PAGE_SCROLL).trunc();
                        self.scroll -= steps * PAGE_SCROLL;
                        steps as isize
                    }
                };
                if by != 0 && self.flip(by) {
                    self.hot = None;
                    cx.request_paint();
                }
                Response::Handled
            }
            _ => Response::Ignored,
        }
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        cx.request_paint();
        self.urgent_since
            .iter()
            .any(|(_, since)| now.saturating_duration_since(*since) < PULSE * PULSES)
    }
}

// --- status and tray buttons ----------------------------------------------

/// A flat button on the bar with an icon or a short text, an optional count
/// badge, and a sunk look while its popup is open.
#[derive(Debug)]
pub struct BarButton {
    icon: Option<IconRef>,
    text: Option<String>,
    /// Short text right of the icon.
    label: Option<String>,
    badge: usize,
    open: bool,
    width: f32,
    press: Press,
    wheel: f32,
}

impl BarButton {
    pub fn icon(icon: IconRef) -> Self {
        Self {
            icon: Some(icon),
            text: None,
            label: None,
            badge: 0,
            open: false,
            width: 28.0,
            press: Press::default(),
            wheel: 0.0,
        }
    }

    /// Narrower, for an arrow.
    pub fn small(mut self) -> Self {
        self.width = 20.0;
        self
    }

    pub fn text(text: &str) -> Self {
        Self {
            icon: None,
            text: Some(text.to_owned()),
            width: 32.0,
            ..Self::icon(IconRef::named(""))
        }
    }

    pub fn set_icon(&mut self, cx: &mut Cx<'_>, icon: IconRef) {
        if self.icon.as_ref() != Some(&icon) {
            self.icon = Some(icon);
            cx.request_paint();
        }
    }

    pub fn set_text(&mut self, cx: &mut Cx<'_>, text: &str) {
        if self.text.as_deref() != Some(text) {
            self.text = Some(text.to_owned());
            cx.request_paint();
        }
    }

    pub fn set_label(&mut self, cx: &mut Cx<'_>, label: Option<String>) {
        if self.label != label {
            self.label = label;
            cx.request_layout();
            cx.request_paint();
        }
    }

    pub fn set_badge(&mut self, cx: &mut Cx<'_>, count: usize) {
        if self.badge != count {
            self.badge = count;
            cx.request_paint();
        }
    }

    pub fn set_open(&mut self, cx: &mut Cx<'_>, open: bool) {
        if self.open != open {
            self.open = open;
            cx.request_paint();
        }
    }
}

impl Widget for BarButton {
    fn measure(&mut self, cx: &mut Cx<'_>, _avail: Size) -> Size {
        let label = self.label.as_ref().map_or(0.0, |l| {
            let font = cx.theme().fonts.small;
            cx.text_width(l, font).ceil() + 5.0
        });
        Size::new(self.width + label, 32.0)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let r = cx.rect;
        let pressed = self.press.pressed() || self.open;
        tool_face(p, r, self.press.hover(cx.now), pressed);
        let shift = if pressed { 1.0 } else { 0.0 };
        let theme = p.theme();
        if let Some(text) = &self.text {
            let pal = &theme.palette;
            let font = FontSpec {
                weight: 700,
                ..theme.fonts.small
            };
            let tr = Rect::new(r.x, r.y + shift, r.w, r.h);
            p.text_shadowed(tr, text, font, pal.text, Some(pal.ink), Align::Center);
        } else if let Some(icon) = &self.icon {
            let face = Rect::new(r.x, r.y, self.width.min(r.w), r.h);
            let ir = centered(face.translate(0.0, shift), 24.0);
            if let Some(label) = &self.label {
                let at = Rect::new(face.right(), r.y + shift, r.right() - face.right(), r.h);
                p.text(
                    at,
                    label,
                    theme.fonts.small,
                    theme.palette.text,
                    Align::Start,
                );
            }
            draw_icon(p, ir, icon, 1.0);
            if self.badge > 0 {
                badge(p, ir, self.badge);
            }
        }
        if cx.focus_visible {
            p.focus_ring(r, theme.metrics.radius);
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        if let WidgetEvent::Scroll { delta, .. } = event {
            self.wheel += wheel_steps(delta);
            while self.wheel.abs() >= 1.0 {
                let step = self.wheel.signum();
                self.wheel -= step;
                cx.emit(ActionKind::ValueChanged(f64::from(step)));
            }
            return Response::Handled;
        }
        match self.press.event(cx, &event) {
            Pressed::Click(MouseButton::Left) => {
                cx.emit(ActionKind::Clicked);
                Response::Handled
            }
            Pressed::Click(MouseButton::Right) => {
                let r = cx.rect();
                cx.emit(ActionKind::ContextMenu {
                    pos: Point::new(r.x, r.y),
                    row: None,
                });
                Response::Handled
            }
            Pressed::Click(MouseButton::Middle) => {
                cx.emit(ActionKind::Menu("middle:".into()));
                Response::Handled
            }
            Pressed::Handled(r) => r,
            Pressed::No => match event {
                WidgetEvent::Activate => {
                    cx.emit(ActionKind::Clicked);
                    Response::Handled
                }
                _ => Response::Ignored,
            },
        }
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        cx.request_paint();
        self.press.animating(now)
    }
}

// --- clock ------------------------------------------------------------

/// Time over date, centred, clickable for the calendar.
#[derive(Debug, Default)]
pub struct Clock {
    time: String,
    date: Option<String>,
    open: bool,
    press: Press,
}

impl Clock {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&mut self, cx: &mut Cx<'_>, time: &str, date: Option<&str>) {
        if self.time != time || self.date.as_deref() != date {
            let relayout = self.time.len() != time.len() || self.date.is_some() != date.is_some();
            self.time = time.to_owned();
            self.date = date.map(str::to_owned);
            if relayout {
                cx.request_layout();
            }
            cx.request_paint();
        }
    }

    pub fn set_open(&mut self, cx: &mut Cx<'_>, open: bool) {
        if self.open != open {
            self.open = open;
            cx.request_paint();
        }
    }
}

impl Widget for Clock {
    fn measure(&mut self, cx: &mut Cx<'_>, _avail: Size) -> Size {
        let theme = cx.theme().clone();
        let t = cx.text_width(&self.time, theme.fonts.ui_bold);
        let d = self
            .date
            .as_ref()
            .map_or(0.0, |d| cx.text_width(d, theme.fonts.small));
        let w = (t.max(d) + 16.0).ceil();
        Size::new((w / 4.0).ceil() * 4.0, 36.0)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let r = cx.rect;
        let pressed = self.press.pressed() || self.open;
        tool_face(p, r, self.press.hover(cx.now), pressed);
        let theme = p.theme();
        let pal = &theme.palette;
        let shift = if pressed { 1.0 } else { 0.0 };
        match &self.date {
            Some(date) => {
                let top = Rect::new(r.x, r.y + 2.0 + shift, r.w, 17.0);
                let bottom = Rect::new(r.x, r.y + 18.0 + shift, r.w, 15.0);
                p.text_shadowed(
                    top,
                    &self.time,
                    theme.fonts.ui_bold,
                    pal.white,
                    Some(pal.ink),
                    Align::Center,
                );
                p.text_shadowed(
                    bottom,
                    date,
                    theme.fonts.small,
                    pal.light_text(),
                    Some(pal.ink),
                    Align::Center,
                );
            }
            None => {
                let tr = r.translate(0.0, shift);
                p.text_shadowed(
                    tr,
                    &self.time,
                    theme.fonts.ui_bold,
                    pal.white,
                    Some(pal.ink),
                    Align::Center,
                );
            }
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        match self.press.event(cx, &event) {
            Pressed::Click(MouseButton::Left) => {
                cx.emit(ActionKind::Clicked);
                Response::Handled
            }
            Pressed::Click(_) => Response::Handled,
            Pressed::Handled(r) => r,
            Pressed::No => Response::Ignored,
        }
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        cx.request_paint();
        self.press.animating(now)
    }
}

/// Light grey for secondary text on the bar.
trait LightText {
    fn light_text(&self) -> orbit_kit::theme::Rgba;
}

impl LightText for orbit_kit::theme::Palette {
    fn light_text(&self) -> orbit_kit::theme::Rgba {
        orbit_kit::theme::colors::LIGHT_GRAY
    }
}

// --- show desktop -----------------------------------------------------

/// The thin strip at the right end: minimizes everything, clicked again
/// brings it back.
#[derive(Debug, Default)]
pub struct ShowDesktop {
    press: Press,
}

impl ShowDesktop {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Widget for ShowDesktop {
    fn measure(&mut self, _cx: &mut Cx<'_>, _avail: Size) -> Size {
        Size::new(STRIP, BAR_HEIGHT)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let r = cx.rect;
        let theme = p.theme();
        let pal = &theme.palette;
        let hover = self.press.hover(cx.now);
        if hover > 0.0 || self.press.pressed() {
            let look = faded_plastic(theme, hover, self.press.pressed());
            p.plastic(
                Rect::new(r.x + 2.0, r.y + 4.0, r.w - 3.0, r.h - 6.0),
                2.0,
                &look,
            );
        }
        p.etched_v(r.x, r.y + 6.0, r.h - 10.0);
        let _ = pal;
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        match self.press.event(cx, &event) {
            Pressed::Click(MouseButton::Left) => {
                cx.emit(ActionKind::Clicked);
                Response::Handled
            }
            Pressed::Click(_) => Response::Handled,
            Pressed::Handled(r) => r,
            Pressed::No => Response::Ignored,
        }
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        cx.request_paint();
        self.press.animating(now)
    }
}

// --- panel root -------------------------------------------------------

/// The ids of the fixed parts of the bar, in the order they were added as
/// children of [`PanelRoot`].
#[derive(Debug, Clone, Copy)]
pub struct PanelParts {
    pub switcher: WidgetId,
    pub tasks: WidgetId,
    pub search: WidgetId,
    pub orb: WidgetId,
    /// Row with tray, status icons and clock.
    pub right: WidgetId,
    pub strip: WidgetId,
}

/// The bar at the bottom of its surface: the window list starts at the far
/// left, the orb sits in the exact middle with the search field right
/// before it and the desktop switcher right after it, and the status area
/// with the clock ends at the far right.
#[derive(Debug, Default)]
pub struct PanelRoot {
    /// The bar rectangle, for the search icon painted over the field.
    search: Option<Rect>,
    /// The bar hangs from the upper edge.
    top: bool,
}

impl PanelRoot {
    pub fn new(top: bool) -> Self {
        Self { search: None, top }
    }

    fn bar(&self, r: Rect) -> Rect {
        let y = if self.top {
            r.y
        } else {
            r.bottom() - BAR_HEIGHT
        };
        Rect::new(r.x, y, r.w, BAR_HEIGHT)
    }
}

impl Widget for PanelRoot {
    fn measure(&mut self, _cx: &mut Cx<'_>, avail: Size) -> Size {
        avail
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        let kids = cx.children();
        let [switcher, tasks, search, orb, right, strip] = kids[..] else {
            return;
        };
        let search_shown = !cx.props(search).hidden;
        let switcher_shown = !cx.props(switcher).hidden;
        let bar = self.bar(rect);
        let mid = |h: f32| bar.y + ((BAR_HEIGHT - h) / 2.0).round();
        let orb_r = Rect::new(
            (rect.x + (rect.w - ORB) / 2.0).round(),
            // The button stands out towards the middle of the screen.
            if self.top {
                rect.y
            } else {
                rect.bottom() - ORB
            },
            ORB,
            ORB,
        );
        cx.place(orb, orb_r);
        let search_r = Rect::new(
            orb_r.x - 10.0 - SEARCH_WIDTH,
            mid(SEARCH_HEIGHT),
            SEARCH_WIDTH,
            SEARCH_HEIGHT,
        );
        cx.place(search, search_r);
        self.search = search_shown.then_some(search_r);
        let strip_r = Rect::new(bar.right() - STRIP, bar.y, STRIP, BAR_HEIGHT);
        cx.place(strip, strip_r);
        let rs = cx.measure(right, Size::new(f32::INFINITY, BAR_HEIGHT));
        let ss = cx.measure(switcher, Size::new(f32::INFINITY, BAR_HEIGHT));
        // A hidden switcher leaves no gap: the status area may come up to
        // the start button.
        let sw_r = if switcher_shown {
            Rect::new(orb_r.right() + 10.0, mid(ss.h), ss.w, ss.h)
        } else {
            Rect::new(orb_r.right(), mid(0.0), 0.0, 0.0)
        };
        cx.place(switcher, sw_r);
        let right_x = (strip_r.x - 4.0 - rs.w).max(sw_r.right() + 8.0);
        cx.place(
            right,
            Rect::new(right_x, bar.y, strip_r.x - 4.0 - right_x, BAR_HEIGHT),
        );
        let tx = bar.x + 6.0;
        // Without the search field the window list runs up to the button.
        let tasks_end = if search_shown { search_r.x } else { orb_r.x };
        let tw = (tasks_end - 12.0 - tx).max(0.0);
        cx.place(tasks, Rect::new(tx, bar.y, tw, BAR_HEIGHT));
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        bar_surface(p, self.bar(cx.rect));
    }

    fn paint_over(&mut self, p: &mut Painter<'_>, _cx: &PaintCx) {
        if let Some(s) = self.search {
            let icon = Rect::new(s.right() - 22.0, s.y + (s.h - 16.0) / 2.0, 16.0, 16.0);
            p.icon(icon, "system-search", 0.7);
        }
    }

    // A symbol let go anywhere on the bar belongs to it; the gap between
    // the others is a small target.
    fn accepts_drop(&self, payload: &DragPayload) -> bool {
        tray::is_symbol(payload)
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        match event {
            WidgetEvent::DragEnter(_) | WidgetEvent::DragMove(_) | WidgetEvent::DragLeave => {
                Response::Handled
            }
            WidgetEvent::Drop { payload, .. } => {
                cx.emit(tray::drop_command(usize::MAX, &payload.data));
                Response::Handled
            }
            _ => Response::Ignored,
        }
    }
}
