// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Icon grids: large icons with their names below, in rows that follow the
//! width, backed by the same [`ListModel`] as list views.

use std::any::Any;
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::time::Instant;

use orbit_i18n::tr;

use crate::app::Cx;
use crate::event::{KeyEvent, Keysym, Modifiers, MouseButton};
use crate::geom::{Point, Rect, Size};
use crate::painter::{Align, Fill, Painter};
use crate::speech::Speech;
use crate::widget::{ActionKind, DragPayload, PaintCx, Response, Widget, WidgetEvent};
use crate::widgets::model::{KeyOutcome, ListModel, PickMove, Picker, Selection};
use crate::widgets::scroll::Scroller;
use crate::widgets::wants_menu;

/// Room between the well and the outer cells.
const PAD: f32 = 4.0;
/// Room above the icon and between the icon and the name.
const ICON_GAP: f32 = 4.0;
/// Room inside a name plate left and right of the text; plates of
/// neighbouring cells keep the same distance.
const PLATE_PAD: f32 = 4.0;
/// Room inside a name plate above and below the text.
const PLATE_PAD_Y: f32 = 2.0;
/// Lines of a name; the current item shows more while the grid has the
/// focus, so its whole name can be read.
const NAME_LINES: usize = 2;
const EXPANDED_LINES: usize = 5;
/// Cells a grid asks for when nothing else decides its size.
const PREFERRED_COLUMNS: f32 = 4.0;
const PREFERRED_ROWS: f32 = 3.0;
/// Names kept broken into lines; more are forgotten at once.
const NAME_CACHE: usize = 4096;

/// A name broken into lines.
#[derive(Debug, Clone, Default, PartialEq)]
struct NameLines {
    /// Byte ranges of the lines, at most as many as asked for.
    lines: Vec<Range<usize>>,
    widths: Vec<f32>,
    /// Text is left after the last line.
    cut: bool,
}

impl NameLines {
    /// Lines shown when `max` fit: the text of the last one runs to the
    /// end of the name and is shortened with an ellipsis when painted.
    fn shown(&self, max: usize) -> usize {
        self.lines.len().min(max)
    }

    fn truncated(&self, max: usize) -> bool {
        self.cut || self.lines.len() > max
    }

    /// Width of the widest line shown, at most `width`.
    fn width(&self, max: usize, width: f32) -> f32 {
        let n = self.shown(max);
        let widest = self.widths[..n].iter().copied().fold(0.0, f32::max);
        if self.truncated(max) {
            width
        } else {
            widest.min(width)
        }
    }
}

