// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! List views: rows with optional columns under a sortable header, backed
//! by a [`ListModel`] so that only the visible rows are ever touched.

use std::any::Any;
use std::time::Instant;

use orbit_i18n::tr;

use crate::app::Cx;
use crate::event::{KeyEvent, Keysym, Modifiers, MouseButton};
use crate::geom::{IRect, Insets, Point, Rect, Size};
use crate::painter::{Align, Direction, Painter};
use crate::speech::{join, Speech};
use crate::widget::{ActionKind, CursorShape, DragPayload, PaintCx, Response, Widget, WidgetEvent};
use crate::widgets::model::{KeyOutcome, ListModel, PickMove, Picker, Selection};
use crate::widgets::scroll::Scroller;
use crate::widgets::wants_menu;

/// Room between a cell edge and its text.
const CELL_PAD: f32 = 8.0;
/// Room left of a row icon and between the icon and the text.
const ICON_PAD: f32 = 4.0;
/// A header edge can be grabbed this far to either side.
const RESIZE_GRAB: f32 = 4.0;
const MIN_COLUMN: f32 = 32.0;
/// Width of the sort arrow at the right end of a header section.
const SORT_ARROW: f32 = 16.0;
/// Width of one nesting level of a tree column.
const TREE_INDENT: f32 = 16.0;
/// Rows a list asks for when nothing else decides its height.
const PREFERRED_ROWS: f32 = 8.0;

/// One column of a list view.
#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    title: String,
    width: f32,
    align: Align,
}

impl Column {
    pub fn new(title: &str, width: f32) -> Self {
        Self {
            title: title.to_owned(),
            width: width.max(MIN_COLUMN),
            align: Align::Start,
        }
    }

