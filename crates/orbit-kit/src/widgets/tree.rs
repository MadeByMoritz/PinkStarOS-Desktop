// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Tree views: nested items with expanders and dotted branch lines, for
//! folder trees and outlines.

use std::time::Instant;

use orbit_i18n::tr;

use crate::app::Cx;
use crate::event::{KeyEvent, Keysym, Modifiers, MouseButton};
use crate::geom::{IRect, Insets, Point, Rect, Size};
use crate::painter::{Align, Direction, Painter};
use crate::speech::Speech;
use crate::theme::Rgba;
use crate::widget::{ActionKind, DragPayload, PaintCx, Response, Widget, WidgetEvent};
use crate::widgets::model::Picker;
use crate::widgets::scroll::Scroller;
use crate::widgets::wants_menu;

/// Room left of the outermost expanders.
const LEFT: f32 = 4.0;
/// Room between the icon and the label, and right of the label.
const GAP: f32 = 4.0;
/// Base to tip of an expander arrow.
const ARROW: f32 = 4.0;
/// Rows a tree asks for when nothing else decides its height.
const PREFERRED_ROWS: f32 = 8.0;

/// One item of a [`TreeView`] with its children.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TreeItem {
    /// Chosen by the application and reported in actions.
    pub id: usize,
    pub label: String,
    pub icon: Option<String>,
    /// Icon while expanded, like an open folder.
    pub icon_expanded: Option<String>,
    pub children: Vec<TreeItem>,
    /// Data dragged when the item is pulled out of the tree, like the
    /// folder of a places tree; `None` keeps the item in place.
    pub drag: Option<DragPayload>,
    /// Shows an expander before the children are known; the application
    /// fills them in with [`TreeView::set_children`] when it hears of the
    /// expansion.
    pub lazy: bool,
    pub expanded: bool,
}

impl TreeItem {
    pub fn new(id: usize, label: &str) -> Self {
        Self {
            id,
            label: label.to_owned(),
            ..Self::default()
        }
    }

    pub fn icon(mut self, name: &str) -> Self {
        self.icon = Some(name.to_owned());
        self
    }

    pub fn icon_expanded(mut self, name: &str) -> Self {
        self.icon_expanded = Some(name.to_owned());
        self
    }

    pub fn child(mut self, item: TreeItem) -> Self {
        self.children.push(item);
        self
    }

    /// Make the item a drag source carrying `payload`.
    pub fn drag(mut self, payload: DragPayload) -> Self {
        self.drag = Some(payload);
        self
    }

    pub fn lazy(mut self, lazy: bool) -> Self {
        self.lazy = lazy;
        self
    }

    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = expanded;
        self
    }

    fn expandable(&self) -> bool {
        self.lazy || !self.children.is_empty()
    }

    fn find(&self, id: usize, path: &mut Vec<usize>) -> bool {
        for (i, c) in self.children.iter().enumerate() {
            path.push(i);
            if c.id == id || c.find(id, path) {
                return true;
            }
            path.pop();
        }
        false
    }
}

/// A visible row: an item whose ancestors are all expanded.
#[derive(Debug, Clone, PartialEq)]
struct Row {
    /// Child indices from the roots down to the item.
    path: Vec<usize>,
    id: usize,
    expandable: bool,
    expanded: bool,
    /// For every level from 1 to the depth of the item: whether the item
    /// or its ancestor on that level is the last of its siblings, which
    /// decides where branch lines continue.
    last: Vec<bool>,
}

impl Row {
    fn depth(&self) -> usize {
        self.path.len() - 1
    }
}

fn flatten(items: &[TreeItem], path: &mut Vec<usize>, last: &mut Vec<bool>, out: &mut Vec<Row>) {
    for (i, item) in items.iter().enumerate() {
        path.push(i);
        let nested = path.len() > 1;
        if nested {
            last.push(i + 1 == items.len());
        }
        out.push(Row {
            path: path.clone(),
            id: item.id,
            expandable: item.expandable(),
            expanded: item.expanded && item.expandable(),
            last: last.clone(),
        });
        if item.expanded {
            flatten(&item.children, path, last, out);
        }
        if nested {
            last.pop();
        }
        path.pop();
    }
}

/// Nested items, each row with an expander, an icon and a label.
///
/// Selection is single. [`ActionKind::Selected`], [`ActionKind::Activated`],
/// [`ActionKind::Expanded`], [`ActionKind::ContextMenu`] and
/// [`ActionKind::Dropped`] carry item ids instead of row indices. Left and
/// Right collapse and expand or walk to the parent and the first child.
pub struct TreeView {
    roots: Vec<TreeItem>,
    rows: Vec<Row>,
    picker: Picker,
    scroller: Scroller,
    lines: bool,
    drop_mime: Option<String>,
    drop_row: Option<usize>,
    hover: Option<usize>,
    hover_expander: bool,
    row_h: f32,
    indent: f32,
    /// Where the left button went down on a draggable item, and its row.
    press_drag: Option<(Point, usize)>,
}

impl TreeView {
    pub fn new(roots: Vec<TreeItem>) -> Self {
        let mut tree = Self {
            roots,
            rows: Vec::new(),
            picker: Picker::default(),
            scroller: Scroller::vertical(),
            lines: true,
            drop_mime: None,
            drop_row: None,
            hover: None,
            hover_expander: false,
            row_h: 24.0,
            indent: 16.0,
            press_drag: None,
        };
        tree.rebuild();
        tree
    }