/// Break `name` into at most `max_lines` lines no wider than `width`. Lines
/// end after a space, dash or underscore or before a dot where possible;
/// words wider than a line break anywhere.
fn break_name(
    name: &str,
    width: f32,
    max_lines: usize,
    mut measure: impl FnMut(&str) -> f32,
) -> NameLines {
    let mut out = NameLines::default();
    let mut start = 0;
    loop {
        start += name[start..].len() - name[start..].trim_start().len();
        if start >= name.len() || out.lines.len() >= max_lines {
            break;
        }
        let rest = &name[start..];
        let whole = measure(rest);
        if whole <= width {
            out.lines.push(start..name.len());
            out.widths.push(whole);
            start = name.len();
            break;
        }
        // Ends of the prefixes with one, two, ... characters.
        let ends: Vec<usize> = rest
            .char_indices()
            .skip(1)
            .map(|(i, _)| i)
            .chain([rest.len()])
            .collect();
        let (mut lo, mut hi) = (0, ends.len() - 1);
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if measure(&rest[..ends[mid]]) <= width {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        let fit = ends[lo];
        let soft = ends[..=lo].iter().rev().copied().find(|&p| {
            let before = rest[..p].chars().next_back();
            let after = rest[p..].chars().next();
            matches!(before, Some(' ' | '-' | '_')) || matches!(after, Some('.' | ' '))
        });
        let end = soft
            .filter(|&p| !rest[..p].trim_end().is_empty())
            .unwrap_or(fit);
        let line = rest[..end].trim_end();
        out.lines.push(start..start + line.len());
        out.widths.push(measure(line));
        start += end;
    }
    out.cut = start < name.len();
    out
}

/// A rubber band drawn from empty space.
#[derive(Debug, Clone, PartialEq)]
struct Band {
    /// Corners in content coordinates, so the band stays put while the
    /// grid scrolls under it.
    start: Point,
    end: Point,
    /// Selected before the band, kept when Ctrl was held.
    base: BTreeSet<usize>,
}

impl Band {
    fn rect(&self) -> Rect {
        let (x0, x1) = (self.start.x.min(self.end.x), self.start.x.max(self.end.x));
        let (y0, y1) = (self.start.y.min(self.end.y), self.start.y.max(self.end.y));
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }
}

/// Large icons with their names below, row by row.
///
/// Items are selected like the rows of a [`crate::widgets::ListView`], and
/// also with a rubber band drawn from empty space (Ctrl adds to the
/// selection). The arrow keys move in two dimensions.
pub struct IconGrid {
    model: Box<dyn ListModel>,
    picker: Picker,
    scroller: Scroller,
    placeholder: String,
    rect: Rect,
    hover: Option<usize>,
    band: Option<Band>,
    /// Scroll offset when the button went down, to place a band's start.
    press_offset: Point,
    drag_over: Option<DragPayload>,
    columns: usize,
    cell: Size,
    icon: f32,
    line_h: f32,
    /// Names broken into lines for the current cell width.
    names: HashMap<usize, NameLines>,
}

impl IconGrid {
    pub fn new(model: impl ListModel) -> Self {
        Self {
            model: Box::new(model),
            picker: Picker::default(),
            scroller: Scroller::vertical(),
            placeholder: String::new(),
            rect: Rect::ZERO,
            hover: None,
            band: None,
            press_offset: Point::new(0.0, 0.0),
            drag_over: None,
            columns: 1,
            cell: Size::new(96.0, 96.0),
            icon: 48.0,
            line_h: 17.0,
            names: HashMap::new(),
        }
    }

    pub fn multi_select(mut self, multi: bool) -> Self {
        self.picker.multi = multi;
        self
    }

    /// Text shown in an empty grid.
    pub fn placeholder(mut self, text: &str) -> Self {
        text.clone_into(&mut self.placeholder);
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

    /// Show another model: the selection is cleared and the grid scrolls
    /// back to the top.
    pub fn set_model(&mut self, cx: &mut Cx<'_>, model: impl ListModel) {
        self.model = Box::new(model);
        self.picker.sel = Selection::default();
        self.hover = None;
        self.names.clear();
        self.scroller.scroll_to(cx, Point::new(0.0, 0.0), false);
        cx.request_layout();
        cx.request_paint();
    }

    /// The model changed: names are broken anew and selected items that
    /// are gone are dropped.
    pub fn refresh(&mut self, cx: &mut Cx<'_>) {
        self.picker.sel.clamp(self.model.len());
        self.names.clear();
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

    /// Select one item (or none) and scroll it into view; reports nothing.
    pub fn select(&mut self, cx: &mut Cx<'_>, item: Option<usize>) {
        match item.filter(|&i| i < self.model.len()) {
            Some(i) => {
                self.picker.sel.select_only(i);
                self.reveal(cx, i);
            }
            None => self.picker.sel.clear(),
        }
        cx.request_paint();
    }

    /// Select exactly `items`, for restoring a selection after a reload.
    pub fn select_rows(&mut self, cx: &mut Cx<'_>, items: &[usize]) {
        let len = self.model.len();
        self.picker
            .sel
            .set(items.iter().copied().filter(|&i| i < len));
        if let Some(c) = self.picker.sel.current() {
            self.reveal(cx, c);
        }
        cx.request_paint();
    }

    /// Items per row at the current width.
    pub fn columns_shown(&self) -> usize {
        self.columns
    }

    /// Where an item's cell is in window coordinates.
    pub fn item_rect(&self, item: usize) -> Rect {
        let view = self.scroller.view();
        let off = self.scroller.target();
        self.cell_rect(item)
            .translate(view.x - off.x, view.y - off.y)
    }

    /// The cell of an item in content coordinates.
    fn cell_rect(&self, item: usize) -> Rect {
        let cols = self.columns.max(1);
        let (col, row) = (item % cols, item / cols);
        Rect::new(
            PAD + col as f32 * self.cell.w,
            PAD + row as f32 * self.cell.h,
            self.cell.w,
            self.cell.h,
        )
    }

    fn icon_rect(&self, cell: Rect) -> Rect {
        let x = cell.x + ((cell.w - self.icon) / 2.0).round();
        Rect::new(x, cell.y + ICON_GAP, self.icon, self.icon)
    }

    /// Widest text of a name.
    fn text_width(&self) -> f32 {
        (self.cell.w - 3.0 * PLATE_PAD).max(PLATE_PAD)
    }

    /// The plate behind a name of `lines` lines `text_w` wide.
    fn plate_rect(&self, cell: Rect, lines: usize, text_w: f32) -> Rect {
        let w = text_w.ceil() + 2.0 * PLATE_PAD;
        let x = cell.x + ((cell.w - w) / 2.0).round();
        let y = cell.y + ICON_GAP + self.icon + ICON_GAP;
        Rect::new(x, y, w, lines as f32 * self.line_h + 2.0 * PLATE_PAD_Y)
    }

    /// The name plate of an item as it is normally shown; before its name
    /// was measured, the widest plate.
    fn name_rect(&self, item: usize, cell: Rect) -> Rect {
        let width = self.text_width();
        match self.names.get(&item) {
            Some(n) => self.plate_rect(cell, n.shown(NAME_LINES), n.width(NAME_LINES, width)),
            None => self.plate_rect(cell, NAME_LINES, width),
        }
    }

    /// The part of an item that reacts to the pointer: its icon and its
    /// name, so the space around them starts a rubber band.
    fn hits(&self, item: usize, content: Point) -> bool {
        let cell = self.cell_rect(item);
        self.icon_rect(cell).inflate(2.0).contains(content)
            || self.name_rect(item, cell).contains(content)
    }

    /// Content coordinates of a window position.
    fn to_content(&self, pos: Point, off: Point) -> Point {
        let view = self.scroller.view();
        Point::new(pos.x - view.x + off.x, pos.y - view.y + off.y)
    }

    fn item_at(&self, pos: Point, off: Point) -> Option<usize> {
        if !self.scroller.view().contains(pos) {
            return None;
        }
        let c = self.to_content(pos, off);
        let col = ((c.x - PAD) / self.cell.w).floor();
        let row = ((c.y - PAD) / self.cell.h).floor();
        if col < 0.0 || row < 0.0 || col as usize >= self.columns {
            return None;
        }
        let item = row as usize * self.columns + col as usize;
        (item < self.model.len() && self.hits(item, c)).then_some(item)
    }

    /// Items whose icon or name touch `r` (content coordinates).
    fn items_in(&self, r: Rect) -> BTreeSet<usize> {
        let len = self.model.len();
        let cols = self.columns.max(1);
        let row0 = ((r.y - PAD) / self.cell.h).floor().max(0.0) as usize;
        let row1 = ((r.bottom() - PAD) / self.cell.h).floor().max(0.0) as usize;
        let col0 = ((r.x - PAD) / self.cell.w).floor().max(0.0) as usize;
        let col1 = (((r.right() - PAD) / self.cell.w).floor().max(0.0) as usize).min(cols - 1);
        let mut found = BTreeSet::new();
        for row in row0..=row1 {
            for col in col0..=col1 {
                let item = row * cols + col;
                if item >= len {
                    break;
                }
                let cell = self.cell_rect(item);
                if self.icon_rect(cell).intersects(&r) || self.name_rect(item, cell).intersects(&r)
                {
                    found.insert(item);
                }
            }
        }
        found
    }

    fn reveal(&mut self, cx: &mut Cx<'_>, item: usize) {
        let cell = self.cell_rect(item);
        let r = Rect::new(0.0, cell.y - PAD, 0.0, cell.h + 2.0 * PAD);
        self.scroller.ensure_visible(cx, r, false);
    }

    fn rows_per_page(&self) -> usize {
        ((self.scroller.view().h / self.cell.h).floor() as usize).max(1)
    }

    fn report(&mut self, cx: &mut Cx<'_>) {
        cx.emit(ActionKind::Selected(self.picker.sel.primary()));
        cx.request_paint();
    }

    /// Break the names of `items` that are not broken yet.
    fn break_names(&mut self, items: Range<usize>, mut measure: impl FnMut(&str) -> f32) {
        if self.names.len() > NAME_CACHE {
            self.names.clear();
        }
        let width = self.text_width();
        for i in items {
            if !self.names.contains_key(&i) {
                let name = self.model.text(i, 0);
                let lines = break_name(&name, width, EXPANDED_LINES, &mut measure);
                self.names.insert(i, lines);
            }
        }
    }

    /// Items in the rows that `view_h` shows at the offset `off_y`.
    fn visible(&self, off_y: f32, view_h: f32) -> Range<usize> {
        let cols = self.columns.max(1);
        let first = ((off_y - PAD) / self.cell.h).floor().max(0.0) as usize;
        let last = ((off_y + view_h - PAD) / self.cell.h).floor().max(0.0) as usize;
        let len = self.model.len();
        (first * cols).min(len)..((last + 1) * cols).min(len)
    }

    /// Where a drop would go: the item if the model takes it there,
    /// otherwise the grid itself.
    fn drop_item(&self, pos: Point, off: Point, payload: &DragPayload) -> Option<usize> {
        self.item_at(pos, off).filter(|i| {
            !self.picker.dragging.contains(i) && self.model.accepts_drop(Some(*i), payload)
        })
    }

    fn press(&mut self, cx: &mut Cx<'_>, pos: Point, clicks: u32, mods: Modifiers) -> Response {
        let off = self.scroller.offset(cx.now());
        let item = self.item_at(pos, off);
        if clicks >= 2 {
            if let Some(i) = item.filter(|&i| self.picker.sel.contains(i)) {
                cx.emit(ActionKind::Activated(i));
            }
            return Response::Handled;
        }
        self.press_offset = off;
        if self.picker.press(item, pos, mods) {
            self.report(cx);
        }
        cx.request_paint();
        Response::Capture
    }

    fn pointer_move(&mut self, cx: &mut Cx<'_>, pos: Point) -> Response {
        let off = self.scroller.offset(cx.now());
        if self.picker.pressing() {
            let threshold = cx.theme().metrics.drag_threshold;
            match self.picker.moved(pos, threshold) {
                PickMove::Drag(items) => {
                    if let Some(payload) = self.model.drag(&items) {
                        self.picker.dragging = items;
                        cx.start_drag(payload);
                    }
                }
                PickMove::Sweep if self.picker.pressed_item().is_none() => {
                    self.stretch_band(cx, pos);
                }
                PickMove::Sweep | PickMove::Nothing => {}
            }
            return Response::Handled;
        }
        let hover = self.item_at(pos, off);
        if hover != self.hover {
            // Only the cells losing and gaining the highlight change.
            for item in [self.hover, hover].into_iter().flatten() {
                cx.request_paint_rect(self.item_area(item, off));
            }
            self.hover = hover;
        }
        Response::Handled
    }

    /// The visible part of an item's cell at the scroll offset `off`.
    fn item_area(&self, item: usize, off: Point) -> Rect {
        let view = self.scroller.view();
        self.cell_rect(item)
            .translate(view.x - off.x, view.y - off.y)
            .intersect(&view)
    }

    /// The pointer moved with a band drawn: scroll when it left the view,
    /// then select what the band touches.
    fn stretch_band(&mut self, cx: &mut Cx<'_>, pos: Point) {
        if !self.picker.multi {
            return;
        }
        let view = self.scroller.view();
        let dy = if pos.y < view.y {
            pos.y - view.y
        } else if pos.y > view.bottom() {
            pos.y - view.bottom()
        } else {
            0.0
        };
        if dy != 0.0 {
            self.scroller.scroll_by(cx, Point::new(0.0, dy), false);
        }
        let off = self.scroller.offset(cx.now());
        let clamped = Point::new(
            pos.x.clamp(view.x, view.right()),
            pos.y.clamp(view.y, view.bottom()),
        );
        let end = self.to_content(clamped, off);
        let band = match self.band.take() {
            Some(b) => Band { end, ..b },
            None => {
                let origin = self.picker.origin().unwrap_or(pos);
                Band {
                    start: self.to_content(origin, self.press_offset),
                    end,
                    base: if cx.mods().ctrl {
                        self.picker.sel.rows().collect()
                    } else {
                        BTreeSet::new()
                    },
                }
            }
        };
        let mut chosen = self.items_in(band.rect());
        chosen.extend(band.base.iter().copied());
        let before: BTreeSet<usize> = self.picker.sel.rows().collect();
        self.band = Some(band);
        if chosen != before {
            self.picker.sel.set(chosen);
            self.report(cx);
        }
        cx.request_paint();
    }

    /// Right click: the item under the pointer joins or becomes the
    /// selection, then the application is asked for a context menu.
    fn context_click(&mut self, cx: &mut Cx<'_>, pos: Point) -> Response {
        if !self.scroller.view().contains(pos) {
            return Response::Handled;
        }
        let off = self.scroller.offset(cx.now());
        let item = self.item_at(pos, off);
        match item {
            Some(i) if !self.picker.sel.contains(i) => {
                self.picker.sel.select_only(i);
                self.report(cx);
            }
            Some(i) => self.picker.sel.set_current(Some(i)),
            None if !self.picker.sel.is_empty() => {
                self.picker.sel.clear();
                self.report(cx);
            }
            None => {}
        }
        cx.emit(ActionKind::ContextMenu { pos, row: item });
        cx.request_paint();
        Response::Handled
    }

    /// The item an arrow or page key leads to from `cur`.
    fn target(&self, key: Keysym, cur: Option<usize>) -> Option<usize> {
        let len = self.model.len();
        let last = len.checked_sub(1)?;
        let cols = self.columns.max(1);
        let page = self.rows_per_page() * cols;
        let Some(c) = cur else {
            return [
                Keysym::LEFT,
                Keysym::RIGHT,
                Keysym::UP,
                Keysym::DOWN,
                Keysym::PAGE_UP,
                Keysym::PAGE_DOWN,
                Keysym::HOME,
            ]
            .contains(&key)
            .then_some(0)
            .or((key == Keysym::END).then_some(last));
        };
        // Down from the row above a short last row lands on its last item.
        let down = |by: usize| {
            if c + by <= last {
                c + by
            } else if c / cols < last / cols {
                last
            } else {
                c
            }
        };
        match key {
            Keysym::LEFT => Some(c.saturating_sub(1)),
            Keysym::RIGHT => Some((c + 1).min(last)),
            Keysym::UP => Some(if c >= cols { c - cols } else { c }),
            Keysym::DOWN => Some(down(cols)),
            // Up a page, or to the same column in the first row.
            Keysym::PAGE_UP => Some(if c >= page { c - page } else { c % cols }),
            Keysym::PAGE_DOWN => Some(down(page)),
            Keysym::HOME => Some(0),
            Keysym::END => Some(last),
            _ => None,
        }
    }

    fn key(&mut self, cx: &mut Cx<'_>, k: &KeyEvent) -> Response {
        if wants_menu(k) {
            let item = self
                .picker
                .sel
                .current()
                .filter(|&c| self.picker.sel.contains(c));
            let view = self.scroller.view();
            let pos = match item {
                Some(i) => {
                    let r = self.item_rect(i);
                    Point::new(
                        r.center().x,
                        (r.y + ICON_GAP + self.icon).clamp(view.y, view.bottom()),
                    )
                }
                None => Point::new(view.x + PAD, view.y + PAD),
            };
            cx.emit(ActionKind::ContextMenu { pos, row: item });
            return Response::Handled;
        }
        if k.mods.alt || self.model.is_empty() {
            return Response::Ignored;
        }
        if let Some(t) = self.target(k.keysym, self.picker.sel.current()) {
            if self.picker.navigate(t, k.mods) {
                self.report(cx);
            }
            self.reveal(cx, t);
            cx.request_paint();
            return Response::Handled;
        }
        match self.picker.common_key(k, cx.now(), self.model.as_ref()) {
            KeyOutcome::Ignored => return Response::Ignored,
            KeyOutcome::Consumed => {}
            KeyOutcome::Changed => self.report(cx),
            KeyOutcome::Moved(i) => {
                self.reveal(cx, i);
                self.report(cx);
            }
            KeyOutcome::Activate(i) => cx.emit(ActionKind::Activated(i)),
        }
        Response::Handled
    }
}

impl IconGrid {
    fn paint_item(&self, p: &mut Painter<'_>, cx: &PaintCx, item: usize, off: Point, lines: usize) {
        let theme = p.theme();
        let (pal, m) = (&theme.palette, &theme.metrics);
        let font = theme.fonts.ui;
        let view = self.scroller.view();
        let cell = self
            .cell_rect(item)
            .translate(view.x - off.x, view.y - off.y);
        let selected = self.picker.sel.contains(item);
        let look = theme.row_selection(cx.focused, cx.window_active);
        let icon = self.icon_rect(cell);
        let width = self.text_width();
        let names = self.names.get(&item);
        let shown = names.map_or(1, |n| n.shown(lines).max(1));
        let plate = self.plate_rect(cell, shown, names.map_or(width, |n| n.width(lines, width)));
        let hovered = self.hover == Some(item) && !cx.disabled && !self.picker.pressing();
        let radius = m.radius - 1.0;
        if hovered && !selected {
            p.round_rect(cell.inflate(-2.0), m.radius, Fill::Solid(pal.hover));
        }
        if self.picker.drop == Some(Some(item)) {
            p.drop_highlight(cell.inflate(-2.0), m.radius);
        }
        let dim = cx.disabled || self.model.dimmed(item);
        if selected {
            let backdrop = icon.inflate(2.0);
            p.round_rect(backdrop, radius, Fill::Solid(look.fill.with_alpha(170)));
            p.outline(backdrop, radius, look.rim.fade(0.5));
        }
        if let Some(name) = self.model.icon(item) {
            p.icon(icon, name, if dim { 0.5 } else { 1.0 });
        }
        if selected {
            if shown > NAME_LINES {
                // The whole name lies over the cells below.
                p.shadow(plate, radius);
            }
            p.row_selection(plate, radius, &look, false, false);
        }
        let (color, shadow) = if cx.disabled {
            (pal.text_disabled, None)
        } else if selected {
            (look.text, look.text_shadow)
        } else if dim {
            (pal.text_dim, None)
        } else {
            (pal.text, None)
        };
        let text = self.model.text(item, 0);
        let line_rect = |k: usize| {
            Rect::new(
                plate.x + PLATE_PAD,
                plate.y + PLATE_PAD_Y + k as f32 * self.line_h,
                plate.w - 2.0 * PLATE_PAD,
                self.line_h,
            )
        };
        match names {
            Some(n) => {
                let cut = n.truncated(lines);
                for (k, range) in n.lines.iter().take(shown).enumerate() {
                    // The last line runs on to the end of the name, so an
                    // ellipsis shows that more is hidden.
                    let part = if cut && k + 1 == shown {
                        &text[range.start..]
                    } else {
                        &text[range.clone()]
                    };
                    p.text_shadowed(line_rect(k), part, font, color, shadow, Align::Center);
                }
            }
            None => p.text_shadowed(line_rect(0), &text, font, color, shadow, Align::Center),
        }
        if cx.focused && cx.focus_visible && self.picker.sel.current() == Some(item) {
            let ring = if selected {
                pal.white.with_alpha(150)
            } else {
                pal.pink_light
            };
            p.outline(plate, radius, ring);
        }
    }
}

impl Widget for IconGrid {
    fn speech(&self) -> Option<Speech> {
        let state = match self.current().filter(|r| *r < self.model.len()) {
            Some(row) => self.model.text(row, 0).into_owned(),
            None if self.model.is_empty() => self.placeholder.clone(),
            None => String::new(),
        };
        Some(Speech::new("", tr("Liste"), state))
    }

    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let m = &cx.theme().metrics;
        let w = PREFERRED_COLUMNS * m.grid_cell_width + 2.0 * PAD + m.scrollbar + 2.0;
        let h = PREFERRED_ROWS * m.grid_cell_height + 2.0 * PAD + 2.0;
        Size::new(w.min(avail.w), h.min(avail.h))
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        let theme = cx.theme();
        let min = Size::new(
            theme.metrics.grid_cell_width,
            theme.metrics.grid_cell_height,
        );
        self.icon = theme.metrics.icon_large;
        self.line_h = theme.fonts.ui.line_height();
        self.rect = rect;
        let inner = rect.inflate(-1.0);
        let len = self.model.len();
        // Cells share the room left over, so the columns spread evenly.
        let fit = |w: f32| {
            let room = (w - 2.0 * PAD).max(min.w);
            let cols = ((room / min.w).floor() as usize).max(1);
            (cols, (room / cols as f32).floor())
        };
        let content = |cols: usize| Size::new(0.0, 2.0 * PAD + len.div_ceil(cols) as f32 * min.h);
        let (mut cols, mut cell_w) = fit(inner.w);
        let view = self.scroller.set_geometry(cx, inner, content(cols));
        if view.w < inner.w {
            // The bar took room: fit the columns into what is left.
            (cols, cell_w) = fit(view.w);
            self.scroller.set_geometry(cx, inner, content(cols));
        }
        if cell_w != self.cell.w {
            self.names.clear();
        }
        self.columns = cols;
        self.cell = Size::new(cell_w, min.h);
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
        let view = self.scroller.view();
        let off = self.scroller.offset(cx.now);
        let items = self.visible(off.y, view.h);
        let font = theme.fonts.ui;
        self.break_names(items.clone(), |s| p.measure(s, font));
        // The current item shows its whole name over the cells below, so
        // it is painted last.
        let expanded = self
            .picker
            .sel
            .current()
            .filter(|&c| cx.focused && self.picker.sel.contains(c) && items.contains(&c));
        p.push_clip(view);
        for i in items.filter(|&i| Some(i) != expanded) {
            self.paint_item(p, cx, i, off, NAME_LINES);
        }
        if let Some(i) = expanded {
            self.paint_item(p, cx, i, off, EXPANDED_LINES);
        }
        p.pop_clip();
        if self.model.is_empty() && !self.placeholder.is_empty() {
            let r = Rect::new(view.x, view.y + 2.0 * PAD, view.w, m.row_height);
            p.text(r, &self.placeholder, font, pal.text_dim, Align::Center);
        }
    }

    fn paint_over(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let pal = &theme.palette;
        let radius = theme.metrics.radius;
        if let Some(band) = &self.band {
            let view = self.scroller.view();
            let off = self.scroller.offset(cx.now);
            let r = band
                .rect()
                .translate(view.x - off.x, view.y - off.y)
                .intersect(&view);
            if !r.is_empty() {
                p.fill_rect(r, pal.white.with_alpha(28));
                p.outline(r, 0.0, pal.pink_light.with_alpha(220));
            }
        }
        self.scroller.paint(p, cx.now, cx.disabled);
        if self.picker.drop == Some(None) {
            p.drop_highlight(cx.rect, radius);
        }
        if cx.focused && cx.focus_visible {
            p.focus_ring(cx.rect, radius);
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        if !self.picker.pressing() {
            if let Some(r) = self.scroller.event(cx, &event) {
                return r;
            }
        }
        match event {
            WidgetEvent::PointerMove(pos) => self.pointer_move(cx, pos),
            WidgetEvent::PointerLeave => {
                if let Some(item) = self.hover.take() {
                    let off = self.scroller.offset(cx.now());
                    cx.request_paint_rect(self.item_area(item, off));
                }
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                clicks,
                mods,
            } => self.press(cx, pos, clicks, mods),
            WidgetEvent::Press {
                pos,
                button: MouseButton::Right,
                ..
            } => self.context_click(cx, pos),
            WidgetEvent::Release {
                button: MouseButton::Left,
                ..
            } => {
                self.band = None;
                if self.picker.release() {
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
                    .map(|payload| self.drop_item(pos, off, payload));
                // Items dragged out of this grid may land on another item of
                // it; dropping them back onto the grid itself does nothing.
                let own = !self.picker.dragging.is_empty();
                let shown = target.filter(|t| t.is_some() || !own);
                if self.picker.drop != shown {
                    self.picker.drop = shown;
                    cx.request_paint();
                }
                let view = self.scroller.view();
                let edge = self.cell.h / 4.0;
                let step = self.cell.h / 4.0;
                if pos.y < view.y + edge {
                    self.scroller.scroll_by(cx, Point::new(0.0, -step), false);
                } else if pos.y > view.bottom() - edge {
                    self.scroller.scroll_by(cx, Point::new(0.0, step), false);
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
                let item = self.drop_item(pos, off, &payload);
                self.drag_over = None;
                self.picker.drop = None;
                if item.is_some() || self.picker.dragging.is_empty() {
                    cx.emit(ActionKind::Dropped(payload, item));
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
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;
    use std::cell::Cell;

    use super::*;
    use crate::app::App;
    use crate::event::Event;
    use crate::widget::WidgetId;
    use crate::widgets::model::VecModel;
    use crate::widgets::testkit::{app_with, click, click_with, drag, key, kinds, typed, Clock};

    const NAMES: [&str; 18] = [
        "Akten",
        "Bilder",
        "Briefe",
        "Code",
        "Dokumente",
        "Entwürfe",
        "Fotos",
        "Grafiken",
        "Hörbücher",
        "Installation",
        "Juni",
        "Karten",
        "Lieder",
        "Musik",
        "Notizen",
        "Ordner",
        "Projekte",
        "Quellen",
    ];

    /// Seven pixels per character, so tests can count.
    fn chars(s: &str) -> f32 {
        7.0 * s.chars().count() as f32
    }

    fn lines(name: &str, width: f32, max: usize) -> (Vec<&str>, bool) {
        let n = break_name(name, width, max, chars);
        let parts = n.lines.iter().map(|r| &name[r.clone()]).collect();
        (parts, n.cut)
    }

    fn grid(app: &App, id: WidgetId) -> &IconGrid {
        app.widget::<IconGrid>(id)
            .unwrap_or_else(|| panic!("no grid"))
    }

    fn selected(app: &App, id: WidgetId) -> Vec<usize> {
        grid(app, id).selected_rows()
    }

    /// Middle of an item's icon.
    fn icon(app: &App, id: WidgetId, item: usize) -> Point {
        let r = grid(app, id).item_rect(item);
        Point::new(r.center().x, r.y + ICON_GAP + 24.0)
    }

    /// A point in a cell beside the icon, above the name: empty space.
    fn beside(app: &App, id: WidgetId, item: usize) -> Point {
        let r = grid(app, id).item_rect(item);
        Point::new(r.x + 3.0, r.y + 20.0)
    }

    #[test]
    fn names_break_at_word_ends_and_inside_long_words() {
        assert_eq!(lines("Bilder", 84.0, 5), (vec!["Bilder"], false));
        assert_eq!(
            lines("Urlaub 2024 Mallorca", 84.0, 5),
            (vec!["Urlaub 2024", "Mallorca"], false)
        );
        assert_eq!(
            lines("bericht_final.pdf", 84.0, 5),
            (vec!["bericht_", "final.pdf"], false)
        );
        assert_eq!(
            lines("Steuererklaerung2023final", 84.0, 5),
            (vec!["Steuererklae", "rung2023fina", "l"], false)
        );
        assert_eq!(
            lines("Steuererklaerung2023final", 84.0, 2),
            (vec!["Steuererklae", "rung2023fina"], true)
        );
        // A dot ends a line before it, but a leading dot stays.
        assert_eq!(
            lines(".versteckte.datei", 84.0, 5),
            (vec![".versteckte", ".datei"], false)
        );
        assert_eq!(
            lines("Größe über Ärger", 70.0, 5),
            (vec!["Größe über", "Ärger"], false)
        );
        assert_eq!(lines("  ", 84.0, 5), (vec![], false));
        // Two lines of a longer name: the second runs to the end.
        let n = break_name(
            "ein sehr langer Dateiname mit vielen Wörtern",
            84.0,
            5,
            chars,
        );
        assert_eq!(n.shown(NAME_LINES), 2);
        assert!(n.truncated(NAME_LINES));
        assert_eq!(n.width(NAME_LINES, 84.0), 84.0);
        assert_eq!(
            break_name("kurz", 84.0, 5, chars).width(NAME_LINES, 84.0),
            28.0
        );
    }

    #[test]
    fn columns_follow_the_width() {
        let model = VecModel::from_strings(&NAMES);
        let (mut app, id) = app_with(IconGrid::new(model), Size::new(440.0, 300.0));
        // 438 px inside the frame, 16 px for the bar, 4 px padding each
        // side: four cells of 103 px.
        assert_eq!(grid(&app, id).columns_shown(), 4);
        assert_eq!(
            grid(&app, id).item_rect(5),
            Rect::new(108.0, 101.0, 103.0, 96.0)
        );
        app.handle(Event::Resize { w: 640.0, h: 300.0 }, Instant::now());
        app.render();
        assert_eq!(grid(&app, id).columns_shown(), 6);
        // Everything fits without a bar now: 638 - 8 = 630 = 6 * 105.
        app.handle(Event::Resize { w: 640.0, h: 400.0 }, Instant::now());
        app.render();
        assert_eq!(grid(&app, id).item_rect(1).w, 105.0);
    }

    #[test]
    fn hover_repaints_only_the_cells_it_touches() {
        let model = VecModel::from_strings(&NAMES);
        let (mut app, id) = app_with(IconGrid::new(model), Size::new(440.0, 300.0));
        let mut t = Clock::new();
        let cells = [0, 5].map(|i| grid(&app, id).item_rect(i));
        let icon = |cell: Rect| grid(&app, id).icon_rect(cell).center();
        let (from, to) = (icon(cells[0]), icon(cells[1]));
        app.handle(Event::PointerMove(from), t.tick());
        app.render();
        app.handle(Event::PointerMove(to), t.tick());
        let damage = app.render();
        let cells = cells.map(|c| c.to_device_outer(1.0));
        assert_eq!(damage.len(), 2, "{damage:?}");
        for d in &damage {
            assert!(
                cells.iter().any(|c| c.contains_rect(d)),
                "{d:?} outside {cells:?}"
            );
        }
        app.handle(Event::PointerLeave, t.tick());
        assert_eq!(app.render(), [cells[1]]);
    }

    #[test]
    fn clicks_and_keys_move_in_two_dimensions() {
        let model = VecModel::from_strings(&NAMES);
        let grid_w = IconGrid::new(model).multi_select(true);
        let (mut app, id) = app_with(grid_w, Size::new(440.0, 300.0));
        let mut t = Clock::new();
        let at = icon(&app, id, 5);
        click(&mut app, at, t.tick());
        assert_eq!(kinds(&mut app), [ActionKind::Selected(Some(5))]);
        for (k, expect) in [
            (Keysym::RIGHT, 6),
            (Keysym::DOWN, 10),
            (Keysym::UP, 6),
            (Keysym::LEFT, 5),
            (Keysym::UP, 1),
            (Keysym::UP, 1),
        ] {
            key(&mut app, k, Modifiers::NONE, t.tick());
            assert_eq!(selected(&app, id), [expect], "{k:?}");
        }
        // Down from the row above the short last row lands on its end.
        key(&mut app, Keysym::END, Modifiers::NONE, t.tick());
        key(&mut app, Keysym::UP, Modifiers::NONE, t.tick());
        key(&mut app, Keysym::RIGHT, Modifiers::NONE, t.tick());
        assert_eq!(selected(&app, id), [14]);
        key(&mut app, Keysym::DOWN, Modifiers::NONE, t.tick());
        assert_eq!(selected(&app, id), [17]);
        key(&mut app, Keysym::DOWN, Modifiers::NONE, t.tick());
        assert_eq!(selected(&app, id), [17]);
        // The grid scrolled so the last row is inside the view.
        let r = grid(&app, id).item_rect(17);
        assert!(r.y >= 1.0 && r.bottom() <= 299.0, "{r:?}");
        key(&mut app, Keysym::HOME, Modifiers::NONE, t.tick());
        key(&mut app, Keysym::RIGHT, Modifiers::SHIFT, t.tick());
        assert_eq!(selected(&app, id), [0, 1]);
        typed(&mut app, "br", t.tick());
        assert_eq!(selected(&app, id), [2]);
        kinds(&mut app);
        key(&mut app, Keysym::RETURN, Modifiers::NONE, t.tick());
        let at = icon(&app, id, 3);
        click(&mut app, at, t.tick());
        let at = icon(&app, id, 3);
        click(&mut app, at, t.soon());
        assert_eq!(
            kinds(&mut app),
            [
                ActionKind::Activated(2),
                ActionKind::Selected(Some(3)),
                ActionKind::Activated(3)
            ]
        );
    }

    #[test]
    fn rubber_bands_select_what_they_touch() {
        let model = VecModel::from_strings(&NAMES);
        let grid_w = IconGrid::new(model).multi_select(true);
        let (mut app, id) = app_with(grid_w, Size::new(440.0, 300.0));
        let mut t = Clock::new();
        // Beside the icon nothing is hit: a click there clears.
        let at = icon(&app, id, 2);
        click(&mut app, at, t.tick());
        let at = beside(&app, id, 2);
        click(&mut app, at, t.tick());
        assert!(selected(&app, id).is_empty());
        let (from, to) = (beside(&app, id, 0), icon(&app, id, 5));
        drag(&mut app, from, to, t.tick());
        assert_eq!(selected(&app, id), [0, 1, 4, 5]);
        app.handle(Event::Modifiers(Modifiers::CTRL), t.tick());
        let (from, to) = (beside(&app, id, 6), icon(&app, id, 7));
        drag(&mut app, from, to, t.tick());
        app.handle(Event::Modifiers(Modifiers::NONE), t.tick());
        assert_eq!(selected(&app, id), [0, 1, 4, 5, 6, 7]);
        assert!(grid(&app, id).band.is_none());
        // Ctrl+click toggles single items as in lists.
        let at = icon(&app, id, 4);

        click_with(&mut app, at, Modifiers::CTRL, t.tick());
        assert_eq!(selected(&app, id), [0, 1, 5, 6, 7]);
    }

    /// A huge model that counts how many names were asked for.
    struct Huge {
        asked: Cell<usize>,
    }

    impl ListModel for Huge {
        fn len(&self) -> usize {
            1_000_000
        }

        fn text(&self, row: usize, _column: usize) -> Cow<'_, str> {
            self.asked.set(self.asked.get() + 1);
            Cow::Owned(format!("Datei {row}"))
        }
    }

    #[test]
    fn huge_grids_touch_only_visible_items() {
        let model = Huge {
            asked: Cell::new(0),
        };
        let (mut app, id) = app_with(IconGrid::new(model), Size::new(440.0, 300.0));
        let asked = |app: &App| {
            grid(app, id)
                .model_as::<Huge>()
                .map_or(0, |m| m.asked.get())
        };
        // Four rows of four may show: every name is broken once and
        // painted once.
        assert!(asked(&app) <= 2 * 16, "asked {}", asked(&app));
        let mut t = Clock::new();
        key(&mut app, Keysym::END, Modifiers::NONE, t.tick());
        let before = asked(&app);
        app.render();
        assert!(
            asked(&app) - before <= 2 * 16,
            "asked {}",
            asked(&app) - before
        );
        assert_eq!(selected(&app, id), [999_999]);
    }
}