    /// Right-aligned columns suit numbers like sizes.
    pub fn align(mut self, align: Align) -> Self {
        self.align = align;
        self
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn width(&self) -> f32 {
        self.width
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeaderPart {
    Section(usize),
    /// The right edge of a column, for resizing.
    Edge(usize),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum HeaderPress {
    Section {
        column: usize,
        inside: bool,
    },
    Resize {
        column: usize,
        grab: f32,
        start: f32,
    },
}

/// Rows of text with an icon in front, in one or more columns.
///
/// With columns a header shows their titles; clicking one reports
/// [`ActionKind::Sorted`] and dragging an edge resizes the column. Rows are
/// selected with the pointer and the keyboard (Shift and Ctrl extend a
/// multiple selection), opened with a double click or Enter, found by
/// typing their first letters, dragged elsewhere when the model allows it
/// and take drops.
pub struct ListView {
    model: Box<dyn ListModel>,
    columns: Vec<Column>,
    picker: Picker,
    sort: Option<(usize, bool)>,
    scroller: Scroller,
    placeholder: String,
    rect: Rect,
    header: Rect,
    hover: Option<usize>,
    header_hover: Option<HeaderPart>,
    header_press: Option<HeaderPress>,
    /// The payload dragged over the list, to ask the model about rows.
    drag_over: Option<DragPayload>,
    /// Row height of the theme, kept from the last layout.
    row_h: f32,
    /// The first column is a tree: rows keep the expander column even
    /// when none of them has children right now.
    tree: bool,
}

impl ListView {
    pub fn new(model: impl ListModel) -> Self {
        Self {
            model: Box::new(model),
            columns: Vec::new(),
            picker: Picker::default(),
            sort: None,
            scroller: Scroller::default(),
            placeholder: String::new(),
            rect: Rect::ZERO,
            header: Rect::ZERO,
            hover: None,
            header_hover: None,
            header_press: None,
            drag_over: None,
            row_h: 24.0,
            tree: false,
        }
    }

    /// Columns with a header; without, the list shows column 0 only.
    pub fn columns(mut self, columns: Vec<Column>) -> Self {
        self.columns = columns;
        self
    }

    /// Allow selecting several rows with Shift and Ctrl.
    /// Show the first column as a tree, see [`ListModel::depth`] and
    /// [`ListModel::expander`].
    pub fn tree(mut self, tree: bool) -> Self {
        self.tree = tree;
        self
    }

    pub fn multi_select(mut self, multi: bool) -> Self {
        self.picker.multi = multi;
        self
    }

    /// Shown when the model is empty.
    pub fn placeholder(mut self, text: &str) -> Self {
        self.placeholder = text.to_owned();
        self
    }

    /// The column the rows are sorted by, marked in the header.
    pub fn sorted(mut self, column: usize, ascending: bool) -> Self {
        self.sort = Some((column, ascending));
        self
    }

    pub fn model(&self) -> &dyn ListModel {
        self.model.as_ref()
    }

    /// The model as its concrete type.
    pub fn model_as<T: ListModel>(&self) -> Option<&T> {
        let any: &dyn Any = self.model.as_ref();
        any.downcast_ref::<T>()
    }

    /// Change the model in place; call [`Self::refresh`] afterwards.
    pub fn model_mut<T: ListModel>(&mut self) -> Option<&mut T> {
        let any: &mut dyn Any = self.model.as_mut();
        any.downcast_mut::<T>()
    }

    /// Show another model: the selection is cleared and the list scrolls
    /// back to the top.
    pub fn set_model(&mut self, cx: &mut Cx<'_>, model: impl ListModel) {
        self.model = Box::new(model);
        self.picker.sel = Selection::default();
        self.hover = None;
        self.scroller.scroll_to(cx, Point::new(0.0, 0.0), false);
        cx.request_layout();
        cx.request_paint();
    }

    /// The model changed: drop selected rows that are gone and lay out the
    /// new row count.
    pub fn refresh(&mut self, cx: &mut Cx<'_>) {
        self.picker.sel.clamp(self.model.len());
        cx.request_layout();
        cx.request_paint();
    }

    pub fn selection(&self) -> &Selection {
        &self.picker.sel
    }

    pub fn selected_rows(&self) -> Vec<usize> {
        self.picker.sel.rows().collect()
    }

    pub fn current(&self) -> Option<usize> {
        self.picker.sel.current()
    }

    /// Select one row (or none) and scroll it into view; reports nothing.
    pub fn select(&mut self, cx: &mut Cx<'_>, row: Option<usize>) {
        match row.filter(|&r| r < self.model.len()) {
            Some(r) => {
                self.picker.sel.select_only(r);
                self.reveal(cx, r);
            }
            None => self.picker.sel.clear(),
        }
        cx.request_paint();
    }

    /// Restore the same item after a model update without changing the viewport.
    pub fn restore_current(&mut self, cx: &mut Cx<'_>, row: Option<usize>) {
        self.picker
            .sel
            .set(row.into_iter().filter(|&i| i < self.model.len()));
        cx.request_paint();
    }

    pub fn set_placeholder(&mut self, cx: &mut Cx<'_>, text: &str) {
        self.placeholder = text.to_owned();
        cx.request_paint();
    }

    /// Relabel columns in place, preserving user-adjusted widths.
    pub fn set_titles(&mut self, cx: &mut Cx<'_>, titles: &[&str]) {
        for (c, t) in self.columns.iter_mut().zip(titles) {
            c.title = (*t).to_owned();
        }
        cx.request_paint();
    }

    /// Select exactly `rows`, for restoring a selection after a reload.
    pub fn select_rows(&mut self, cx: &mut Cx<'_>, rows: &[usize]) {
        let len = self.model.len();
        self.picker
            .sel
            .set(rows.iter().copied().filter(|&r| r < len));
        if let Some(c) = self.picker.sel.current() {
            self.reveal(cx, c);
        }
        cx.request_paint();
    }

    pub fn sort(&self) -> Option<(usize, bool)> {
        self.sort
    }

    pub fn set_sort(&mut self, cx: &mut Cx<'_>, sort: Option<(usize, bool)>) {
        self.sort = sort;
        cx.request_paint();
    }

    pub fn column_widths(&self) -> Vec<f32> {
        self.columns.iter().map(|c| c.width).collect()
    }

    /// Where a row is in window coordinates, for editors placed over it.
    pub fn row_rect(&self, row: usize) -> Rect {
        let view = self.scroller.view();
        let rh = self.row_h;
        let y = view.y + row as f32 * rh - self.scroller.target().y;
        Rect::new(view.x, y, view.w, rh)
    }

    /// Left edge and width of every column at the horizontal offset
    /// `off_x`; the last column takes the room left over. Without columns
    /// one column spans the view.
    fn spans(&self, off_x: f32) -> Vec<(f32, f32)> {
        let view = self.scroller.view();
        if self.columns.is_empty() {
            return vec![(view.x, view.w)];
        }
        let total: f32 = self.columns.iter().map(|c| c.width).sum();
        let extra = (view.w - total).max(0.0);
        let last = self.columns.len() - 1;
        let mut x = view.x - off_x;
        self.columns
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let w = c.width + if i == last { extra } else { 0.0 };
                let span = (x, w);
                x += w;
                span
            })
            .collect()
    }

    /// Whether the last column is wider than asked, filling the view.
    fn stretched(&self) -> bool {
        let total: f32 = self.columns.iter().map(|c| c.width).sum();
        total < self.scroller.view().w
    }

    fn header_part(&self, pos: Point, off_x: f32) -> Option<HeaderPart> {
        if !self.header.contains(pos) {
            return None;
        }
        let spans = self.spans(off_x);
        let last = spans.len().saturating_sub(1);
        for (i, &(x, w)) in spans.iter().enumerate() {
            let edge = x + w;
            let grabbable = i < last || !self.stretched();
            if grabbable && (pos.x - edge).abs() <= RESIZE_GRAB {
                return Some(HeaderPart::Edge(i));
            }
        }
        spans
            .iter()
            .position(|&(x, w)| pos.x >= x && pos.x < x + w)
            .map(HeaderPart::Section)
    }

    fn section_rect(&self, column: usize, off_x: f32) -> Rect {
        self.spans(off_x).get(column).map_or(Rect::ZERO, |&(x, w)| {
            Rect::new(x, self.header.y, w, self.header.h)
        })
    }

    /// The row under `pos`, if `pos` is on a row.
    fn row_at(&self, pos: Point, off_y: f32) -> Option<usize> {
        let view = self.scroller.view();
        if !view.contains(pos) {
            return None;
        }
        let row = ((pos.y - view.y + off_y) / self.row_h).floor();
        (row >= 0.0 && (row as usize) < self.model.len()).then_some(row as usize)
    }

    /// The row nearest to `pos` vertically, for sweeping past the ends.
    fn row_near(&self, pos: Point, off_y: f32) -> Option<usize> {
        let len = self.model.len();
        if len == 0 {
            return None;
        }
        let view = self.scroller.view();
        let y = pos.y.clamp(view.y, view.bottom() - 1.0);
        let row = ((y - view.y + off_y) / self.row_h).floor().max(0.0) as usize;
        Some(row.min(len - 1))
    }

    fn reveal(&mut self, cx: &mut Cx<'_>, row: usize) {
        let rh = self.row_h;
        let x = self.scroller.target().x;
        self.scroller
            .ensure_visible(cx, Rect::new(x, row as f32 * rh, 0.0, rh), false);
    }

    /// Rows a page key moves.
    fn page(&self) -> usize {
        ((self.scroller.view().h / self.row_h).floor() as usize)
            .saturating_sub(1)
            .max(1)
    }

    fn report(&mut self, cx: &mut Cx<'_>) {
        cx.emit(ActionKind::Selected(self.picker.sel.primary()));
        cx.request_paint();
    }

    /// Where a row drop would go: the row if the model takes it there,
    /// otherwise the list itself.
    fn drop_row(&self, pos: Point, off_y: f32, payload: &DragPayload) -> Option<usize> {
        self.row_at(pos, off_y).filter(|r| {
            !self.picker.dragging.contains(r) && self.model.accepts_drop(Some(*r), payload)
        })
    }

    fn pointer_move(&mut self, cx: &mut Cx<'_>, pos: Point) -> Response {
        let off = self.scroller.offset(cx.now());
        match self.header_press {
            Some(HeaderPress::Resize {
                column,
                grab,
                start,
            }) => {
                if let Some(c) = self.columns.get_mut(column) {
                    let w = (start + pos.x - grab).round().max(MIN_COLUMN);
                    if w != c.width {
                        c.width = w;
                        cx.request_layout();
                        cx.request_paint();
                    }
                }
                return Response::Handled;
            }
            Some(HeaderPress::Section { column, inside }) => {
                let now_inside = self.section_rect(column, off.x).contains(pos);
                if now_inside != inside {
                    self.header_press = Some(HeaderPress::Section {
                        column,
                        inside: now_inside,
                    });
                    cx.request_paint();
                }
                return Response::Handled;
            }
            None => {}
        }
        if self.picker.pressing() {
            let threshold = cx.theme().metrics.drag_threshold;
            match self.picker.moved(pos, threshold) {
                PickMove::Drag(rows) => match self.model.drag(&rows) {
                    Some(payload) => {
                        self.picker.dragging = rows;
                        cx.start_drag(payload);
                    }
                    None => self.sweep(cx, pos, off.y),
                },
                PickMove::Sweep => self.sweep(cx, pos, off.y),
                PickMove::Nothing => {}
            }
            return Response::Handled;
        }
        let hover = self.row_at(pos, off.y);
        if hover != self.hover {
            // Only the rows losing and gaining the highlight change.
            for row in [self.hover, hover].into_iter().flatten() {
                cx.request_paint_rect(self.row_area(row, off.y));
            }
            self.hover = hover;
        }
        let part = self.header_part(pos, off.x);
        if part != self.header_hover {
            self.header_hover = part;
            cx.request_paint_rect(self.header);
        }
        Response::Handled
    }

    /// The visible part of a row at the vertical offset `off_y`.
    fn row_area(&self, row: usize, off_y: f32) -> Rect {
        let view = self.scroller.view();
        let y = view.y + row as f32 * self.row_h - off_y;
        Rect::new(view.x, y, view.w, self.row_h).intersect(&view)
    }

    /// Dragging with the button down where the model offers no drag: the
    /// selection follows the pointer, scrolling at the ends.
    fn sweep(&mut self, cx: &mut Cx<'_>, pos: Point, off_y: f32) {
        if self.picker.pressed_item().is_none() {
            return;
        }
        let Some(row) = self.row_near(pos, off_y) else {
            return;
        };
        if self.picker.sel.current() == Some(row) {
            return;
        }
        if self.picker.multi {
            self.picker.sel.extend_to(row, cx.mods().ctrl);
        } else {
            self.picker.sel.select_only(row);
        }
        self.reveal(cx, row);
        self.report(cx);
    }

    fn press_header(&mut self, cx: &mut Cx<'_>, part: HeaderPart, pos: Point) -> Response {
        match part {
            HeaderPart::Edge(column) => {
                let start = self.columns.get(column).map_or(MIN_COLUMN, |c| c.width);
                self.header_press = Some(HeaderPress::Resize {
                    column,
                    grab: pos.x,
                    start,
                });
            }
            HeaderPart::Section(column) => {
                self.header_press = Some(HeaderPress::Section {
                    column,
                    inside: true,
                });
            }
        }
        cx.request_paint();
        Response::Capture
    }

    fn release_header(&mut self, cx: &mut Cx<'_>, press: HeaderPress) {
        if let HeaderPress::Section {
            column,
            inside: true,
        } = press
        {
            let ascending = match self.sort {
                Some((c, asc)) if c == column => !asc,
                _ => true,
            };
            self.sort = Some((column, ascending));
            cx.emit(ActionKind::Sorted { column, ascending });
        }
        cx.request_paint();
    }

    /// Room before the icon of a row: its nesting plus the expander column
    /// when the model is a tree.
    fn tree_indent(&self, row: usize) -> f32 {
        let depth = self.model.depth(row);
        if depth == 0 && self.model.expander(row).is_none() && !self.tree {
            return 0.0;
        }
        (depth + 1) as f32 * TREE_INDENT
    }

    fn on_expander(&self, row: usize, pos: Point, off_x: f32) -> bool {
        let Some(&(x, _)) = self.spans(off_x).first() else {
            return false;
        };
        let right = x + self.tree_indent(row);
        self.model.expander(row).is_some() && pos.x >= right - TREE_INDENT && pos.x < right
    }

    fn press_rows(
        &mut self,
        cx: &mut Cx<'_>,
        pos: Point,
        clicks: u32,
        mods: Modifiers,
    ) -> Response {
        let off = self.scroller.offset(cx.now());
        let row = self.row_at(pos, off.y);
        if let Some(r) = row.filter(|&r| self.on_expander(r, pos, off.x)) {
            if let Some(open) = self.model.expander(r) {
                cx.emit(ActionKind::Expanded(r, !open));
                return Response::Handled;
            }
        }
        if clicks >= 2 {
            if let Some(r) = row.filter(|&r| self.picker.sel.contains(r)) {
                cx.emit(ActionKind::Activated(r));
            }
            return Response::Handled;
        }
        if self.picker.press(row, pos, mods) {
            self.report(cx);
        }
        cx.request_paint();
        Response::Capture
    }

    /// Right click: the row under the pointer joins or becomes the
    /// selection, then the application is asked for a context menu.
    fn context_click(&mut self, cx: &mut Cx<'_>, pos: Point) -> Response {
        let off = self.scroller.offset(cx.now());
        if !self.scroller.view().contains(pos) {
            return Response::Handled;
        }
        let row = self.row_at(pos, off.y);
        match row {
            Some(r) if !self.picker.sel.contains(r) => {
                self.picker.sel.select_only(r);
                self.report(cx);
            }
            Some(r) => self.picker.sel.set_current(Some(r)),
            None if !self.picker.sel.is_empty() => {
                self.picker.sel.clear();
                self.report(cx);
            }
            None => {}
        }
        cx.emit(ActionKind::ContextMenu { pos, row });
        cx.request_paint();
        Response::Handled
    }

    fn key(&mut self, cx: &mut Cx<'_>, k: &KeyEvent) -> Response {
        let len = self.model.len();
        let mods = k.mods;
        if wants_menu(k) {
            let row = self
                .picker
                .sel
                .current()
                .filter(|&c| self.picker.sel.contains(c));
            let view = self.scroller.view();
            let pos = match row {
                Some(r) => {
                    let rr = self.row_rect(r);
                    Point::new(
                        rr.x + 2.0 * CELL_PAD,
                        rr.bottom().clamp(view.y, view.bottom()),
                    )
                }
                None => Point::new(view.x + CELL_PAD, view.y + CELL_PAD),
            };
            cx.emit(ActionKind::ContextMenu { pos, row });
            return Response::Handled;
        }
        if mods.alt || len == 0 {
            return Response::Ignored;
        }
        let cur = self.picker.sel.current();
        let last = len - 1;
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
            if self.picker.navigate(t, mods) {
                self.report(cx);
            }
            self.reveal(cx, t);
            cx.request_paint();
            return Response::Handled;
        }
        if let (Some(c), Keysym::LEFT | Keysym::RIGHT) = (cur, k.keysym) {
            let right = k.keysym == Keysym::RIGHT;
            match self.model.expander(c) {
                Some(open) if open != right => {
                    cx.emit(ActionKind::Expanded(c, right));
                    return Response::Handled;
                }
                // Left on a child walks up to its parent.
                _ if !right && self.model.depth(c) > 0 => {
                    let depth = self.model.depth(c);
                    if let Some(parent) = (0..c).rev().find(|&r| self.model.depth(r) < depth) {
                        if self.picker.navigate(parent, Modifiers::NONE) {
                            self.report(cx);
                        }
                        self.reveal(cx, parent);
                        cx.request_paint();
                        return Response::Handled;
                    }
                }
                _ => {}
            }
        }
        if matches!(k.keysym, Keysym::LEFT | Keysym::RIGHT) && self.scroller.has_bar(false) {
            let step = if k.keysym == Keysym::LEFT { -1.0 } else { 1.0 };
            let d = Point::new(step * cx.theme().metrics.wheel_step, 0.0);
            self.scroller.scroll_by(cx, d, true);
            return Response::Handled;
        }
        match self.picker.common_key(k, cx.now(), self.model.as_ref()) {
            KeyOutcome::Ignored => return Response::Ignored,
            KeyOutcome::Consumed => {}
            KeyOutcome::Changed => self.report(cx),
            KeyOutcome::Moved(r) => {
                self.reveal(cx, r);
                self.report(cx);
            }
            KeyOutcome::Activate(r) => cx.emit(ActionKind::Activated(r)),
        }
        Response::Handled
    }
}

impl ListView {
    fn paint_rows(&self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let (pal, m) = (&theme.palette, &theme.metrics);
        let view = self.scroller.view();
        let off = self.scroller.offset(cx.now);
        let rh = self.row_h;
        let len = self.model.len();
        let first = (off.y / rh).floor().max(0.0) as usize;
        let end = ((off.y + view.h) / rh).ceil().max(0.0) as usize;
        p.push_clip(view);
        // Stripes go on below the last row, so a short list still reads
        // as a table.
        for i in (first..end).filter(|i| i % 2 == 1) {
            let y = view.y + i as f32 * rh - off.y;
            p.fill_rect(Rect::new(view.x, y, view.w, rh), pal.field_alt);
        }
        let spans = self.spans(off.x);
        let font = theme.fonts.ui;
        let focused = cx.focused;
        let look = theme.row_selection(focused, cx.window_active);
        for i in first..end.min(len) {
            let row = Rect::new(view.x, view.y + i as f32 * rh - off.y, view.w, rh);
            let selected = self.picker.sel.contains(i);
            if selected {
                let sel = &self.picker.sel;
                let above = i > 0 && sel.contains(i - 1);
                let below = i + 1 < len && sel.contains(i + 1);
                p.row_selection(
                    row.inset(Insets::xy(1.0, 0.0)),
                    m.radius - 1.0,
                    &look,
                    above,
                    below,
                );
            } else if self.hover == Some(i) && !cx.disabled && !self.picker.pressing() {
                p.fill_rect(row, pal.hover);
            }
            if self.picker.drop == Some(Some(i)) {
                p.drop_highlight(row.inset(Insets::xy(1.0, 0.0)), m.radius - 2.0);
            }
            let (color, shadow) = if cx.disabled {
                (pal.text_disabled, None)
            } else if selected {
                (look.text, look.text_shadow)
            } else if self.model.dimmed(i) {
                (pal.text_dim, None)
            } else {
                (pal.text, None)
            };
            let dim_icon = cx.disabled || self.model.dimmed(i);
            for (c, &(x, w)) in spans.iter().enumerate() {
                if x > view.right() || x + w < view.x {
                    continue;
                }
                let emphasis = self.model.emphasis(i, c).clamp(0., 1.);
                if !selected && emphasis > 0. {
                    p.fill_rect(Rect::new(x, row.y, w, rh), pal.pink.fade(0.42 * emphasis));
                }
                let mut left = x + CELL_PAD;
                if c == 0 {
                    let tree_x = x + self.tree_indent(i);
                    if let Some(open) = self.model.expander(i) {
                        let er = Rect::new(tree_x - TREE_INDENT, row.y, TREE_INDENT, rh);
                        let dir = if open {
                            Direction::Down
                        } else {
                            Direction::Right
                        };
                        p.arrow(
                            er,
                            dir,
                            4.0,
                            if selected { look.text } else { pal.text_dim },
                        );
                    }
                    let x = tree_x;
                    left = left.max(x + CELL_PAD);
                    if let Some(icon) = self.model.icon(i) {
                        let s = m.icon_small;
                        let ir = Rect::new(x + ICON_PAD, row.y + ((rh - s) / 2.0).round(), s, s);
                        p.icon(ir, icon, if dim_icon { 0.5 } else { 1.0 });
                        left = ir.right() + ICON_PAD;
                    }
                }
                let align = self.columns.get(c).map_or(Align::Start, |col| col.align);
                let cell = Rect::new(left, row.y, (x + w - CELL_PAD - left).max(0.0), rh);
                let text = self.model.text(i, c);
                p.text_shadowed(cell, &text, font, color, shadow, align);
            }
            if focused && cx.focus_visible && self.picker.sel.current() == Some(i) {
                let ring = if selected {
                    pal.white.with_alpha(150)
                } else {
                    pal.pink_light
                };
                p.outline(row.inset(Insets::xy(1.0, 0.0)), m.radius - 2.0, ring);
            }
        }
        p.pop_clip();
        if len == 0 && !self.placeholder.is_empty() {
            let r = Rect::new(view.x, view.y + rh, view.w, rh);
            p.text(r, &self.placeholder, font, pal.text_dim, Align::Center);
        }
    }