    /// Dotted lines from parents to their children (on by default).
    pub fn lines(mut self, lines: bool) -> Self {
        self.lines = lines;
        self
    }

    /// Take drops of this kind on items, like files dropped on folders.
    pub fn accept_drops(mut self, mime: &str) -> Self {
        self.drop_mime = Some(mime.to_owned());
        self
    }

    pub fn roots(&self) -> &[TreeItem] {
        &self.roots
    }

    /// Replace all items; the selection stays if its item still exists.
    pub fn set_roots(&mut self, cx: &mut Cx<'_>, roots: Vec<TreeItem>) {
        let selected = self.selected();
        self.roots = roots;
        self.rebuild_keeping(selected);
        cx.request_layout();
        cx.request_paint();
    }

    pub fn item(&self, id: usize) -> Option<&TreeItem> {
        let path = self.path_of(id)?;
        self.at(&path)
    }

    /// Change an item in place, like its label or icon.
    pub fn update(&mut self, cx: &mut Cx<'_>, id: usize, f: impl FnOnce(&mut TreeItem)) {
        let selected = self.selected();
        if let Some(item) = self.path_of(id).and_then(|p| self.at_mut(&p)) {
            f(item);
        }
        self.rebuild_keeping(selected);
        cx.request_layout();
        cx.request_paint();
    }

    /// Fill in the children of an item, usually a lazy one that was just
    /// expanded.
    pub fn set_children(&mut self, cx: &mut Cx<'_>, id: usize, children: Vec<TreeItem>) {
        self.update(cx, id, |item| {
            item.children = children;
            item.lazy = false;
        });
    }

    /// Expand or collapse an item; reports nothing.
    pub fn set_expanded(&mut self, cx: &mut Cx<'_>, id: usize, expanded: bool) {
        let selected = self.selected();
        if let Some(item) = self.path_of(id).and_then(|p| self.at_mut(&p)) {
            item.expanded = expanded;
        }
        // A selected item inside a collapsed one hands the selection up.
        let keep = match selected {
            Some(s) if !expanded && self.is_inside(s, id) => Some(id),
            s => s,
        };
        self.rebuild_keeping(keep);
        cx.request_layout();
        cx.request_paint();
    }

    /// The id of the selected item.
    pub fn selected(&self) -> Option<usize> {
        self.picker
            .sel
            .primary()
            .and_then(|r| self.rows.get(r))
            .map(|r| r.id)
    }

    /// Select an item, expanding its ancestors and scrolling it into view;
    /// reports nothing.
    pub fn select(&mut self, cx: &mut Cx<'_>, id: Option<usize>) {
        let Some(path) = id.and_then(|id| self.path_of(id)) else {
            self.picker.sel.clear();
            cx.request_paint();
            return;
        };
        for depth in 1..path.len() {
            if let Some(item) = self.at_mut(&path[..depth]) {
                item.expanded = true;
            }
        }
        self.rebuild_keeping(id);
        if let Some(r) = self.picker.sel.current() {
            self.reveal(cx, r);
        }
        cx.request_layout();
        cx.request_paint();
    }

    /// Rows shown, that is items whose ancestors are all expanded.
    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// Where an item's row is in window coordinates, if it is shown.
    pub fn row_rect(&self, id: usize) -> Option<Rect> {
        let row = self.rows.iter().position(|r| r.id == id)?;
        let view = self.scroller.view();
        let y = view.y + row as f32 * self.row_h - self.scroller.target().y;
        Some(Rect::new(view.x, y, view.w, self.row_h))
    }

    fn path_of(&self, id: usize) -> Option<Vec<usize>> {
        for (i, root) in self.roots.iter().enumerate() {
            let mut path = vec![i];
            if root.id == id || root.find(id, &mut path) {
                return Some(path);
            }
        }
        None
    }

    fn at(&self, path: &[usize]) -> Option<&TreeItem> {
        let (first, rest) = path.split_first()?;
        let mut item = self.roots.get(*first)?;
        for &i in rest {
            item = item.children.get(i)?;
        }
        Some(item)
    }

    fn at_mut(&mut self, path: &[usize]) -> Option<&mut TreeItem> {
        let (first, rest) = path.split_first()?;
        let mut item = self.roots.get_mut(*first)?;
        for &i in rest {
            item = item.children.get_mut(i)?;
        }
        Some(item)
    }

    /// Whether item `id` lies below item `ancestor`.
    fn is_inside(&self, id: usize, ancestor: usize) -> bool {
        let (Some(a), Some(b)) = (self.path_of(ancestor), self.path_of(id)) else {
            return false;
        };
        b.len() > a.len() && b.starts_with(&a)
    }

    fn rebuild(&mut self) {
        self.rows.clear();
        flatten(
            &self.roots,
            &mut Vec::new(),
            &mut Vec::new(),
            &mut self.rows,
        );
    }

    fn rebuild_keeping(&mut self, selected: Option<usize>) {
        self.rebuild();
        self.hover = None;
        match selected.and_then(|id| self.rows.iter().position(|r| r.id == id)) {
            Some(r) => self.picker.sel.select_only(r),
            None => self.picker.sel = Default::default(),
        }
    }

