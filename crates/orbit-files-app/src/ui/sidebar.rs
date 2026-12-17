// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The sidebar: places, bookmarks and drives in three sections. Drives
//! carry a usage bar and an eject button; every row takes dropped files,
//! and folders dropped between the bookmarks become bookmarks.

use crate::text;
use orbit_i18n::tr;
use orbit_kit::event::{Keysym, MouseButton};
use orbit_kit::geom::{Insets, Point, Rect, Size};
use orbit_kit::painter::{Align, Fill, Painter};
use orbit_kit::speech::Speech;
use orbit_kit::widget::{DragPayload, PaintCx, Response};
use orbit_kit::widgets::{ScrollPolicy, Scroller};
use orbit_kit::{ActionKind, Cx, Widget, WidgetEvent};

/// Height of a section title.
const TITLE_H: f32 = 26.0;
/// Extra height of a drive row for its usage bar.
const BAR_ROOM: f32 = 6.0;
const BAR_H: f32 = 3.0;
const EJECT: f32 = 20.0;
const PAD_X: f32 = 8.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Places,
    Bookmarks,
    Drives,
}

impl Section {
    fn title(self) -> &'static str {
        match self {
            Section::Places => text::section_places(),
            Section::Bookmarks => text::section_bookmarks(),
            Section::Drives => text::section_drives(),
        }
    }
}

/// A row of the sidebar.
#[derive(Debug, Clone, PartialEq)]
pub struct SideItem {
    pub section: Section,
    pub label: String,
    pub icon: String,
    /// Share of the drive in use, for mounted drives.
    pub usage: Option<f32>,
    /// Shows an eject button.
    pub eject: bool,
    /// Shown less bright: an unmounted drive.
    pub dim: bool,
    /// Files may be dropped on it.
    pub drop: bool,
    pub tooltip: Option<String>,
}

/// Commands the sidebar sends as [`ActionKind::Menu`].
pub fn eject_command(i: usize) -> String {
    format!("side-eject:{i}")
}