    fn paint_header(&self, p: &mut Painter<'_>, cx: &PaintCx) {
        let h = self.header;
        if h.h <= 0.0 {
            return;
        }
        let theme = p.theme();
        let pal = &theme.palette;
        let off = self.scroller.offset(cx.now);
        p.push_clip(h);
        p.fill_gradient(h, &theme.chrome_stops());
        let d = p.dev(h);
        let hair = p.hair();
        p.fill_dev(IRect::new(d.x, d.y, d.w, hair), pal.white.with_alpha(28));
        p.fill_dev(IRect::new(d.x, d.bottom() - hair, d.w, hair), pal.outline);
        let font = theme.fonts.ui;
        for (i, &(x, w)) in self.spans(off.x).iter().enumerate() {
            let section = Rect::new(x, h.y, w, h.h - 1.0);
            let pressed = matches!(
                self.header_press,
                Some(HeaderPress::Section { column, inside: true }) if column == i
            );
            if pressed {
                p.fill_rect(section, pal.ink.with_alpha(70));
            } else if self.header_hover == Some(HeaderPart::Section(i))
                && self.header_press.is_none()
                && !cx.disabled
            {
                p.fill_rect(section, pal.white.with_alpha(16));
            }
            let Some(col) = self.columns.get(i) else {
                continue;
            };
            let sorted = self.sort.and_then(|(c, asc)| (c == i).then_some(asc));
            let arrow = if sorted.is_some() { SORT_ARROW } else { 0.0 };
            let shift = if pressed { 1.0 } else { 0.0 };
            let title = Rect::new(
                x + CELL_PAD + shift,
                h.y + shift,
                (w - 2.0 * CELL_PAD - arrow).max(0.0),
                h.h - 1.0,
            );
            let color = if cx.disabled {
                pal.text_disabled
            } else {
                pal.text
            };
            p.text_shadowed(
                title,
                &col.title,
                font,
                color,
                Some(pal.ink.with_alpha(180)),
                col.align,
            );
            if let Some(asc) = sorted {
                let a = Rect::new(
                    x + w - CELL_PAD - SORT_ARROW + 4.0 + shift,
                    h.y + shift,
                    SORT_ARROW,
                    h.h - 1.0,
                );
                let dir = if asc { Direction::Up } else { Direction::Down };
                let accent = if cx.disabled {
                    pal.text_disabled
                } else {
                    pal.pink
                };
                p.arrow(a, dir, 4.0, accent);
            }
            p.etched_v(x + w - 1.0, h.y + 4.0, h.h - 9.0);
        }
        p.pop_clip();
    }
}

impl Widget for ListView {
    fn speech(&self) -> Option<Speech> {
        let state = match self.current().filter(|r| *r < self.model.len()) {
            Some(row) => {
                let columns = self.columns.len().max(1);
                let cells: Vec<_> = (0..columns).map(|c| self.model.text(row, c)).collect();
                join(cells.iter().map(AsRef::as_ref))
            }
            None if self.model.is_empty() => self.placeholder.clone(),
            None => String::new(),
        };
        Some(Speech::new("", tr("Liste"), state))
    }

    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let m = &cx.theme().metrics;
        let header = if self.columns.is_empty() {
            0.0
        } else {
            m.row_height
        };
        let cols: f32 = self.columns.iter().map(|c| c.width).sum();
        let w = if cols > 0.0 {
            cols + m.scrollbar + 2.0
        } else {
            200.0
        };
        let h = header + PREFERRED_ROWS * m.row_height + 2.0;
        Size::new(w.min(avail.w), h.min(avail.h))
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        self.row_h = cx.theme().metrics.row_height;
        self.rect = rect;
        let inner = rect.inflate(-1.0);
        let hh = if self.columns.is_empty() {
            0.0
        } else {
            self.row_h
        };
        self.header = Rect::new(inner.x, inner.y, inner.w, hh.min(inner.h.max(0.0)));
        let body = Rect::new(
            inner.x,
            inner.y + self.header.h,
            inner.w,
            (inner.h - self.header.h).max(0.0),
        );
        let cols: f32 = self.columns.iter().map(|c| c.width).sum();
        let content = Size::new(cols, self.model.len() as f32 * self.row_h);
        self.scroller.set_geometry(cx, body, content);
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
        self.paint_header(p, cx);
    }