    fn reveal(&mut self, cx: &mut Cx<'_>, row: usize) {
        let rh = self.row_h;
        self.scroller
            .ensure_visible(cx, Rect::new(0.0, row as f32 * rh, 0.0, rh), false);
    }

    fn page(&self) -> usize {
        ((self.scroller.view().h / self.row_h).floor() as usize)
            .saturating_sub(1)
            .max(1)
    }

    fn report(&mut self, cx: &mut Cx<'_>) {
        cx.emit(ActionKind::Selected(self.selected()));
        cx.request_paint();
    }

    fn row_at(&self, pos: Point, off_y: f32) -> Option<usize> {
        let view = self.scroller.view();
        if !view.contains(pos) {
            return None;
        }
        let row = ((pos.y - view.y + off_y) / self.row_h).floor();
        (row >= 0.0 && (row as usize) < self.rows.len()).then_some(row as usize)
    }

    /// The visible part of a row at the vertical offset `off_y`.
    fn row_area(&self, row: usize, off_y: f32) -> Rect {
        let view = self.scroller.view();
        let y = view.y + row as f32 * self.row_h - off_y;
        Rect::new(view.x, y, view.w, self.row_h).intersect(&view)
    }

    /// Left edge of the expander column of an item at `depth`.
    fn expander_x(&self, depth: usize) -> f32 {
        self.scroller.view().x + LEFT + depth as f32 * self.indent
    }

    fn on_expander(&self, row: usize, pos: Point) -> bool {
        self.rows.get(row).is_some_and(|r| {
            let x = self.expander_x(r.depth());
            r.expandable && pos.x >= x && pos.x < x + self.indent
        })
    }

    /// Expand or collapse the item of `row` and tell the application.
    fn toggle(&mut self, cx: &mut Cx<'_>, row: usize) {
        let Some(r) = self.rows.get(row).filter(|r| r.expandable) else {
            return;
        };
        let (id, expanded) = (r.id, !r.expanded);
        let before = self.selected();
        self.set_expanded(cx, id, expanded);
        cx.emit(ActionKind::Expanded(id, expanded));
        if self.selected() != before {
            self.report(cx);
        }
    }

    /// The pointer moved with the button down on a draggable item: past
    /// the drag threshold the item leaves as a drag.
    fn pull(&mut self, cx: &mut Cx<'_>, pos: Point) {
        let Some((origin, row)) = self.press_drag else {
            return;
        };
        let threshold = cx.theme().metrics.drag_threshold;
        if (pos.x - origin.x).abs() <= threshold && (pos.y - origin.y).abs() <= threshold {
            return;
        }
        self.press_drag = None;
        let payload = self
            .rows
            .get(row)
            .and_then(|r| self.at(&r.path))
            .and_then(|item| item.drag.clone());
        if let Some(payload) = payload {
            cx.start_drag(payload);
        }
    }

    fn choose(&mut self, cx: &mut Cx<'_>, row: usize) {
        let changed = self.picker.navigate(row, Modifiers::NONE);
        self.reveal(cx, row);
        if changed {
            self.report(cx);
        }
        cx.request_paint();
    }

    fn press(&mut self, cx: &mut Cx<'_>, pos: Point, clicks: u32) -> Response {
        let off = self.scroller.offset(cx.now());
        let Some(row) = self.row_at(pos, off.y) else {
            return Response::Handled;
        };
        if self.on_expander(row, pos) {
            self.toggle(cx, row);
            return Response::Handled;
        }
        self.choose(cx, row);
        let draggable = self
            .rows
            .get(row)
            .and_then(|r| self.at(&r.path))
            .is_some_and(|item| item.drag.is_some());
        if clicks == 1 && draggable {
            // Pointer moves outside the tree still count towards the drag.
            self.press_drag = Some((pos, row));
            return Response::Capture;
        }
        if clicks == 2 {
            self.toggle(cx, row);
            if let Some(id) = self.selected() {
                cx.emit(ActionKind::Activated(id));
            }
        }
        Response::Handled
    }

    fn context_click(&mut self, cx: &mut Cx<'_>, pos: Point) -> Response {
        let off = self.scroller.offset(cx.now());
        if !self.scroller.view().contains(pos) {
            return Response::Handled;
        }
        let row = self.row_at(pos, off.y);
        if let Some(r) = row {
            self.choose(cx, r);
        }
        let id = row.and_then(|r| self.rows.get(r)).map(|r| r.id);
        cx.emit(ActionKind::ContextMenu { pos, row: id });
        Response::Handled
    }