pub fn tab_command(i: usize) -> String {
    format!("side-tab:{i}")
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Line {
    Title(Section),
    Item(usize),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Placed {
    line: Line,
    y: f32,
    h: f32,
}

/// Lays out titles and rows from the top; sections without rows keep
/// their title only for bookmarks, which are a drop target even when
/// empty.
fn lines(items: &[SideItem], row_h: f32) -> Vec<Placed> {
    let mut out = Vec::new();
    let mut y = 0.0;
    for section in [Section::Places, Section::Bookmarks, Section::Drives] {
        let rows: Vec<usize> = (0..items.len())
            .filter(|&i| items[i].section == section)
            .collect();
        if rows.is_empty() && section != Section::Bookmarks {
            continue;
        }
        out.push(Placed {
            line: Line::Title(section),
            y,
            h: TITLE_H,
        });
        y += TITLE_H;
        for i in rows {
            let h = if items[i].usage.is_some() {
                row_h + BAR_ROOM
            } else {
                row_h
            };
            out.push(Placed {
                line: Line::Item(i),
                y,
                h,
            });
            y += h;
        }
    }
    out
}

#[derive(Debug)]
pub struct Sidebar {
    items: Vec<SideItem>,
    current: Option<usize>,
    /// Row with the keyboard cursor, while it differs from `current`.
    cursor: Option<usize>,
    placed: Vec<Placed>,
    row_h: f32,
    scroller: Scroller,
    hover: Option<usize>,
    hover_eject: bool,
    pressed_eject: Option<usize>,
    drop_on: Option<Line>,
}

impl Default for Sidebar {
    fn default() -> Self {
        Self::new()
    }
}

impl Sidebar {
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            current: None,
            cursor: None,
            placed: Vec::new(),
            row_h: 24.0,
            scroller: Scroller::new(ScrollPolicy::Never, ScrollPolicy::Auto),
            hover: None,
            hover_eject: false,
            pressed_eject: None,
            drop_on: None,
        }
    }

    pub fn items(&self) -> &[SideItem] {
        &self.items
    }

    pub fn set_items(&mut self, cx: &mut Cx<'_>, items: Vec<SideItem>, current: Option<usize>) {
        if items != self.items {
            self.items = items;
            self.hover = None;
            self.cursor = None;
            self.placed = lines(&self.items, self.row_h);
            cx.request_layout();
        }
        self.current = current;
        cx.request_paint();
    }

    fn content_h(&self) -> f32 {
        self.placed.last().map_or(0.0, |p| p.y + p.h)
    }

    fn line_rect(&self, p: &Placed, off: Point) -> Rect {
        let v = self.scroller.view();
        Rect::new(v.x, v.y + p.y - off.y, v.w, p.h)
    }

    fn line_at(&self, pos: Point, off: Point) -> Option<Line> {
        self.placed
            .iter()
            .find(|p| self.line_rect(p, off).contains(pos))
            .map(|p| p.line)
    }

    fn item_at(&self, pos: Point, off: Point) -> Option<usize> {
        match self.line_at(pos, off) {
            Some(Line::Item(i)) => Some(i),
            _ => None,
        }
    }

    fn eject_rect(&self, row: Rect) -> Rect {
        Rect::new(
            row.right() - EJECT - 6.0,
            row.y + ((self.row_h - EJECT) / 2.0).round(),
            EJECT,
            EJECT,
        )
    }

    fn on_eject(&self, i: usize, pos: Point, off: Point) -> bool {
        self.items.get(i).is_some_and(|it| it.eject)
            && self
                .placed
                .iter()
                .find(|p| p.line == Line::Item(i))
                .is_some_and(|p| self.eject_rect(self.line_rect(p, off)).contains(pos))
    }

    /// Bookmarks take a dropped folder between their rows or on their
    /// title; other rows take files.
    fn drop_line(&self, pos: Point, off: Point) -> Option<Line> {
        match self.line_at(pos, off)? {
            Line::Title(Section::Bookmarks) => Some(Line::Title(Section::Bookmarks)),
            Line::Item(i) if self.items[i].drop => Some(Line::Item(i)),
            Line::Item(i) if self.items[i].section == Section::Bookmarks => {
                Some(Line::Title(Section::Bookmarks))
            }
            _ => None,
        }
    }

    fn move_cursor(&mut self, cx: &mut Cx<'_>, step: isize) {
        if self.items.is_empty() {
            return;
        }
        let from = self.cursor.or(self.current);
        let n = self.items.len() as isize;
        let to = match from {
            Some(f) => (f as isize + step).clamp(0, n - 1) as usize,
            None => 0,
        };
        self.cursor = Some(to);
        if let Some(p) = self.placed.iter().find(|p| p.line == Line::Item(to)) {
            let r = Rect::new(0.0, p.y, 1.0, p.h);
            self.scroller.ensure_visible(cx, r, false);
        }
        cx.request_paint();
    }

    fn paint_row(&self, p: &mut Painter<'_>, cx: &PaintCx, i: usize, r: Rect) {
        let theme = p.theme();
        let (pal, m) = (&theme.palette, &theme.metrics);
        let item = &self.items[i];
        let selected = self.current == Some(i);
        let look = theme.row_selection(cx.focused, cx.window_active);
        let row = Rect::new(r.x, r.y, r.w, self.row_h);
        if selected {
            p.row_selection(
                r.inset(Insets::xy(2.0, 0.0)),
                m.radius - 1.0,
                &look,
                false,
                false,
            );
        } else if self.hover == Some(i) && !self.hover_eject {
            p.fill_rect(r, pal.hover);
        }
        if self.drop_on == Some(Line::Item(i)) {
            p.drop_highlight(r.inset(Insets::xy(2.0, 0.0)), m.radius - 2.0);
        }
        if cx.focused && cx.focus_visible && self.cursor.or(self.current) == Some(i) {
            p.outline(
                r.inset(Insets::xy(2.0, 0.0)),
                m.radius - 2.0,
                pal.pink_light,
            );
        }
        let s = m.icon_small;
        let ir = Rect::new(r.x + PAD_X, row.y + ((self.row_h - s) / 2.0).round(), s, s);
        p.icon(ir, &item.icon, if item.dim { 0.6 } else { 1.0 });
        let right = if item.eject {
            self.eject_rect(row).x - 4.0
        } else {
            r.right() - PAD_X
        };
        let text = Rect::new(
            ir.right() + 6.0,
            row.y,
            (right - ir.right() - 6.0).max(0.0),
            self.row_h,
        );
        let (color, shadow) = if selected {
            (look.text, look.text_shadow)
        } else if item.dim {
            (pal.text_dim, None)
        } else {
            (pal.text, None)
        };
        p.text_shadowed(
            text,
            &item.label,
            theme.fonts.ui,
            color,
            shadow,
            Align::Start,
        );
        if let Some(u) = item.usage {
            let bar = Rect::new(text.x, row.bottom() - 1.0, (right - text.x).max(0.0), BAR_H);
            p.round_rect(bar, 1.5, Fill::Solid(pal.ink.with_alpha(160)));
            let full = u.clamp(0.0, 1.0);
            let fill = if full > 0.9 {
                pal.pink
            } else {
                pal.pink_light.mix(pal.pink, 0.4)
            };
            let used = Rect::new(bar.x, bar.y, (bar.w * full).round(), bar.h);
            if used.w > 0.0 {
                p.round_rect(
                    used,
                    1.5,
                    Fill::Solid(if selected { pal.white } else { fill }),
                );
            }
        }
        if item.eject {
            let er = self.eject_rect(row);
            if self.hover == Some(i) && self.hover_eject {
                p.round_rect(er, 3.0, Fill::Solid(pal.hover.mix(pal.pink, 0.4)));
            }
            p.icon(er.inset(Insets::all(2.0)), "media-eject", 1.0);
        }
    }
}