    fn paint_over(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        self.scroller.paint(p, cx.now, cx.disabled);
        let radius = p.theme().metrics.radius;
        if self.picker.drop == Some(None) {
            p.drop_highlight(cx.rect, radius);
        }
        if cx.focused && cx.focus_visible {
            p.focus_ring(cx.rect, radius);
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        if !self.picker.pressing() && self.header_press.is_none() {
            if let Some(r) = self.scroller.event(cx, &event) {
                return r;
            }
        }
        match event {
            WidgetEvent::PointerMove(pos) => self.pointer_move(cx, pos),
            WidgetEvent::PointerLeave => {
                if let Some(row) = self.hover.take() {
                    let off = self.scroller.offset(cx.now());
                    cx.request_paint_rect(self.row_area(row, off.y));
                }
                if self.header_hover.take().is_some() {
                    cx.request_paint_rect(self.header);
                }
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                clicks,
                mods,
            } => {
                let off = self.scroller.offset(cx.now());
                if let Some(part) = self.header_part(pos, off.x) {
                    return self.press_header(cx, part, pos);
                }
                if self.header.contains(pos) {
                    return Response::Handled;
                }
                self.press_rows(cx, pos, clicks, mods)
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Right,
                ..
            } => self.context_click(cx, pos),
            WidgetEvent::Release {
                button: MouseButton::Left,
                ..
            } => {
                if let Some(press) = self.header_press.take() {
                    self.release_header(cx, press);
                } else if self.picker.release() {
                    self.report(cx);
                }
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::Key(k) if k.pressed => self.key(cx, &k),
            WidgetEvent::FocusIn(_) | WidgetEvent::FocusOut => {
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::DragEnter(payload) => {
                self.drag_over = Some(payload);
                self.picker.drop = Some(None);
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::DragMove(pos) => {
                let off = self.scroller.offset(cx.now());
                let target = self
                    .drag_over
                    .as_ref()
                    .map(|payload| self.drop_row(pos, off.y, payload));
                // Rows dragged out of this list may land on another row of it;
                // dropping them back into the list itself would do nothing.
                let own = !self.picker.dragging.is_empty();
                let shown = target.filter(|t| t.is_some() || !own);
                if self.picker.drop != shown {
                    self.picker.drop = shown;
                    cx.request_paint();
                }
                // Hovering near an end scrolls, so far rows can be reached.
                let view = self.scroller.view();
                let edge = self.row_h / 2.0;
                if pos.y < view.y + edge {
                    self.scroller
                        .scroll_by(cx, Point::new(0.0, -self.row_h), false);
                } else if pos.y > view.bottom() - edge {
                    self.scroller
                        .scroll_by(cx, Point::new(0.0, self.row_h), false);
                }
                Response::Handled
            }
            WidgetEvent::DragLeave => {
                self.drag_over = None;
                self.picker.drop = None;
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::Drop { payload, pos } => {
                let off = self.scroller.offset(cx.now());
                let row = self.drop_row(pos, off.y, &payload);
                self.drag_over = None;
                self.picker.drop = None;
                if row.is_some() || self.picker.dragging.is_empty() {
                    cx.emit(ActionKind::Dropped(payload, row));
                }
                cx.request_paint();
                Response::Handled
            }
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
        self.model.accepts_drop(None, payload)
    }

    fn cursor(&self, pos: Point) -> CursorShape {
        let resizing = matches!(self.header_press, Some(HeaderPress::Resize { .. }));
        let off_x = self.scroller.target().x;
        if resizing || matches!(self.header_part(pos, off_x), Some(HeaderPart::Edge(_))) {
            CursorShape::ResizeHorizontal
        } else {
            CursorShape::Default
        }
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;
    use std::cell::Cell;

    use super::*;
    use crate::app::App;
    use crate::event::Event;
    use crate::layout::Flex;
    use crate::theme::Theme;
    use crate::widget::WidgetId;
    use crate::widgets::model::VecModel;
    use crate::widgets::testkit::{
        app_with, button, click, click_with, drag, key, kinds, typed, Clock,
    };

    fn names() -> VecModel {
        VecModel::from_strings(&[
            "Anna", "Bert", "Berta", "Carl", "Dora", "Emil", "Frida", "Gustav", "Hanna", "Ida",
            "Jakob", "Karl",
        ])
    }

    /// Rows are 24 px high and start below the 1 px frame; without a header
    /// row `i` is centred at y = 1 + 24 i + 12.
    fn row_y(i: usize) -> f32 {
        13.0 + 24.0 * i as f32
    }

    fn selected(app: &App, id: WidgetId) -> Vec<usize> {
        app.widget::<ListView>(id)
            .map(ListView::selected_rows)
            .unwrap_or_default()
    }

    #[test]
    fn clicks_select_and_modifiers_extend() {
        let list = ListView::new(names()).multi_select(true);
        let (mut app, id) = app_with(list, Size::new(300.0, 200.0));
        let mut t = Clock::new();
        click(&mut app, Point::new(40.0, row_y(1)), t.tick());
        assert_eq!(kinds(&mut app), [ActionKind::Selected(Some(1))]);
        click_with(
            &mut app,
            Point::new(40.0, row_y(3)),
            Modifiers::SHIFT,
            t.tick(),
        );
        assert_eq!(selected(&app, id), [1, 2, 3]);
        click_with(
            &mut app,
            Point::new(40.0, row_y(2)),
            Modifiers::CTRL,
            t.tick(),
        );
        assert_eq!(selected(&app, id), [1, 3]);
        kinds(&mut app);
        // A double click opens the row.
        click(&mut app, Point::new(40.0, row_y(4)), t.tick());
        click(&mut app, Point::new(40.0, row_y(4)), t.soon());
        assert_eq!(
            kinds(&mut app),
            [ActionKind::Selected(Some(4)), ActionKind::Activated(4)]
        );
        // A click below the rows clears the selection.
        let (mut app, id) = app_with(
            ListView::new(VecModel::from_strings(&["a", "b"])),
            Size::new(300.0, 200.0),
        );
        click(&mut app, Point::new(40.0, row_y(0)), t.tick());
        click(&mut app, Point::new(40.0, row_y(5)), t.tick());
        assert!(selected(&app, id).is_empty());
    }

    struct Procs {
        /// (name, depth, expander)
        rows: Vec<(&'static str, usize, Option<bool>)>,
    }

    impl ListModel for Procs {
        fn len(&self) -> usize {
            self.rows.len()
        }

        fn text(&self, row: usize, _column: usize) -> Cow<'_, str> {
            Cow::Borrowed(self.rows[row].0)
        }

        fn depth(&self, row: usize) -> usize {
            self.rows[row].1
        }

        fn expander(&self, row: usize) -> Option<bool> {
            self.rows[row].2
        }
    }

    #[test]
    fn tree_columns_expand_and_walk_up() {
        let model = Procs {
            rows: vec![
                ("systemd", 0, Some(true)),
                ("sshd", 1, Some(false)),
                ("bash", 1, None),
            ],
        };
        let list = ListView::new(model)
            .tree(true)
            .columns(vec![Column::new("Name", 200.0), Column::new("PID", 80.0)]);
        let (mut app, id) = app_with(list, Size::new(320.0, 200.0));
        let mut t = Clock::new();
        let r = app
            .widget::<ListView>(id)
            .map(|l| l.row_rect(1))
            .unwrap_or_else(|| panic!("list"));
        // The expander of a depth 1 row sits in the second indent step.
        click(
            &mut app,
            Point::new(r.x + TREE_INDENT * 1.5, r.center().y),
            t.tick(),
        );
        assert_eq!(kinds(&mut app), [ActionKind::Expanded(1, true)]);
        click(
            &mut app,
            Point::new(r.x + 120.0, r.center().y + 24.0),
            t.tick(),
        );
        key(&mut app, Keysym::LEFT, Modifiers::NONE, t.tick());
        key(&mut app, Keysym::LEFT, Modifiers::NONE, t.tick());
        assert_eq!(
            kinds(&mut app),
            [
                ActionKind::Selected(Some(2)),
                ActionKind::Selected(Some(0)),
                ActionKind::Expanded(0, false)
            ]
        );
    }

    #[test]
    fn keyboard_moves_opens_and_finds() {
        let list = ListView::new(names()).multi_select(true);
        let (mut app, id) = app_with(list, Size::new(300.0, 100.0));
        let mut t = Clock::new();
        key(&mut app, Keysym::DOWN, Modifiers::NONE, t.tick());
        assert_eq!(selected(&app, id), [0]);
        key(&mut app, Keysym::END, Modifiers::NONE, t.tick());
        assert_eq!(selected(&app, id), [11]);
        // The list scrolled so the last row is visible.
        let rect = app.widget::<ListView>(id).map(|l| l.row_rect(11));
        assert!(rect.is_some_and(|r| r.bottom() <= 99.0 && r.y >= 1.0));
        key(&mut app, Keysym::UP, Modifiers::SHIFT, t.tick());
        key(&mut app, Keysym::UP, Modifiers::SHIFT, t.tick());
        assert_eq!(selected(&app, id), [9, 10, 11]);
        kinds(&mut app);
        key(&mut app, Keysym::RETURN, Modifiers::NONE, t.tick());
        assert_eq!(kinds(&mut app), [ActionKind::Activated(9)]);
        typed(&mut app, "be", t.tick());
        assert_eq!(selected(&app, id), [1]);
        key(&mut app, Keysym::A, Modifiers::CTRL, t.tick());
        assert_eq!(selected(&app, id).len(), 12);
        key(&mut app, Keysym::HOME, Modifiers::NONE, t.tick());
        key(&mut app, Keysym::PAGE_DOWN, Modifiers::NONE, t.tick());
        // 98 px of rows show four rows; a page moves by three.
        assert_eq!(selected(&app, id), [3]);
    }

    #[test]
    fn hover_repaints_only_the_rows_it_touches() {
        let (mut app, _) = app_with(ListView::new(names()), Size::new(300.0, 200.0));
        let mut t = Clock::new();
        app.handle(Event::PointerMove(Point::new(40.0, row_y(1))), t.tick());
        app.render();
        app.handle(Event::PointerMove(Point::new(40.0, row_y(2))), t.tick());
        let damage = app.render();
        // Rows 1 and 2 span y = 25 to 73 inside the frame.
        assert!(!damage.is_empty());
        assert!(
            damage.iter().all(|r| r.y >= 25 && r.bottom() <= 73),
            "{damage:?}"
        );
        app.handle(Event::PointerLeave, t.tick());
        let damage = app.render();
        assert!(!damage.is_empty());
        assert!(
            damage.iter().all(|r| r.y >= 49 && r.bottom() <= 73),
            "{damage:?}"
        );
    }

    #[test]
    fn header_sorts_and_resizes() {
        let list = ListView::new(names()).columns(vec![
            Column::new("Name", 120.0),
            Column::new("Größe", 80.0).align(Align::End),
        ]);
        let (mut app, id) = app_with(list, Size::new(400.0, 200.0));
        let mut t = Clock::new();
        click(&mut app, Point::new(40.0, 12.0), t.tick());
        click(&mut app, Point::new(40.0, 12.0), t.tick());
        click(&mut app, Point::new(160.0, 12.0), t.tick());
        assert_eq!(
            kinds(&mut app),
            [
                ActionKind::Sorted {
                    column: 0,
                    ascending: true
                },
                ActionKind::Sorted {
                    column: 0,
                    ascending: false
                },
                ActionKind::Sorted {
                    column: 1,
                    ascending: true
                },
            ]
        );
        // The edge between the columns is at x = 1 + 120.
        let edge = Point::new(121.0, 12.0);
        assert_eq!(
            app.widget::<ListView>(id).map(|l| l.cursor(edge)),
            Some(CursorShape::ResizeHorizontal)
        );
        drag(&mut app, edge, Point::new(181.0, 12.0), t.tick());
        let widths = app.widget::<ListView>(id).map(ListView::column_widths);
        assert_eq!(widths, Some(vec![180.0, 80.0]));
        drag(
            &mut app,
            Point::new(181.0, 12.0),
            Point::new(0.0, 12.0),
            t.tick(),
        );
        let widths = app.widget::<ListView>(id).map(ListView::column_widths);
        assert_eq!(widths, Some(vec![MIN_COLUMN, 80.0]));
        assert!(kinds(&mut app).is_empty());
        // Rows start below the header.
        click(&mut app, Point::new(40.0, 25.0 + 12.0), t.tick());
        assert_eq!(selected(&app, id), [0]);
    }

    /// A huge model that counts how many cells were asked for.
    struct Huge {
        len: usize,
        asked: Cell<usize>,
    }

    impl ListModel for Huge {
        fn len(&self) -> usize {
            self.len
        }

        fn text(&self, row: usize, _column: usize) -> Cow<'_, str> {
            self.asked.set(self.asked.get() + 1);
            Cow::Owned(format!("Zeile {row}"))
        }
    }

    #[test]
    fn huge_models_paint_only_visible_rows() {
        let model = Huge {
            len: 100_000,
            asked: Cell::new(0),
        };
        let (mut app, id) = app_with(ListView::new(model), Size::new(300.0, 242.0));
        let asked = |app: &App| {
            app.widget::<ListView>(id)
                .and_then(|l| l.model_as::<Huge>())
                .map_or(0, |m| m.asked.get())
        };
        // Ten rows fit, an eleventh may peek in.
        assert!(asked(&app) <= 11, "asked {}", asked(&app));
        let mut t = Clock::new();
        key(&mut app, Keysym::END, Modifiers::NONE, t.tick());
        let before = asked(&app);
        app.render();
        assert!(asked(&app) - before <= 11);
        assert_eq!(selected(&app, id), [99_999]);
        let rect = app.widget::<ListView>(id).map(|l| l.row_rect(99_999));
        assert!(rect.is_some_and(|r| (r.bottom() - 241.0).abs() < 0.5));
    }

    #[test]
    fn right_click_selects_and_asks_for_a_menu() {
        let list = ListView::new(names()).multi_select(true);
        let (mut app, id) = app_with(list, Size::new(300.0, 200.0));
        let mut t = Clock::new();
        let at = Point::new(40.0, row_y(2));
        let now = t.tick();
        button(&mut app, at, MouseButton::Right, true, now);
        button(&mut app, at, MouseButton::Right, false, now);
        assert_eq!(
            kinds(&mut app),
            [
                ActionKind::Selected(Some(2)),
                ActionKind::ContextMenu {
                    pos: at,
                    row: Some(2)
                }
            ]
        );
        assert_eq!(selected(&app, id), [2]);
        key(&mut app, Keysym::MENU, Modifiers::NONE, t.tick());
        let menu = kinds(&mut app);
        assert!(matches!(
            menu.as_slice(),
            [ActionKind::ContextMenu { row: Some(2), .. }]
        ));
    }

    /// Rows that drag as their names and take drops on folders only.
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
                mime: "text/plain".into(),
                data: names.join("\n"),
                label: names.join(", "),
                icon: None,
            })
        }

        fn accepts_drop(&self, row: Option<usize>, payload: &DragPayload) -> bool {
            payload.mime == "text/plain"
                && row.is_none_or(|r| self.0.text(r, 0).starts_with("Ordner"))
        }
    }

    #[test]
    fn rows_drag_onto_other_lists() {
        let mut app = App::new(Theme::default(), Size::new(400.0, 200.0), 1.0)
            .unwrap_or_else(|| panic!("frame"));
        let root = app.add(Flex::row());
        let model = || {
            Files(VecModel::from_strings(&[
                "Brief", "Ordner A", "Notiz", "Ordner B",
            ]))
        };
        let left = app.add_child(root, ListView::new(model()).multi_select(true));
        let right = app.add_child(root, ListView::new(model()));
        for id in [left, right] {
            app.update_props(id, |p| p.flex = 1.0);
        }
        app.set_root(root);
        app.render();
        let mut t = Clock::new();
        click(&mut app, Point::new(40.0, row_y(0)), t.tick());
        click_with(
            &mut app,
            Point::new(40.0, row_y(2)),
            Modifiers::CTRL,
            t.tick(),
        );
        assert_eq!(selected(&app, left), [0, 2]);
        kinds(&mut app);
        // Onto a folder row of the other list ...
        drag(
            &mut app,
            Point::new(40.0, row_y(2)),
            Point::new(260.0, row_y(1)),
            t.tick(),
        );
        let dropped = kinds(&mut app);
        let Some(ActionKind::Dropped(payload, row)) = dropped.last() else {
            panic!("no drop: {dropped:?}");
        };
        assert_eq!(payload.data, "Brief\nNotiz");
        assert_eq!(*row, Some(1));
        // ... the selection stayed for the drag ...
        assert_eq!(selected(&app, left), [0, 2]);
        // ... and onto a plain row the drop goes to the list itself.
        drag(
            &mut app,
            Point::new(40.0, row_y(0)),
            Point::new(260.0, row_y(2)),
            t.tick(),
        );
        let dropped = kinds(&mut app);
        assert!(matches!(dropped.last(), Some(ActionKind::Dropped(_, None))));
        // Rows dropped onto themselves or back into their list do nothing,
        // another row of the same list takes them.
        drag(
            &mut app,
            Point::new(40.0, row_y(0)),
            Point::new(40.0, row_y(2)),
            t.tick(),
        );
        assert!(kinds(&mut app).is_empty());
        drag(
            &mut app,
            Point::new(40.0, row_y(0)),
            Point::new(40.0, row_y(3)),
            t.tick(),
        );
        assert!(matches!(
            kinds(&mut app).last(),
            Some(ActionKind::Dropped(_, Some(3)))
        ));
    }
}
