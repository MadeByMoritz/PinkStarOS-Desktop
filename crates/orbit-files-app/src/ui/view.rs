// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The folder view: rows under a sortable header or large icons with
//! their names, both reading straight from the [`DirModel`] so a folder of
//! 100 000 files costs only the rows on screen.
//!
//! The kit's list and grid take a generic model; this view needs more of
//! a file manager: thumbnails, names edited in place, cut files drawn
//! faded, folders as drop targets and the middle button.

mod paint;
mod rename;

use crate::text;
use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::HashSet;
use std::ffi::OsString;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use orbit_files::listing::{SortKey, SortSpec};
use orbit_i18n::tr;
use orbit_kit::event::{KeyEvent, Keysym, Modifiers, MouseButton};
use orbit_kit::geom::{Point, Rect, Size};
use orbit_kit::painter::Painter;
use orbit_kit::speech::Speech;
use orbit_kit::widget::{CursorShape, DragPayload, PaintCx, Response};
use orbit_kit::widgets::{ScrollPolicy, Scroller};
use orbit_kit::{ActionKind, Cx, Widget, WidgetEvent};

use crate::clipboard::encode_uri_list;
use crate::entry::Entry;
use crate::mimetext::MimeText;
use crate::model::DirModel;
use crate::state::{ViewMode, COLUMN_MIN};
use crate::text::format;
use crate::thumbs::{ThumbStore, Thumbnailer};

pub use paint::tilde;
pub use rename::Rename;

use super::icons::Icons;

/// Room between a cell edge and its text.
const CELL_PAD: f32 = 8.0;
/// Room left of a row icon and between the icon and the name.
const ICON_PAD: f32 = 4.0;
/// Width of the sort arrow at the right end of a header section.
const SORT_ARROW: f32 = 16.0;
/// A header edge can be grabbed this far to either side.
const RESIZE_GRAB: f32 = 4.0;
/// Room right of the rows that belongs to no entry: a place to click that
/// clears the selection, opens the menu of the folder or starts a rubber
/// band, even when the rows fill the view.
const GUTTER: f32 = 28.0;
/// Room around the icon grid.
const PAD: f32 = 4.0;
/// Room above an icon and between it and its name.
const ICON_GAP: f32 = 4.0;
/// Room inside a name plate.
const PLATE_PAD: f32 = 4.0;
const PLATE_PAD_Y: f32 = 2.0;
/// Lines of a name under an icon, and of the current item's name, which
/// is shown whole over the cells below.
const NAME_LINES: usize = 2;
const EXPANDED_LINES: usize = 5;
/// Typing more than this apart starts a new search.
const FIND_RESET: Duration = Duration::from_millis(1000);
/// Names broken into lines are kept for this many entries at most.
const NAME_CACHE: usize = 4096;

/// What the view shares with the rest of the window.
#[derive(Clone)]
pub struct ViewDeps {
    pub icons: Rc<RefCell<Icons>>,
    pub describe: Rc<RefCell<MimeText>>,
    pub thumbs: Rc<RefCell<ThumbStore>>,
    pub thumbnailer: Option<Rc<Thumbnailer>>,
    pub cache_root: PathBuf,
    /// Shown as `~` in places.
    pub home: PathBuf,
}

/// Columns of the details view.
pub const COLUMN_COUNT: usize = 4;

/// What the rows of the view are: a folder, the trash, or search hits
/// from many folders, which show where they are instead of their type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Listing {
    Folder,
    Trash,
    Search,
}

fn column_title(column: usize, listing: Listing) -> &'static str {
    match (column, listing) {
        (0, _) => text::col_name(),
        (1, _) => text::col_size(),
        (2, Listing::Folder) => text::col_type(),
        (2, Listing::Trash) => text::col_origin(),
        (2, Listing::Search) => text::col_place(),
        (_, Listing::Trash) => text::col_deleted(),
        (_, _) => text::col_modified(),
    }
}

fn column_key(column: usize) -> SortKey {
    match column {
        1 => SortKey::Size,
        2 => SortKey::Type,
        3 => SortKey::Modified,
        _ => SortKey::Name,
    }
}

fn key_column(key: SortKey) -> usize {
    match key {
        SortKey::Name => 0,
        SortKey::Size => 1,
        SortKey::Type => 2,
        SortKey::Modified => 3,
    }
}

/// A name broken into lines for the icon view.
#[derive(Debug, Clone, Default, PartialEq)]
struct Lines {
    spans: Vec<Range<usize>>,
    widths: Vec<f32>,
    /// Text is left after the last line.
    cut: bool,
}

impl Lines {
    fn shown(&self, max: usize) -> usize {
        self.spans.len().clamp(1, max)
    }

    fn truncated(&self, max: usize) -> bool {
        self.cut || self.spans.len() > max
    }

    fn width(&self, max: usize, room: f32) -> f32 {
        if self.truncated(max) {
            return room;
        }
        let n = self.spans.len().min(max);
        self.widths[..n]
            .iter()
            .copied()
            .fold(0.0, f32::max)
            .min(room)
    }
}