    fn key(&mut self, cx: &mut Cx<'_>, k: &KeyEvent) -> Response {
        let cur = self.picker.sel.current();
        if wants_menu(k) {
            let view = self.scroller.view();
            let id = self.selected();
            let pos = match id.and_then(|id| self.row_rect(id)) {
                Some(r) => Point::new(
                    r.x + self.indent * 2.0,
                    r.bottom().clamp(view.y, view.bottom()),
                ),
                None => Point::new(view.x + LEFT, view.y + LEFT),
            };
            cx.emit(ActionKind::ContextMenu { pos, row: id });
            return Response::Handled;
        }
        if k.mods.alt || k.mods.ctrl || self.rows.is_empty() {
            return Response::Ignored;
        }
        let last = self.rows.len() - 1;
        let target = match k.keysym {
            Keysym::UP => Some(cur.map_or(0, |c| c.saturating_sub(1))),
            Keysym::DOWN => Some(cur.map_or(0, |c| (c + 1).min(last))),
            Keysym::PAGE_UP => Some(cur.map_or(0, |c| c.saturating_sub(self.page()))),
            Keysym::PAGE_DOWN => Some(cur.map_or(0, |c| (c + self.page()).min(last))),
            Keysym::HOME => Some(0),
            Keysym::END => Some(last),
            _ => None,
        };
        if let Some(t) = target {
            self.choose(cx, t);
            return Response::Handled;
        }
        let Some(c) = cur else {
            return match k.keysym {
                Keysym::LEFT | Keysym::RIGHT => {
                    self.choose(cx, 0);
                    Response::Handled
                }
                _ => self.typeahead(cx, k),
            };
        };
        let Some(row) = self.rows.get(c).cloned() else {
            return Response::Ignored;
        };
        match k.keysym {
            Keysym::RIGHT if row.expandable && !row.expanded => self.toggle(cx, c),
            Keysym::RIGHT if row.expanded && c < last => self.choose(cx, c + 1),
            Keysym::LEFT if row.expanded => self.toggle(cx, c),
            Keysym::LEFT => {
                let parent = &row.path[..row.path.len() - 1];
                if let Some(p) = self.rows.iter().position(|r| r.path == parent) {
                    self.choose(cx, p);
                }
            }
            Keysym::RIGHT => {}
            _ if k.keysym.is_enter() => {
                if self.picker.sel.contains(c) {
                    cx.emit(ActionKind::Activated(row.id));
                } else {
                    self.choose(cx, c);
                }
            }
            Keysym::SPACE => self.choose(cx, c),
            _ => return self.typeahead(cx, k),
        }
        Response::Handled
    }

    fn typeahead(&mut self, cx: &mut Cx<'_>, k: &KeyEvent) -> Response {
        let typed = k.text.as_deref().and_then(|t| t.chars().next());
        let Some(ch) = typed.filter(|c| !c.is_control()) else {
            return Response::Ignored;
        };
        let labels: Vec<String> = self
            .rows
            .iter()
            .map(|r| {
                self.at(&r.path)
                    .map_or_else(String::new, |i| i.label.clone())
            })
            .collect();
        let found = self.picker.typeahead(ch, cx.now(), labels.len(), |r| {
            labels.get(r).cloned().unwrap_or_default()
        });
        if let Some(r) = found {
            self.choose(cx, r);
        }
        Response::Handled
    }
}

/// A dotted line of single device pixels, every other one set, aligned to
/// even device coordinates so the dots of neighbouring rows line up.
fn dotted(p: &mut Painter<'_>, r: IRect, color: Rgba) {
    let h = p.hair();
    let step = 2 * h;
    if r.w > r.h {
        let start = r.x + (step - r.x.rem_euclid(step)) % step;
        for x in (start..r.right()).step_by(step as usize) {
            p.fill_dev(IRect::new(x, r.y, h, h), color);
        }
    } else {
        let start = r.y + (step - r.y.rem_euclid(step)) % step;
        for y in (start..r.bottom()).step_by(step as usize) {
            p.fill_dev(IRect::new(r.x, y, h, h), color);
        }
    }
}

impl TreeView {
    /// `opens` is set when the next row is a child of this one; the line
    /// to it then starts just below the open arrow.
    fn paint_lines(&self, p: &mut Painter<'_>, row: &Row, r: Rect, opens: bool, color: Rgba) {
        let depth = row.depth();
        let h = p.hair();
        let d = p.dev(r);
        let mid_y = d.y + d.h / 2;
        let dev_x = |p: &Painter<'_>, x: f32| p.dev(Rect::new(x, r.y, 0.0, 0.0)).x;
        let mid_x =
            |p: &Painter<'_>, level: usize| dev_x(p, self.expander_x(level) + self.indent / 2.0);
        if opens {
            let x = mid_x(p, depth);
            let top = mid_y + p.px(ARROW / 2.0 + GAP / 2.0);
            dotted(p, IRect::new(x, top, h, d.bottom() - top), color);
        }
        if depth == 0 {
            return;
        }
        // Lines of ancestors that have siblings below them pass through.
        for level in 1..depth {
            if !row.last[level - 1] {
                let x = mid_x(p, level - 1);
                dotted(p, IRect::new(x, d.y, h, d.h), color);
            }
        }
        let x = mid_x(p, depth - 1);
        let bottom = if row.last[depth - 1] {
            mid_y + h
        } else {
            d.bottom()
        };
        dotted(p, IRect::new(x, d.y, h, bottom - d.y), color);
        // The stub ends before the expander, or reaches the icon.
        let reach = if row.expandable {
            2.0
        } else {
            self.indent - 2.0
        };
        let end = dev_x(p, self.expander_x(depth) + reach);
        dotted(p, IRect::new(x, mid_y, end - x, h), color);
    }