impl Widget for Sidebar {
    fn speech(&self) -> Option<Speech> {
        let item = self.cursor.or(self.current).and_then(|i| self.items.get(i));
        let state = item.map(|i| i.label.clone()).unwrap_or_default();
        Some(Speech::new("", tr("Orte"), state))
    }

    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let m = &cx.theme().metrics;
        self.row_h = m.row_height;
        Size::new(avail.w.min(200.0), avail.h.min(self.content_h()))
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        self.row_h = cx.theme().metrics.row_height;
        self.placed = lines(&self.items, self.row_h);
        let inner = rect.inset(Insets::all(2.0));
        let content = Size::new(inner.w, self.content_h());
        self.scroller.set_geometry(cx, inner, content);
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let (pal, m) = (&theme.palette, &theme.metrics);
        p.sunken(cx.rect, m.radius, pal.field);
        let off = self.scroller.offset(cx.now);
        let view = self.scroller.view();
        p.push_clip(view);
        for pl in &self.placed {
            let r = self.line_rect(pl, off);
            if !p.visible(r) {
                continue;
            }
            match pl.line {
                Line::Title(s) => {
                    let t = Rect::new(r.x + PAD_X, r.y + 4.0, r.w - 2.0 * PAD_X, r.h - 4.0);
                    p.text(t, s.title(), theme.fonts.small, pal.text_dim, Align::Start);
                    if self.drop_on == Some(Line::Title(s)) {
                        let line = Rect::new(r.x + PAD_X, r.bottom() - 2.0, r.w - 2.0 * PAD_X, 2.0);
                        p.fill_rect(line, pal.pink);
                    }
                }
                Line::Item(i) => self.paint_row(p, cx, i, r),
            }
        }
        p.pop_clip();
    }

    fn paint_over(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        self.scroller.paint(p, cx.now, cx.disabled);
        if cx.focused && cx.focus_visible && self.cursor.or(self.current).is_none() {
            let radius = p.theme().metrics.radius;
            p.focus_ring(cx.rect, radius);
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        if let Some(r) = self.scroller.event(cx, &event) {
            return r;
        }
        let off = self.scroller.offset(cx.now());
        match event {
            WidgetEvent::PointerMove(pos) => {
                let hover = self.item_at(pos, off);
                let eject = hover.is_some_and(|i| self.on_eject(i, pos, off));
                if hover != self.hover || eject != self.hover_eject {
                    self.hover = hover;
                    self.hover_eject = eject;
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
                cx.request_focus();
                let Some(i) = self.item_at(pos, off) else {
                    return Response::Handled;
                };
                if self.on_eject(i, pos, off) {
                    self.pressed_eject = Some(i);
                    return Response::Capture;
                }
                self.cursor = None;
                cx.emit(ActionKind::Selected(Some(i)));
                Response::Handled
            }
            WidgetEvent::Release {
                pos,
                button: MouseButton::Left,
                ..
            } => {
                if let Some(i) = self.pressed_eject.take() {
                    if self.on_eject(i, pos, off) {
                        cx.emit(ActionKind::Menu(eject_command(i)));
                    }
                }
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Middle,
                ..
            } => {
                if let Some(i) = self.item_at(pos, off) {
                    cx.emit(ActionKind::Menu(tab_command(i)));
                }
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Right,
                ..
            } => {
                let row = self.item_at(pos, off);
                cx.emit(ActionKind::ContextMenu { pos, row });
                Response::Handled
            }
            WidgetEvent::Key(k) if k.pressed && !k.mods.ctrl && !k.mods.alt => match k.keysym {
                Keysym::UP => {
                    self.move_cursor(cx, -1);
                    Response::Handled
                }
                Keysym::DOWN => {
                    self.move_cursor(cx, 1);
                    Response::Handled
                }
                Keysym::HOME => {
                    self.cursor = None;
                    self.move_cursor(cx, -(self.items.len() as isize));
                    Response::Handled
                }
                Keysym::END => {
                    self.move_cursor(cx, self.items.len() as isize);
                    Response::Handled
                }
                k if k.is_enter() || k == Keysym::SPACE => {
                    if let Some(i) = self.cursor.or(self.current) {
                        self.cursor = None;
                        cx.emit(ActionKind::Selected(Some(i)));
                    }
                    Response::Handled
                }
                Keysym::MENU => {
                    let i = self.cursor.or(self.current);
                    let y = i
                        .and_then(|i| self.placed.iter().find(|p| p.line == Line::Item(i)))
                        .map_or(0.0, |p| self.line_rect(p, off).bottom());
                    let pos = Point::new(cx.rect().x + 24.0, y.max(cx.rect().y));
                    cx.emit(ActionKind::ContextMenu { pos, row: i });
                    Response::Handled
                }
                _ => Response::Ignored,
            },
            WidgetEvent::FocusIn(_) | WidgetEvent::FocusOut => {
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::DragEnter(_) => Response::Handled,
            WidgetEvent::DragMove(pos) => {
                let on = self.drop_line(pos, off);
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
                match self.drop_line(pos, off) {
                    Some(Line::Item(i)) => cx.emit(ActionKind::Dropped(payload, Some(i))),
                    Some(Line::Title(_)) => cx.emit(ActionKind::Dropped(payload, None)),
                    None => {}
                }
                Response::Handled
            }
            _ => Response::Ignored,
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: std::time::Instant) -> bool {
        self.scroller.animate(cx, now)
    }

    fn accepts_drop(&self, payload: &DragPayload) -> bool {
        payload.mime == "text/uri-list"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(section: Section, usage: Option<f32>) -> SideItem {
        SideItem {
            section,
            label: "x".into(),
            icon: "folder".into(),
            usage,
            eject: usage.is_some(),
            dim: false,
            drop: true,
            tooltip: None,
        }
    }

    #[test]
    fn sections_get_titles_and_drives_room_for_the_bar() {
        let items = vec![
            item(Section::Places, None),
            item(Section::Places, None),
            item(Section::Drives, Some(0.5)),
        ];
        let l = lines(&items, 24.0);
        let kinds: Vec<Line> = l.iter().map(|p| p.line).collect();
        assert_eq!(
            kinds,
            [
                Line::Title(Section::Places),
                Line::Item(0),
                Line::Item(1),
                // Empty bookmarks keep their title as a drop target.
                Line::Title(Section::Bookmarks),
                Line::Title(Section::Drives),
                Line::Item(2),
            ]
        );
        assert_eq!(l[5].h, 24.0 + BAR_ROOM);
        assert_eq!(l[5].y, 3.0 * TITLE_H + 48.0);
    }

    #[test]
    fn drops_between_bookmarks_add_one() {
        use orbit_kit::layout::Flex;
        use orbit_kit::theme::Theme;
        use orbit_kit::App;
        let mut app = App::new(Theme::default(), Size::new(240.0, 400.0), 1.0)
            .unwrap_or_else(|| panic!("no frame"));
        let root = app.add(Flex::column());
        let id = app.add_child(root, Sidebar::new());
        app.update_props(id, |p| p.flex = 1.0);
        app.set_root(root);
        let mut bookmark = item(Section::Bookmarks, None);
        bookmark.drop = false;
        let items = vec![item(Section::Places, None), bookmark];
        app.with_widget::<Sidebar, _>(id, |s, cx| s.set_items(cx, items, Some(0)));
        app.render();
        let s = app
            .widget::<Sidebar>(id)
            .unwrap_or_else(|| panic!("no sidebar"));
        let top = s.scroller.view().y;
        let x = s.scroller.view().x + 20.0;
        let off = Point::new(0.0, 0.0);
        let row = s.row_h;
        // On the place: drop files into it.
        let place = Point::new(x, top + TITLE_H + row / 2.0);
        assert_eq!(s.drop_line(place, off), Some(Line::Item(0)));
        // On the bookmark section: a new bookmark.
        let title = Point::new(x, top + TITLE_H + row + 4.0);
        assert_eq!(
            s.drop_line(title, off),
            Some(Line::Title(Section::Bookmarks))
        );
        let mark = Point::new(x, top + 2.0 * TITLE_H + row + 4.0);
        assert_eq!(
            s.drop_line(mark, off),
            Some(Line::Title(Section::Bookmarks))
        );
        assert_eq!(s.item_at(place, off), Some(0));
    }
}