/// Break `name` into at most `max` lines no wider than `room`, after a
/// space, dash or underscore or before a dot where one is near; long
/// words break anywhere.
fn break_name(name: &str, room: f32, max: usize, measure: &mut dyn FnMut(&str) -> f32) -> Lines {
    let mut out = Lines::default();
    let mut start = 0;
    while out.spans.len() < max {
        start += name[start..].len() - name[start..].trim_start().len();
        if start >= name.len() {
            break;
        }
        let rest = &name[start..];
        let whole = measure(rest);
        if whole <= room {
            out.spans.push(start..name.len());
            out.widths.push(whole);
            start = name.len();
            break;
        }
        let ends: Vec<usize> = rest.char_indices().map(|(i, c)| i + c.len_utf8()).collect();
        // The longest prefix that fits, but at least one character.
        let (mut lo, mut hi) = (0, ends.len() - 1);
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if measure(&rest[..ends[mid]]) <= room {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        let soft = ends[..=lo].iter().rev().copied().find(|&e| {
            let before = rest[..e].chars().next_back();
            let after = rest[e..].chars().next();
            matches!(before, Some(' ' | '-' | '_')) || after == Some('.')
        });
        let end = soft
            .filter(|&e| !rest[..e].trim().is_empty())
            .unwrap_or(ends[lo]);
        let line = rest[..end].trim_end();
        out.spans.push(start..start + line.len());
        out.widths.push(measure(line));
        start += end;
    }
    out.cut = start < name.len();
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeaderPart {
    Section(usize),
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

/// A button held down over the items.
#[derive(Debug, Clone, PartialEq)]
struct Press {
    pos: Point,
    item: usize,
    /// What a click does on release, when the button did not move. An entry
    /// that was selected already only changes then, so a drag can take the
    /// whole selection along.
    on_click: OnClick,
    drag: PressDrag,
    dragged: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OnClick {
    Nothing,
    SelectOnly,
    Toggle,
}

/// What moving the pointer with the button held does.
#[derive(Debug, Clone, PartialEq)]
enum PressDrag {
    /// Take the selected files along.
    Files,
    /// Draw a rubber band from this content position, keeping `base`.
    Band {
        start: Point,
        base: Option<Vec<bool>>,
    },
}

/// A rubber band drawn from empty space, in content coordinates so it
/// stays put while the view scrolls under it.
#[derive(Debug, Clone, PartialEq)]
struct Band {
    start: Point,
    end: Point,
    /// Selection before the band, kept with Ctrl.
    base: Option<Vec<bool>>,
}

impl Band {
    fn rect(&self) -> Rect {
        let (x0, x1) = (self.start.x.min(self.end.x), self.start.x.max(self.end.x));
        let (y0, y1) = (self.start.y.min(self.end.y), self.start.y.max(self.end.y));
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }
}

pub struct FileView {
    model: DirModel,
    deps: ViewDeps,
    dir: Option<PathBuf>,
    trash: bool,
    mode: ViewMode,
    icon_size: f32,
    columns: [f32; COLUMN_COUNT],
    placeholder: String,
    scroller: Scroller,
    rect: Rect,
    header: Rect,
    row_h: f32,
    line_h: f32,
    icon_small: f32,
    grid_cols: usize,
    cell: Size,
    names: HashMap<Box<str>, Lines>,
    /// The name of the current entry broken over more lines.
    expanded: Option<(Box<str>, Lines)>,
    hover: Option<usize>,
    header_hover: Option<HeaderPart>,
    header_press: Option<HeaderPress>,
    press: Option<Press>,
    band: Option<Band>,
    drag_over: Option<DragPayload>,
    drop_target: Option<Option<usize>>,
    drop_mods: Modifiers,
    find: String,
    find_at: Option<Instant>,
    rename: Option<Rename>,
    renamed: Option<(OsString, String)>,
    cut: HashSet<OsString>,
}

impl FileView {
    pub fn new(model: DirModel, deps: ViewDeps) -> Self {
        Self {
            model,
            deps,
            dir: None,
            trash: false,
            mode: ViewMode::Details,
            icon_size: 64.0,
            columns: crate::state::COLUMNS,
            placeholder: String::new(),
            scroller: Scroller::new(ScrollPolicy::Auto, ScrollPolicy::Auto),
            rect: Rect::ZERO,
            header: Rect::ZERO,
            row_h: 24.0,
            line_h: 16.0,
            icon_small: 16.0,
            grid_cols: 1,
            cell: Size::new(96.0, 96.0),
            names: HashMap::new(),
            expanded: None,
            hover: None,
            header_hover: None,
            header_press: None,
            press: None,
            band: None,
            drag_over: None,
            drop_target: None,
            drop_mods: Modifiers::NONE,
            find: String::new(),
            find_at: None,
            rename: None,
            renamed: None,
            cut: HashSet::new(),
        }
    }

    pub fn model(&self) -> &DirModel {
        &self.model
    }

    /// Change the entries; call [`FileView::refresh`] afterwards.
    pub fn model_mut(&mut self) -> &mut DirModel {
        &mut self.model
    }

    /// Show what changed in the model.
    pub fn refresh(&mut self, cx: &mut Cx<'_>) {
        let len = self.model.len();
        self.hover = self.hover.filter(|&h| h < len);
        if let Some(r) = &mut self.rename {
            match self.model.find(&r.name) {
                Some(p) => r.pos = p,
                None => self.rename = None,
            }
        }
        if self.press.as_ref().is_some_and(|p| p.item >= len) {
            self.press = None;
        }
        cx.request_layout();
        cx.request_paint();
    }

    /// The folder whose entries are shown, for their paths; `None` with
    /// entries that carry their own paths.
    pub fn set_dir(&mut self, cx: &mut Cx<'_>, dir: Option<PathBuf>, trash: bool) {
        self.dir = dir;
        self.trash = trash;
        self.rename = None;
        self.band = None;
        self.press = None;
        self.hover = None;
        self.cut.clear();
        self.scroller.scroll_to(cx, Point::new(0.0, 0.0), false);
        cx.request_layout();
        cx.request_paint();
    }

    fn listing(&self) -> Listing {
        match (self.trash, &self.dir) {
            (true, _) => Listing::Trash,
            (false, Some(_)) => Listing::Folder,
            (false, None) => Listing::Search,
        }
    }

    pub fn dir(&self) -> Option<&PathBuf> {
        self.dir.as_ref()
    }

    pub fn set_placeholder(&mut self, cx: &mut Cx<'_>, text: &str) {
        if self.placeholder != text {
            self.placeholder = text.to_owned();
            cx.request_paint();
        }
    }

    pub fn mode(&self) -> ViewMode {
        self.mode
    }

    pub fn set_mode(&mut self, cx: &mut Cx<'_>, mode: ViewMode) {
        if self.mode != mode {
            self.mode = mode;
            self.rename = None;
            self.band = None;
            self.hover = None;
            cx.request_layout();
            cx.request_paint();
        }
    }

    pub fn icon_size(&self) -> u32 {
        self.icon_size as u32
    }

    pub fn set_icon_size(&mut self, cx: &mut Cx<'_>, px: u32) {
        let px = px as f32;
        if self.icon_size != px {
            self.icon_size = px;
            self.names.clear();
            self.expanded = None;
            cx.request_layout();
            cx.request_paint();
        }
    }

    pub fn columns(&self) -> [f32; COLUMN_COUNT] {
        self.columns
    }

    pub fn set_columns(&mut self, cx: &mut Cx<'_>, widths: &[f32]) {
        for (c, w) in self.columns.iter_mut().zip(widths) {
            *c = w.max(COLUMN_MIN);
        }
        cx.request_layout();
    }

    /// Names of entries that were cut, drawn faded until pasted.
    pub fn set_cut(&mut self, cx: &mut Cx<'_>, names: HashSet<OsString>) {
        if self.cut != names {
            self.cut = names;
            cx.request_paint();
        }
    }

    /// Modifiers held when the last drop arrived.
    pub fn drop_mods(&self) -> Modifiers {
        self.drop_mods
    }

    pub fn scroll(&self) -> f32 {
        self.scroller.target().y
    }

    pub fn set_scroll(&mut self, cx: &mut Cx<'_>, y: f32) {
        self.scroller.scroll_to(cx, Point::new(0.0, y), false);
        cx.request_paint();
    }

    /// Scroll so that the entry at `pos` shows.
    pub fn reveal(&mut self, cx: &mut Cx<'_>, pos: usize) {
        let r = self.item_box(pos);
        self.scroller.ensure_visible(cx, r, false);
        cx.request_paint();
    }

    /// Edit the name of the entry at `pos` in place.
    pub fn start_rename(&mut self, cx: &mut Cx<'_>, pos: usize) {
        let Some(e) = self.model.get(pos) else {
            return;
        };
        self.rename = Some(Rename::new(pos, e));
        self.reveal(cx, pos);
        cx.request_paint();
    }

    pub fn renaming(&self) -> bool {
        self.rename.is_some()
    }

    /// The name edited last and its new text, once.
    pub fn take_renamed(&mut self) -> Option<(OsString, String)> {
        self.renamed.take()
    }

    /// Where an entry is in window coordinates, as far as known.
    pub fn item_rect(&self, pos: usize) -> Rect {
        let view = self.scroller.view();
        let off = self.scroller.target();
        self.item_box(pos).translate(view.x - off.x, view.y - off.y)
    }

    // --- geometry ----------------------------------------------------------

    /// The whole room of an item in content coordinates.
    fn item_box(&self, pos: usize) -> Rect {
        match self.mode {
            ViewMode::Details => {
                Rect::new(0.0, pos as f32 * self.row_h, self.rows_width(), self.row_h)
            }
            ViewMode::Icons => self.cell_rect(pos),
        }
    }

    fn columns_total(&self) -> f32 {
        self.columns.iter().sum()
    }

    /// The part of the view the rows are seen in: all but the strip at the
    /// right, which stays in place however far the columns are scrolled.
    fn rows_view(&self) -> Rect {
        let view = self.scroller.view();
        Rect::new(view.x, view.y, (view.w - GUTTER).max(0.0), view.h)
    }

    /// Width of the rows, which end before the free strip at the right.
    fn rows_width(&self) -> f32 {
        self.columns_total().max(self.rows_view().w)
    }

    /// Whether a window position lies on the icon or the name of an entry,
    /// the parts of it that can be dragged. In the icon view an entry is
    /// nothing else.
    fn on_name(&self, cx: &mut Cx<'_>, item: usize, pos: Point, off: Point) -> bool {
        if self.mode == ViewMode::Icons {
            return true;
        }
        let Some(e) = self.model.get(item) else {
            return false;
        };
        let font = cx.theme().fonts.ui;
        let (x, w) = self.spans(off.x)[0];
        let name = x + 2.0 * ICON_PAD + self.icon_small + cx.text_width(&e.name, font);
        pos.x >= x && pos.x <= (name + ICON_PAD).min(x + w)
    }

    /// Left edges and widths of the columns in window coordinates; the
    /// last one takes what room is left.
    fn spans(&self, off_x: f32) -> [(f32, f32); COLUMN_COUNT] {
        let view = self.scroller.view();
        let mut out = [(0.0, 0.0); COLUMN_COUNT];
        let mut x = view.x - off_x;
        let rest = self.rows_width() - self.columns_total();
        for (i, w) in self.columns.iter().enumerate() {
            let mut w = *w;
            if i + 1 == COLUMN_COUNT {
                w += rest;
            }
            out[i] = (x, w);
            x += w;
        }
        out
    }

    fn header_part(&self, pos: Point, off_x: f32) -> Option<HeaderPart> {
        if self.mode != ViewMode::Details || !self.header.contains(pos) {
            return None;
        }
        let spans = self.spans(off_x);
        for (i, &(x, w)) in spans.iter().enumerate() {
            if (pos.x - (x + w)).abs() <= RESIZE_GRAB && i + 1 < COLUMN_COUNT {
                return Some(HeaderPart::Edge(i));
            }
        }
        spans
            .iter()
            .position(|&(x, w)| pos.x >= x && pos.x < x + w)
            .map(HeaderPart::Section)
    }

    fn cell_rect(&self, pos: usize) -> Rect {
        let cols = self.grid_cols.max(1);
        let (c, r) = (pos % cols, pos / cols);
        Rect::new(
            PAD + c as f32 * self.cell.w,
            PAD + r as f32 * self.cell.h,
            self.cell.w,
            self.cell.h,
        )
    }

    fn icon_rect(&self, cell: Rect) -> Rect {
        let s = self.icon_size;
        Rect::new(
            cell.x + ((cell.w - s) / 2.0).round(),
            cell.y + ICON_GAP,
            s,
            s,
        )
    }

    fn text_room(&self) -> f32 {
        (self.cell.w - 3.0 * PLATE_PAD).max(PLATE_PAD)
    }

    fn plate_rect(&self, cell: Rect, lines: usize, text_w: f32) -> Rect {
        let w = text_w.ceil() + 2.0 * PLATE_PAD;
        Rect::new(
            cell.x + ((cell.w - w) / 2.0).round(),
            cell.y + ICON_GAP + self.icon_size + ICON_GAP,
            w,
            lines as f32 * self.line_h + 2.0 * PLATE_PAD_Y,
        )
    }

    fn name_rect(&self, pos: usize, cell: Rect) -> Rect {
        let room = self.text_room();
        let lines = self.model.get(pos).and_then(|e| self.names.get(&e.name));
        match lines {
            Some(l) => self.plate_rect(cell, l.shown(NAME_LINES), l.width(NAME_LINES, room)),
            None => self.plate_rect(cell, NAME_LINES, room),
        }
    }

    fn to_content(&self, pos: Point, off: Point) -> Point {
        let view = self.scroller.view();
        Point::new(pos.x - view.x + off.x, pos.y - view.y + off.y)
    }

    /// The entry under a window position. In the icon view only the icon
    /// and the name count, so the space between starts a rubber band; rows
    /// leave a strip free at the right.
    fn item_at(&self, pos: Point, off: Point) -> Option<usize> {
        if !self.scroller.view().contains(pos) {
            return None;
        }
        let c = self.to_content(pos, off);
        let len = self.model.len();
        match self.mode {
            ViewMode::Details => {
                let row = (c.y / self.row_h).floor();
                let hit = row >= 0.0 && self.rows_view().contains(pos);
                (hit && (row as usize) < len).then_some(row as usize)
            }
            ViewMode::Icons => {
                let col = ((c.x - PAD) / self.cell.w).floor();
                let row = ((c.y - PAD) / self.cell.h).floor();
                if col < 0.0 || row < 0.0 || col as usize >= self.grid_cols {
                    return None;
                }
                let i = row as usize * self.grid_cols + col as usize;
                let cell = self.cell_rect(i);
                let hit = self.icon_rect(cell).inflate(2.0).contains(c)
                    || self.name_rect(i, cell).contains(c);
                (i < len && hit).then_some(i)
            }
        }
    }

    /// Entries touched by a rectangle in content coordinates.
    fn items_in(&self, r: Rect) -> Vec<usize> {
        let len = self.model.len();
        if len == 0 {
            return Vec::new();
        }
        match self.mode {
            ViewMode::Details => {
                if r.x >= self.scroller.target().x + self.rows_view().w {
                    return Vec::new();
                }
                let first = (r.y / self.row_h).floor().max(0.0) as usize;
                let last = ((r.bottom() / self.row_h).ceil().max(0.0) as usize).min(len);
                (first..last).collect()
            }
            ViewMode::Icons => {
                let cols = self.grid_cols.max(1);
                let first_row = ((r.y - PAD) / self.cell.h).floor().max(0.0) as usize;
                let last_row = ((r.bottom() - PAD) / self.cell.h).floor().max(0.0) as usize;
                let mut out = Vec::new();
                for row in first_row..=last_row {
                    for col in 0..cols {
                        let i = row * cols + col;
                        if i >= len {
                            return out;
                        }
                        let cell = self.cell_rect(i);
                        if self.icon_rect(cell).intersects(&r)
                            || self.name_rect(i, cell).intersects(&r)
                        {
                            out.push(i);
                        }
                    }
                }
                out
            }
        }
    }

    /// Entries with a part on screen.
    fn visible(&self, off: Point) -> Range<usize> {
        let view = self.scroller.view();
        let len = self.model.len();
        match self.mode {
            ViewMode::Details => {
                let first = (off.y / self.row_h).floor().max(0.0) as usize;
                let end = ((off.y + view.h) / self.row_h).ceil().max(0.0) as usize;
                first.min(len)..end.min(len)
            }
            ViewMode::Icons => {
                let cols = self.grid_cols.max(1);
                let first = ((off.y - PAD) / self.cell.h).floor().max(0.0) as usize;
                let end = ((off.y + view.h - PAD) / self.cell.h).ceil().max(0.0) as usize + 1;
                (first * cols).min(len)..(end * cols).min(len)
            }
        }
    }

    fn page(&self) -> usize {
        let view = self.scroller.view();
        match self.mode {
            ViewMode::Details => ((view.h / self.row_h).floor() as usize)
                .saturating_sub(1)
                .max(1),
            ViewMode::Icons => {
                ((view.h / self.cell.h).floor() as usize).max(1) * self.grid_cols.max(1)
            }
        }
    }

    /// The visible part of an item, to repaint just it.
    fn item_area(&self, pos: usize) -> Rect {
        let mut r = self.item_rect(pos);
        if self.mode == ViewMode::Icons {
            // The current name may hang over the cells below.
            r.h += EXPANDED_LINES as f32 * self.line_h;
        }
        r.inflate(2.0).intersect(&self.scroller.view())
    }

    fn path_of(&self, e: &Entry) -> Option<PathBuf> {
        match (&e.path, &self.dir) {
            (Some(p), _) => Some(p.to_path_buf()),
            (None, Some(d)) => Some(e.path_in(d)),
            (None, None) => None,
        }
    }

    // --- input ---------------------------------------------------------------

    fn report(&mut self, cx: &mut Cx<'_>) {
        cx.emit(ActionKind::Selected(self.model.current()));
        cx.request_paint();
    }

    /// Move the current entry to `pos` the way a key with `mods` does.
    fn navigate(&mut self, cx: &mut Cx<'_>, pos: usize, mods: Modifiers) {
        if mods.shift {
            self.model.extend_to(pos, mods.ctrl);
        } else if mods.ctrl {
            self.model.set_current(Some(pos));
        } else {
            self.model.select_only(pos);
        }
        self.reveal(cx, pos);
        self.report(cx);
    }

    fn sort_by(&mut self, cx: &mut Cx<'_>, column: usize) {
        let spec = self.model.sort();
        let key = column_key(column);
        let descending = if spec.key == key {
            !spec.descending
        } else {
            false
        };
        self.model.set_sort(SortSpec {
            key,
            descending,
            ..spec
        });
        self.names.clear();
        self.expanded = None;
        cx.emit(ActionKind::Sorted {
            column,
            ascending: !descending,
        });
        if let Some(c) = self.model.current() {
            self.reveal(cx, c);
        }
        cx.request_paint();
    }

    fn press_header(&mut self, cx: &mut Cx<'_>, part: HeaderPart, pos: Point) -> Response {
        let off = self.scroller.offset(cx.now());
        self.header_press = Some(match part {
            HeaderPart::Section(column) => HeaderPress::Section {
                column,
                inside: true,
            },
            HeaderPart::Edge(column) => {
                let (x, w) = self.spans(off.x)[column];
                HeaderPress::Resize {
                    column,
                    grab: pos.x - (x + w),
                    start: x,
                }
            }
        });
        cx.request_paint_rect(self.header);
        Response::Capture
    }

    fn press_items(
        &mut self,
        cx: &mut Cx<'_>,
        pos: Point,
        clicks: u32,
        mods: Modifiers,
    ) -> Response {
        let off = self.scroller.offset(cx.now());
        let Some(item) = self.item_at(pos, off) else {
            if self.scroller.view().contains(pos) {
                let base = mods.ctrl.then(|| self.model.selection_snapshot());
                if !mods.ctrl && !mods.shift {
                    self.model.clear_selection();
                    self.report(cx);
                }
                let start = self.to_content(pos, off);
                self.band = Some(Band {
                    start,
                    end: start,
                    base,
                });
            }
            return Response::Capture;
        };
        let was_selected = self.model.is_selected(item);
        let base = mods.ctrl.then(|| self.model.selection_snapshot());
        let mut on_click = OnClick::Nothing;
        if mods.shift {
            self.model.extend_to(item, mods.ctrl);
        } else if was_selected {
            on_click = if mods.ctrl {
                OnClick::Toggle
            } else {
                OnClick::SelectOnly
            };
            self.model.set_current(Some(item));
        } else if mods.ctrl {
            self.model.toggle(item);
        } else {
            self.model.select_only(item);
        }
        self.report(cx);
        if clicks == 2 && !mods.ctrl && !mods.shift {
            self.press = None;
            cx.emit(ActionKind::Activated(item));
            return Response::Handled;
        }
        // What is selected can be dragged anywhere. Of other entries only the
        // icon and the name; the rest of the row draws a band, and with Ctrl,
        // which collects entries, all of it does.
        let files = was_selected || (!mods.ctrl && self.on_name(cx, item, pos, off));
        self.press = Some(Press {
            pos,
            item,
            on_click,
            drag: if files {
                PressDrag::Files
            } else {
                PressDrag::Band {
                    start: self.to_content(pos, off),
                    base,
                }
            },
            dragged: false,
        });
        Response::Capture
    }

    fn start_drag(&mut self, cx: &mut Cx<'_>) {
        if self.trash {
            return;
        }
        let entries = self.model.selected_entries();
        let paths: Vec<PathBuf> = entries.iter().filter_map(|e| self.path_of(e)).collect();
        if paths.is_empty() {
            return;
        }
        let label = match entries.as_slice() {
            [one] => one.name.to_string(),
            many => format::objects(many.len()),
        };
        let icon = entries.first().map(|e| {
            let mut icons = self.deps.icons.borrow_mut();
            let res = cx.resources();
            icons
                .for_entry(e, self.dir.as_deref(), &mut |n| res.icons.contains(n))
                .to_string()
        });
        cx.start_drag(DragPayload {
            mime: "text/uri-list".to_owned(),
            data: encode_uri_list(&paths),
            label,
            icon,
        });
    }

    fn pointer_move(&mut self, cx: &mut Cx<'_>, pos: Point) -> Response {
        let off = self.scroller.offset(cx.now());
        if let Some(press) = self.header_press {
            match press {
                HeaderPress::Section { column, inside } => {
                    let now_inside =
                        self.header_part(pos, off.x) == Some(HeaderPart::Section(column));
                    if now_inside != inside {
                        self.header_press = Some(HeaderPress::Section {
                            column,
                            inside: now_inside,
                        });
                        cx.request_paint_rect(self.header);
                    }
                }
                HeaderPress::Resize {
                    column,
                    grab,
                    start,
                } => {
                    let w = (pos.x - grab - start).max(COLUMN_MIN);
                    if (w - self.columns[column]).abs() >= 0.5 {
                        self.columns[column] = w.round();
                        cx.request_layout();
                        cx.request_paint();
                    }
                }
            }
            return Response::Handled;
        }
        let threshold = cx.theme().metrics.drag_threshold;
        let moved = self.press.as_ref().is_some_and(|p| {
            let (dx, dy) = (pos.x - p.pos.x, pos.y - p.pos.y);
            !p.dragged && dx * dx + dy * dy > threshold * threshold
        });
        if moved {
            match self.press.as_mut().map(|p| (&p.drag, &mut p.dragged)) {
                Some((PressDrag::Files, dragged)) => {
                    *dragged = true;
                    self.start_drag(cx);
                }
                Some((PressDrag::Band { start, base }, _)) => {
                    self.band = Some(Band {
                        start: *start,
                        end: *start,
                        base: base.clone(),
                    });
                    self.press = None;
                }
                None => {}
            }
        }
        if let Some(band) = &mut self.band {
            let view = self.scroller.view();
            band.end = Point::new(pos.x - view.x + off.x, pos.y - view.y + off.y);
            let r = band.rect();
            let base = band.base.clone();
            let hits = self.items_in(r);
            self.model.set_selection(&hits, base.as_deref());
            if let Some(&last) = hits.last() {
                self.model.set_current(Some(last));
            }
            // Past an edge, the view follows the band.
            let step = self.row_h;
            if pos.y > view.bottom() {
                self.scroller.scroll_by(cx, Point::new(0.0, step), false);
            } else if pos.y < view.y {
                self.scroller.scroll_by(cx, Point::new(0.0, -step), false);
            }
            self.report(cx);
            return Response::Handled;
        }
        if self.press.is_some() {
            return Response::Handled;
        }
        let header = self.header_part(pos, off.x);
        if header != self.header_hover {
            self.header_hover = header;
            cx.request_paint_rect(self.header);
        }
        let hover = self.item_at(pos, off);
        if hover != self.hover {
            if let Some(h) = self.hover {
                cx.request_paint_rect(self.item_area(h));
            }
            if let Some(h) = hover {
                cx.request_paint_rect(self.item_area(h));
            }
            self.hover = hover;
        }
        Response::Handled
    }

    fn release(&mut self, cx: &mut Cx<'_>) -> Response {
        if let Some(press) = self.header_press.take() {
            if let HeaderPress::Section {
                column,
                inside: true,
            } = press
            {
                self.sort_by(cx, column);
            }
            cx.request_paint_rect(self.header);
            return Response::Handled;
        }
        if self.band.take().is_some() {
            cx.request_paint();
        }
        if let Some(p) = self.press.take() {
            if !p.dragged && p.on_click != OnClick::Nothing {
                match p.on_click {
                    OnClick::Toggle => self.model.toggle(p.item),
                    _ => self.model.select_only(p.item),
                }
                self.report(cx);
            }
        }
        Response::Handled
    }

    fn context_click(&mut self, cx: &mut Cx<'_>, pos: Point) -> Response {
        let off = self.scroller.offset(cx.now());
        if !self.scroller.view().contains(pos) {
            return Response::Handled;
        }
        let item = self.item_at(pos, off);
        match item {
            Some(i) if !self.model.is_selected(i) => self.model.select_only(i),
            Some(i) => self.model.set_current(Some(i)),
            None => self.model.clear_selection(),
        }
        self.report(cx);
        cx.emit(ActionKind::ContextMenu { pos, row: item });
        Response::Handled
    }

    fn middle_click(&mut self, cx: &mut Cx<'_>, pos: Point) -> Response {
        let off = self.scroller.offset(cx.now());
        if let Some(i) = self.item_at(pos, off) {
            if self.model.get(i).is_some_and(|e| e.dir_like) {
                if !self.model.is_selected(i) {
                    self.model.select_only(i);
                    self.report(cx);
                }
                cx.emit(ActionKind::Menu("open-in-tab".to_owned()));
            }
        }
        Response::Handled
    }

    /// The entry a key moves to from `cur`.
    fn target(&self, key: Keysym, cur: Option<usize>) -> Option<usize> {
        const MOVES: [Keysym; 8] = [
            Keysym::UP,
            Keysym::DOWN,
            Keysym::LEFT,
            Keysym::RIGHT,
            Keysym::PAGE_UP,
            Keysym::PAGE_DOWN,
            Keysym::HOME,
            Keysym::END,
        ];
        let len = self.model.len();
        if len == 0 || !MOVES.contains(&key) {
            return None;
        }
        let last = len - 1;
        let Some(cur) = cur else {
            return Some(if key == Keysym::END { last } else { 0 });
        };
        let cols = match self.mode {
            ViewMode::Details => 1,
            ViewMode::Icons => self.grid_cols.max(1),
        };
        let icons = self.mode == ViewMode::Icons;
        Some(match key {
            Keysym::UP => cur.saturating_sub(cols),
            Keysym::DOWN => {
                if cur + cols <= last {
                    cur + cols
                } else {
                    cur
                }
            }
            Keysym::LEFT if icons => cur.saturating_sub(1),
            Keysym::RIGHT if icons => (cur + 1).min(last),
            Keysym::PAGE_UP => cur.saturating_sub(self.page()),
            Keysym::PAGE_DOWN => (cur + self.page()).min(last),
            Keysym::HOME => 0,
            Keysym::END => last,
            _ => return None,
        })
    }

    fn key(&mut self, cx: &mut Cx<'_>, k: &KeyEvent) -> Response {
        if self.rename.is_some() {
            return self.rename_key(cx, k);
        }
        let cur = self.model.current();
        if k.keysym == Keysym::MENU || (k.keysym == Keysym::F10 && k.mods.shift) {
            let view = self.scroller.view();
            let pos = match cur {
                Some(c) => {
                    let r = self.item_rect(c);
                    Point::new(
                        (r.x + 2.0 * CELL_PAD).clamp(view.x, view.right()),
                        r.bottom().clamp(view.y, view.bottom()),
                    )
                }
                None => Point::new(view.x + CELL_PAD, view.y + CELL_PAD),
            };
            cx.emit(ActionKind::ContextMenu { pos, row: cur });
            return Response::Handled;
        }
        if k.keysym.is_enter() && !k.mods.ctrl && !k.mods.alt {
            if let Some(c) = cur {
                cx.emit(ActionKind::Activated(c));
                return Response::Handled;
            }
            return Response::Ignored;
        }
        if k.keysym == Keysym::SPACE && k.mods.ctrl {
            if let Some(c) = cur {
                self.model.toggle(c);
                self.report(cx);
            }
            return Response::Handled;
        }
        if k.mods.alt {
            return Response::Ignored;
        }
        if let Some(t) = self.target(k.keysym, cur) {
            self.navigate(cx, t, k.mods);
            return Response::Handled;
        }
        if k.mods.ctrl || k.mods.logo {
            return Response::Ignored;
        }
        let Some(text) = k
            .text
            .as_deref()
            .filter(|t| t.chars().all(|c| !c.is_control()))
        else {
            return Response::Ignored;
        };
        if text.is_empty() || (text == " " && self.find.is_empty()) {
            return Response::Ignored;
        }
        self.type_ahead(cx, text);
        Response::Handled
    }

    /// Jump to the next name starting with what was typed recently.
    fn type_ahead(&mut self, cx: &mut Cx<'_>, text: &str) {
        let now = cx.now();
        let fresh = self
            .find_at
            .is_none_or(|t| now.duration_since(t) > FIND_RESET);
        if fresh {
            self.find.clear();
        }
        self.find_at = Some(now);
        let cur = self.model.current().unwrap_or(0);
        // Typing the same letter again cycles through the names starting
        // with it; more letters refine the search from the current entry.
        let repeat =
            !fresh && self.find.chars().all(|c| text.starts_with(c)) && text.chars().count() == 1;
        self.find.push_str(text);
        let (prefix, from) = if repeat {
            (text.to_owned(), cur + 1)
        } else {
            (self.find.clone(), cur)
        };
        let from = if self.model.is_empty() {
            0
        } else {
            from % self.model.len()
        };
        if let Some(p) = self.model.find_prefix(&prefix, from) {
            self.model.select_only(p);
            self.reveal(cx, p);
            self.report(cx);
        }
    }

    fn drop_target(&self, pos: Point, off: Point) -> Option<usize> {
        let i = self.item_at(pos, off)?;
        let e = self.model.get(i)?;
        let own = cx_dragging_own(self.press.as_ref());
        (e.dir_like && !(own && self.model.is_selected(i))).then_some(i)
    }
}

/// Whether a drag in progress started in this view.
fn cx_dragging_own(press: Option<&Press>) -> bool {
    press.is_some_and(|p| p.dragged)
}

impl Widget for FileView {
    fn speech(&self) -> Option<Speech> {
        let entry = self.model.current().and_then(|i| self.model.get(i));
        let state = match entry {
            Some(e) if e.dir_like => format!("{}, {}", e.name, tr("Ordner")),
            Some(e) => e.name.to_string(),
            None if self.model.is_empty() => self.placeholder.clone(),
            None => String::new(),
        };
        Some(Speech::new("", tr("Dateien"), state))
    }

    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let m = &cx.theme().metrics;
        let w = self.columns_total() + GUTTER + m.scrollbar + 2.0;
        let h = 9.0 * m.row_height + 2.0;
        Size::new(w.min(avail.w), h.min(avail.h))
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        let theme = cx.theme();
        self.row_h = theme.metrics.row_height;
        self.icon_small = theme.metrics.icon_small;
        let line_h = theme.fonts.ui.line_height();
        if line_h != self.line_h {
            self.line_h = line_h;
            self.names.clear();
            self.expanded = None;
        }
        self.rect = rect;
        let inner = rect.inflate(-1.0);
        let len = self.model.len();
        match self.mode {
            ViewMode::Details => {
                let hh = self.row_h.min(inner.h.max(0.0));
                self.header = Rect::new(inner.x, inner.y, inner.w, hh);
                let body = Rect::new(inner.x, inner.y + hh, inner.w, (inner.h - hh).max(0.0));
                // One free row at the end, so there is room to click below
                // the last entry of a full folder too.
                let content =
                    Size::new(self.columns_total() + GUTTER, (len + 1) as f32 * self.row_h);
                self.scroller.set_geometry(cx, body, content);
            }
            ViewMode::Icons => {
                self.header = Rect::new(inner.x, inner.y, inner.w, 0.0);
                let icon = self.icon_size;
                let min_w = (icon + 48.0).max(96.0);
                let h = ICON_GAP
                    + icon
                    + ICON_GAP
                    + NAME_LINES as f32 * line_h
                    + 2.0 * PLATE_PAD_Y
                    + 2.0 * ICON_GAP;
                let cell_h = (h / 4.0).ceil() * 4.0;
                let fit = |w: f32| {
                    let room = (w - 2.0 * PAD).max(min_w);
                    let cols = ((room / min_w).floor() as usize).max(1);
                    (cols, (room / cols as f32).floor())
                };
                let content =
                    |cols: usize| Size::new(0.0, 2.0 * PAD + len.div_ceil(cols) as f32 * cell_h);
                let (mut cols, mut cell_w) = fit(inner.w);
                let view = self.scroller.set_geometry(cx, inner, content(cols));
                if view.w < inner.w {
                    (cols, cell_w) = fit(view.w);
                    self.scroller.set_geometry(cx, inner, content(cols));
                }
                if cell_w != self.cell.w {
                    self.names.clear();
                    self.expanded = None;
                }
                self.grid_cols = cols;
                self.cell = Size::new(cell_w, cell_h);
            }
        }
        if self.names.len() > NAME_CACHE {
            self.names.clear();
            self.expanded = None;
        }
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        self.paint_view(p, cx);
    }

    fn paint_over(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        self.paint_overlay(p, cx);
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        if let WidgetEvent::Scroll { delta, .. } = &event {
            if cx.mods().ctrl {
                let y = match *delta {
                    orbit_kit::event::ScrollDelta::Lines { y, .. }
                    | orbit_kit::event::ScrollDelta::Pixels { y, .. } => y,
                };
                if y != 0.0 {
                    let cmd = if y < 0.0 { "zoom-in" } else { "zoom-out" };
                    cx.emit(ActionKind::Menu(cmd.to_owned()));
                }
                return Response::Handled;
            }
        }
        if self.rename.is_some() {
            if let Some(r) = self.rename_pointer(cx, &event) {
                return r;
            }
        }
        if self.press.is_none() && self.band.is_none() && self.header_press.is_none() {
            if let Some(r) = self.scroller.event(cx, &event) {
                return r;
            }
        }
        match event {
            WidgetEvent::PointerMove(pos) => self.pointer_move(cx, pos),
            WidgetEvent::PointerLeave => {
                if let Some(h) = self.hover.take() {
                    cx.request_paint_rect(self.item_area(h));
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
                self.press_items(cx, pos, clicks, mods)
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Right,
                ..
            } => self.context_click(cx, pos),
            WidgetEvent::Press {
                pos,
                button: MouseButton::Middle,
                ..
            } => self.middle_click(cx, pos),
            WidgetEvent::Release {
                button: MouseButton::Left,
                ..
            } => self.release(cx),
            WidgetEvent::Key(k) if k.pressed => self.key(cx, &k),
            WidgetEvent::Ime(ime) => self.rename_ime(cx, ime),
            WidgetEvent::FocusIn(_) => {
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::FocusOut => {
                self.commit_rename(cx);
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::DragEnter(payload) => {
                self.drag_over = Some(payload);
                self.drop_target = Some(None);
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::DragMove(pos) => {
                let off = self.scroller.offset(cx.now());
                let target = self.drop_target(pos, off);
                let shown = if target.is_none() && cx_dragging_own(self.press.as_ref()) {
                    None
                } else {
                    Some(target)
                };
                if self.drop_target != shown {
                    self.drop_target = shown;
                    cx.request_paint();
                }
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
                self.drop_target = None;
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::Drop { payload, pos } => {
                let off = self.scroller.offset(cx.now());
                let target = self.drop_target(pos, off);
                let own = cx_dragging_own(self.press.as_ref());
                self.drag_over = None;
                self.drop_target = None;
                self.drop_mods = cx.mods();
                if target.is_some() || !own {
                    cx.emit(ActionKind::Dropped(payload, target));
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
        payload.mime == "text/uri-list" && !self.trash
    }

    fn cursor(&self, pos: Point) -> CursorShape {
        if let Some(r) = &self.rename {
            if self.rename_rect(r).contains(pos) {
                return CursorShape::Text;
            }
        }
        let resizing = matches!(self.header_press, Some(HeaderPress::Resize { .. }));
        let off_x = self.scroller.target().x;
        if resizing || matches!(self.header_part(pos, off_x), Some(HeaderPart::Edge(_))) {
            CursorShape::ResizeHorizontal
        } else {
            CursorShape::Default
        }
    }

    fn ime_cursor(&self) -> Option<Rect> {
        self.rename.as_ref().map(|r| self.rename_rect(r))
    }
}

#[cfg(test)]
mod tests;