    fn paint_rows(&self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let (pal, m) = (&theme.palette, &theme.metrics);
        let view = self.scroller.view();
        let off = self.scroller.offset(cx.now);
        let rh = self.row_h;
        let first = (off.y / rh).floor().max(0.0) as usize;
        let end = (((off.y + view.h) / rh).ceil().max(0.0) as usize).min(self.rows.len());
        let font = theme.fonts.ui;
        let look = theme.row_selection(cx.focused, cx.window_active);
        let line_color = pal.text_dim.with_alpha(140);
        p.push_clip(view);
        for (i, row) in self.rows.iter().enumerate().take(end).skip(first) {
            let r = Rect::new(view.x, view.y + i as f32 * rh - off.y, view.w, rh);
            let selected = self.picker.sel.contains(i);
            let hovered = self.hover == Some(i) && !cx.disabled;
            if selected {
                let sel = &self.picker.sel;
                let above = i > 0 && sel.contains(i - 1);
                let below = i + 1 < self.rows.len() && sel.contains(i + 1);
                p.row_selection(
                    r.inset(Insets::xy(1.0, 0.0)),
                    m.radius - 1.0,
                    &look,
                    above,
                    below,
                );
            } else if hovered && !self.hover_expander {
                p.fill_rect(r, pal.hover);
            }
            if self.drop_row == Some(i) {
                p.drop_highlight(r.inset(Insets::xy(1.0, 0.0)), m.radius - 2.0);
            }
            if self.lines {
                let opens = row.expanded
                    && self
                        .rows
                        .get(i + 1)
                        .is_some_and(|next| next.depth() > row.depth());
                self.paint_lines(p, row, r, opens, line_color);
            }
            let Some(item) = self.at(&row.path) else {
                continue;
            };
            let ex = self.expander_x(row.depth());
            if row.expandable {
                let er = Rect::new(ex, r.y, self.indent, rh);
                let color = if selected {
                    look.text
                } else if hovered && self.hover_expander {
                    pal.pink
                } else {
                    pal.text_dim
                };
                let dir = if row.expanded {
                    Direction::Down
                } else {
                    Direction::Right
                };
                p.arrow(er, dir, ARROW, color);
            }
            let mut x = ex + self.indent;
            let icon = if row.expanded {
                item.icon_expanded.as_ref().or(item.icon.as_ref())
            } else {
                item.icon.as_ref()
            };
            if let Some(name) = icon {
                let s = m.icon_small;
                let ir = Rect::new(x, r.y + ((rh - s) / 2.0).round(), s, s);
                p.icon(ir, name, if cx.disabled { 0.5 } else { 1.0 });
                x += s + GAP;
            }
            let (color, shadow) = if cx.disabled {
                (pal.text_disabled, None)
            } else if selected {
                (look.text, look.text_shadow)
            } else {
                (pal.text, None)
            };
            let tr = Rect::new(x, r.y, (r.right() - GAP - x).max(0.0), rh);
            p.text_shadowed(tr, &item.label, font, color, shadow, Align::Start);
            if cx.focused && cx.focus_visible && self.picker.sel.current() == Some(i) {
                let ring = if selected {
                    pal.white.with_alpha(150)
                } else {
                    pal.pink_light
                };
                p.outline(r.inset(Insets::xy(1.0, 0.0)), m.radius - 2.0, ring);
            }
        }
        p.pop_clip();
    }

    fn accepts(&self, payload: &DragPayload) -> bool {
        self.drop_mime.as_deref() == Some(payload.mime.as_str())
    }
}

impl Widget for TreeView {
    fn speech(&self) -> Option<Speech> {
        let item = self.selected().and_then(|id| self.item(id));
        let state = item.map(|i| i.label.clone()).unwrap_or_default();
        Some(Speech::new("", tr("Baum"), state))
    }

    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let m = &cx.theme().metrics;
        let w = 200.0 + m.scrollbar;
        let h = PREFERRED_ROWS * m.row_height + 2.0;
        Size::new(w.min(avail.w), h.min(avail.h))
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        let m = &cx.theme().metrics;
        self.row_h = m.row_height;
        self.indent = m.indent;
        let content = Size::new(0.0, self.rows.len() as f32 * self.row_h);
        self.scroller.set_geometry(cx, rect.inflate(-1.0), content);
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let (pal, m) = (&theme.palette, &theme.metrics);
        let face = if cx.disabled {
            pal.field.mix(pal.window, 0.5)
        } else {
            pal.field
        };
        p.sunken(cx.rect, m.radius, face);
        self.paint_rows(p, cx);
    }

    fn paint_over(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        self.scroller.paint(p, cx.now, cx.disabled);
        let radius = p.theme().metrics.radius;
        if cx.focused && cx.focus_visible {
            p.focus_ring(cx.rect, radius);
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        if let Some(r) = self.scroller.event(cx, &event) {
            return r;
        }
        match event {
            WidgetEvent::PointerMove(pos) if self.press_drag.is_some() => {
                self.pull(cx, pos);
                Response::Handled
            }
            WidgetEvent::Release {
                button: MouseButton::Left,
                ..
            } if self.press_drag.is_some() => {
                self.press_drag = None;
                Response::Handled
            }
            WidgetEvent::PointerMove(pos) => {
                let off = self.scroller.offset(cx.now());
                let hover = self.row_at(pos, off.y);
                let on = hover.is_some_and(|r| self.on_expander(r, pos));
                if hover != self.hover || on != self.hover_expander {
                    // Only the rows losing and gaining the highlight change.
                    for row in [self.hover, hover].into_iter().flatten() {
                        cx.request_paint_rect(self.row_area(row, off.y));
                    }
                    self.hover = hover;
                    self.hover_expander = on;
                }
                Response::Handled
            }
            WidgetEvent::PointerLeave => {
                if let Some(row) = self.hover.take() {
                    let off = self.scroller.offset(cx.now());
                    cx.request_paint_rect(self.row_area(row, off.y));
                }
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                clicks,
                ..
            } => self.press(cx, pos, clicks),
            WidgetEvent::Press {
                pos,
                button: MouseButton::Right,
                ..
            } => self.context_click(cx, pos),
            WidgetEvent::Key(k) if k.pressed => self.key(cx, &k),
            WidgetEvent::FocusIn(_) | WidgetEvent::FocusOut => {
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::DragMove(pos) => {
                let off = self.scroller.offset(cx.now());
                let row = self.row_at(pos, off.y);
                if row != self.drop_row {
                    self.drop_row = row;
                    cx.request_paint();
                }
                let view = self.scroller.view();
                if pos.y < view.y + self.row_h / 2.0 {
                    self.scroller
                        .scroll_by(cx, Point::new(0.0, -self.row_h), false);
                } else if pos.y > view.bottom() - self.row_h / 2.0 {
                    self.scroller
                        .scroll_by(cx, Point::new(0.0, self.row_h), false);
                }
                Response::Handled
            }
            WidgetEvent::DragLeave => {
                self.drop_row = None;
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::Drop { payload, pos } => {
                let off = self.scroller.offset(cx.now());
                let id = self
                    .row_at(pos, off.y)
                    .and_then(|r| self.rows.get(r))
                    .map(|r| r.id);
                self.drop_row = None;
                cx.emit(ActionKind::Dropped(payload, id));
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::DragEnter(_) => Response::Handled,
            _ => Response::Ignored,
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        self.scroller.animate(cx, now)
    }

    fn accepts_drop(&self, payload: &DragPayload) -> bool {
        self.accepts(payload)
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::*;
    use crate::app::App;
    use crate::event::Event;
    use crate::layout::Flex;
    use crate::theme::Theme;
    use crate::widget::WidgetId;
    use crate::widgets::list::ListView;
    use crate::widgets::model::{ListModel, VecModel};
    use crate::widgets::testkit::{app_with, click, drag, key, kinds, typed, Clock};

    fn sample() -> Vec<TreeItem> {
        vec![
            TreeItem::new(1, "Persönlicher Ordner")
                .expanded(true)
                .child(
                    TreeItem::new(2, "Dokumente")
                        .child(TreeItem::new(3, "Briefe"))
                        .child(TreeItem::new(4, "Rechnungen")),
                )
                .child(TreeItem::new(5, "Bilder").lazy(true))
                .child(TreeItem::new(6, "Musik")),
            TreeItem::new(7, "Datenträger").child(TreeItem::new(8, "System")),
        ]
    }

    fn tree(app: &App, id: WidgetId) -> &TreeView {
        app.widget::<TreeView>(id)
            .unwrap_or_else(|| panic!("no tree"))
    }

    fn ids(app: &App, id: WidgetId) -> Vec<usize> {
        tree(app, id).rows.iter().map(|r| r.id).collect()
    }

    /// Middle of the label of an item's row.
    fn label(app: &App, id: WidgetId, item: usize) -> Point {
        let r = tree(app, id)
            .row_rect(item)
            .unwrap_or_else(|| panic!("item {item} not shown"));
        Point::new(r.x + 120.0, r.center().y)
    }

    /// Middle of the expander of an item's row.
    fn expander(app: &App, id: WidgetId, item: usize) -> Point {
        let t = tree(app, id);
        let Some(row) = t.rows.iter().find(|r| r.id == item) else {
            panic!("item {item} not shown");
        };
        let r = t.row_rect(item).unwrap_or_else(|| panic!("no rect"));
        Point::new(t.expander_x(row.depth()) + 8.0, r.center().y)
    }

    fn setup() -> (App, WidgetId, Clock) {
        let (app, id) = app_with(TreeView::new(sample()), Size::new(300.0, 300.0));
        (app, id, Clock::new())
    }

    #[test]
    fn hover_repaints_only_the_rows_it_touches() {
        let (mut app, id, mut t) = setup();
        // Rows 1 and 4, with other rows in between.
        let (from, to) = (label(&app, id, 2), label(&app, id, 7));
        app.handle(Event::PointerMove(from), t.tick());
        app.render();
        app.handle(Event::PointerMove(to), t.tick());
        let damage = app.render();
        let rows = [2, 7].map(|item| {
            tree(&app, id)
                .row_rect(item)
                .map_or(IRect::default(), |r| r.to_device_outer(1.0))
        });
        assert_eq!(damage.len(), 2, "{damage:?}");
        for d in &damage {
            assert!(
                rows.iter().any(|r| r.contains_rect(d)),
                "{d:?} outside {rows:?}"
            );
        }
        // Onto the expander of the same row: just that row again.
        app.handle(Event::PointerMove(expander(&app, id, 7)), t.tick());
        let damage = app.render();
        assert!(!damage.is_empty());
        assert!(
            damage.iter().all(|d| rows[1].contains_rect(d)),
            "{damage:?}"
        );
    }

    #[test]
    fn rows_follow_expansion_and_mark_last_siblings() {
        let mut rows = Vec::new();
        let mut all = sample();
        all[0].children[0].expanded = true;
        all[1].expanded = true;
        flatten(&all, &mut Vec::new(), &mut Vec::new(), &mut rows);
        let got: Vec<(usize, Vec<bool>)> = rows.iter().map(|r| (r.id, r.last.clone())).collect();
        assert_eq!(
            got,
            [
                (1, vec![]),
                (2, vec![false]),
                (3, vec![false, false]),
                (4, vec![false, true]),
                (5, vec![false]),
                (6, vec![true]),
                (7, vec![]),
                (8, vec![true]),
            ]
        );
        // Lazy items can expand before they have children; leaves never.
        assert!(rows[4].expandable && !rows[4].expanded);
        assert!(!rows[5].expandable);
        let (app, id, _) = setup();
        assert_eq!(ids(&app, id), [1, 2, 5, 6, 7]);
    }

    #[test]
    fn open_items_connect_their_arrow_to_the_children() {
        let (app, id, _) = setup();
        let t = tree(&app, id);
        let view = t.scroller.view();
        let x = (t.expander_x(0) + t.indent / 2.0).round() as u32;
        // The dots fall on every other pixel, so one of two neighbours at
        // the bottom of the row is set where a line runs.
        let line_below = |row: usize| {
            let bottom = (view.y + (row + 1) as f32 * t.row_h).round() as u32;
            let frame = app.frame();
            let bg = frame.pixel(x + 3, bottom - 2);
            [bottom - 2, bottom - 1]
                .iter()
                .any(|&y| frame.pixel(x, y) != bg)
        };
        assert_eq!(ids(&app, id), [1, 2, 5, 6, 7]);
        assert!(line_below(0), "open root");
        assert!(!line_below(4), "closed root");
    }

    #[test]
    fn right_and_left_expand_walk_and_collapse() {
        let (mut app, id, mut t) = setup();
        let none = Modifiers::NONE;
        key(&mut app, Keysym::DOWN, none, t.tick());
        key(&mut app, Keysym::DOWN, none, t.tick());
        assert_eq!(tree(&app, id).selected(), Some(2));
        kinds(&mut app);
        key(&mut app, Keysym::RIGHT, none, t.tick());
        assert_eq!(ids(&app, id), [1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(kinds(&mut app), [ActionKind::Expanded(2, true)]);
        key(&mut app, Keysym::RIGHT, none, t.tick());
        assert_eq!(tree(&app, id).selected(), Some(3));
        // Left on a leaf goes to the parent, on an expanded item collapses.
        key(&mut app, Keysym::LEFT, none, t.tick());
        assert_eq!(tree(&app, id).selected(), Some(2));
        kinds(&mut app);
        key(&mut app, Keysym::LEFT, none, t.tick());
        assert_eq!(ids(&app, id), [1, 2, 5, 6, 7]);
        assert_eq!(kinds(&mut app), [ActionKind::Expanded(2, false)]);
        key(&mut app, Keysym::LEFT, none, t.tick());
        assert_eq!(tree(&app, id).selected(), Some(1));
        key(&mut app, Keysym::END, none, t.tick());
        key(&mut app, Keysym::RETURN, none, t.tick());
        assert_eq!(
            kinds(&mut app),
            [
                ActionKind::Selected(Some(1)),
                ActionKind::Selected(Some(7)),
                ActionKind::Activated(7)
            ]
        );
    }

    #[test]
    fn lazy_items_report_expansion_and_take_children() {
        let (mut app, id, mut t) = setup();
        let at = expander(&app, id, 5);
        click(&mut app, at, t.tick());
        assert_eq!(kinds(&mut app), [ActionKind::Expanded(5, true)]);
        // Clicking an expander leaves the selection alone.
        assert_eq!(tree(&app, id).selected(), None);
        assert_eq!(ids(&app, id), [1, 2, 5, 6, 7]);
        app.with_widget::<TreeView, _>(id, |tree, cx| {
            let kids = vec![TreeItem::new(9, "Urlaub"), TreeItem::new(10, "Familie")];
            tree.set_children(cx, 5, kids);
        });
        assert_eq!(ids(&app, id), [1, 2, 5, 9, 10, 6, 7]);
        let Some(item) = tree(&app, id).item(5) else {
            panic!("item gone");
        };
        assert!(!item.lazy && item.expanded);
    }

    #[test]
    fn collapsing_hands_the_selection_to_the_collapsed_item() {
        let (mut app, id, mut t) = setup();
        app.with_widget::<TreeView, _>(id, |tree, cx| tree.select(cx, Some(4)));
        // Selecting a hidden item expanded its parent.
        assert_eq!(ids(&app, id), [1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(tree(&app, id).selected(), Some(4));
        let at = expander(&app, id, 1);
        click(&mut app, at, t.tick());
        assert_eq!(ids(&app, id), [1, 7]);
        assert_eq!(tree(&app, id).selected(), Some(1));
        assert_eq!(
            kinds(&mut app),
            [
                ActionKind::Expanded(1, false),
                ActionKind::Selected(Some(1))
            ]
        );
        // Expanding again keeps the inner expansion.
        click(&mut app, at, t.tick());
        assert_eq!(ids(&app, id), [1, 2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn double_click_toggles_and_activates() {
        let (mut app, id, mut t) = setup();
        let at = label(&app, id, 7);
        click(&mut app, at, t.tick());
        click(&mut app, at, t.soon());
        assert_eq!(ids(&app, id), [1, 2, 5, 6, 7, 8]);
        assert_eq!(
            kinds(&mut app),
            [
                ActionKind::Selected(Some(7)),
                ActionKind::Expanded(7, true),
                ActionKind::Activated(7)
            ]
        );
    }

    #[test]
    fn typing_jumps_to_matching_labels() {
        let (mut app, id, mut t) = setup();
        typed(&mut app, "m", t.tick());
        assert_eq!(tree(&app, id).selected(), Some(6));
        // After a pause a new search starts from the selection.
        t.tick();
        t.tick();
        typed(&mut app, "d", t.tick());
        assert_eq!(tree(&app, id).selected(), Some(7));
        typed(&mut app, "o", t.soon());
        assert_eq!(tree(&app, id).selected(), Some(2));
    }

    #[test]
    fn right_click_selects_and_asks_for_a_menu() {
        let (mut app, id, mut t) = setup();
        let at = label(&app, id, 6);
        app.handle(crate::event::Event::PointerMove(at), t.tick());
        crate::widgets::testkit::button(&mut app, at, MouseButton::Right, true, t.tick());
        crate::widgets::testkit::button(&mut app, at, MouseButton::Right, false, t.tick());
        assert_eq!(
            kinds(&mut app),
            [
                ActionKind::Selected(Some(6)),
                ActionKind::ContextMenu {
                    pos: at,
                    row: Some(6)
                }
            ]
        );
    }

    #[test]
    fn draggable_items_drop_onto_other_trees() {
        let mut app = App::new(Theme::default(), Size::new(600.0, 300.0), 1.0)
            .unwrap_or_else(|| panic!("frame"));
        let root = app.add(Flex::row());
        let payload = DragPayload {
            mime: "text/uri-list".into(),
            data: "file:///home/musik".into(),
            label: "Musik".into(),
            icon: None,
        };
        let places = vec![
            TreeItem::new(1, "Musik").drag(payload.clone()),
            TreeItem::new(2, "Fest"),
        ];
        let source = app.add_child(root, TreeView::new(places));
        let target = app.add_child(root, TreeView::new(sample()).accept_drops("text/uri-list"));
        for w in [source, target] {
            app.update_props(w, |p| p.flex = 1.0);
        }
        app.set_root(root);
        app.render();
        let mut t = Clock::new();
        // An item without payload stays put.
        let (from, onto) = (label(&app, source, 2), label(&app, target, 6));
        drag(&mut app, from, onto, t.tick());
        assert!(!kinds(&mut app)
            .iter()
            .any(|k| matches!(k, ActionKind::Dropped(..))));
        let (from, onto) = (label(&app, source, 1), label(&app, target, 6));
        drag(&mut app, from, onto, t.tick());
        let got = kinds(&mut app);
        assert!(
            got.contains(&ActionKind::Dropped(payload, Some(6))),
            "no drop: {got:?}"
        );
    }

    struct Files(VecModel);

    impl ListModel for Files {
        fn len(&self) -> usize {
            self.0.len()
        }

        fn text(&self, row: usize, column: usize) -> Cow<'_, str> {
            self.0.text(row, column)
        }

        fn drag(&self, rows: &[usize]) -> Option<DragPayload> {
            let names: Vec<String> = rows
                .iter()
                .map(|&r| self.0.text(r, 0).into_owned())
                .collect();
            Some(DragPayload {
                mime: "text/uri-list".into(),
                data: names.join("\n"),
                label: names.join(", "),
                icon: None,
            })
        }
    }

    #[test]
    fn files_drop_onto_items() {
        let mut app = App::new(Theme::default(), Size::new(400.0, 240.0), 1.0)
            .unwrap_or_else(|| panic!("frame"));
        let root = app.add(Flex::row());
        let files = Files(VecModel::from_strings(&["Brief.odt", "Foto.png"]));
        let list = app.add_child(root, ListView::new(files));
        let id = app.add_child(root, TreeView::new(sample()).accept_drops("text/uri-list"));
        for w in [list, id] {
            app.update_props(w, |p| p.flex = 1.0);
        }
        app.set_root(root);
        app.render();
        let mut t = Clock::new();
        let from = Point::new(40.0, 14.0);
        let onto = label(&app, id, 6);
        drag(&mut app, from, onto, t.tick());
        let got = kinds(&mut app);
        let Some(ActionKind::Dropped(payload, Some(6))) = got.last() else {
            panic!("no drop on the item: {got:?}");
        };
        assert_eq!(payload.data, "Brief.odt");
        // Below the last row the drop goes to the tree itself.
        drag(&mut app, from, Point::new(300.0, 220.0), t.tick());
        assert!(matches!(
            kinds(&mut app).last(),
            Some(ActionKind::Dropped(_, None))
        ));
    }
}
