// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Data behind lists and icon grids, the selection of their items and the
//! pointer and keyboard logic both views share.

use std::any::Any;
use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use crate::event::{KeyEvent, Keysym, Modifiers};
use crate::geom::Point;
use crate::widget::DragPayload;

/// Typed letters within this time extend the type-ahead search.
const TYPEAHEAD_TIMEOUT: Duration = Duration::from_secs(1);

/// Rows of a list view or items of an icon grid.
///
/// Views ask only for the rows they show, so a model may hold any number
/// of rows and compute the texts on demand.
pub trait ListModel: Any {
    fn len(&self) -> usize;

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Text of a cell; icon grids show column 0.
    fn text(&self, row: usize, column: usize) -> Cow<'_, str>;

    /// Icon name shown in front of column 0.
    fn icon(&self, row: usize) -> Option<&str> {
        let _ = row;
        None
    }

    /// Relative emphasis of a numeric cell, from zero to one.
    fn emphasis(&self, _row: usize, _column: usize) -> f32 {
        0.0
    }

    /// Dimmed rows: hidden files, cut items.
    fn dimmed(&self, row: usize) -> bool {
        let _ = row;
        false
    }

    /// Nesting level of a row for a tree in the first column of a list
    /// view (processes under their parents); 0 for flat lists.
    fn depth(&self, row: usize) -> usize {
        let _ = row;
        0
    }

    /// `Some(expanded)` for rows with children: the list view draws an
    /// expander and reports [`crate::ActionKind::Expanded`] when it is
    /// clicked or Left and Right are pressed; the application changes its
    /// rows and calls `refresh`.
    fn expander(&self, row: usize) -> Option<bool> {
        let _ = row;
        None
    }

    /// What dragging these rows carries; `None` makes them not draggable.
    fn drag(&self, rows: &[usize]) -> Option<DragPayload> {
        let _ = rows;
        None
    }

    /// Whether `payload` may be dropped on `row`, or on the view itself for
    /// `None`. A view takes drops only if it accepts them for `None`; a row
    /// that refuses passes the drop on to the view.
    fn accepts_drop(&self, row: Option<usize>, payload: &DragPayload) -> bool {
        let _ = (row, payload);
        false
    }
}

/// One row of a [`VecModel`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VecRow {
    pub cells: Vec<String>,
    pub icon: Option<String>,
    pub dimmed: bool,
}

impl VecRow {
    pub fn new<S: AsRef<str>>(cells: &[S]) -> Self {
        Self {
            cells: cells.iter().map(|c| c.as_ref().to_owned()).collect(),
            icon: None,
            dimmed: false,
        }
    }

    pub fn icon(mut self, name: &str) -> Self {
        self.icon = Some(name.to_owned());
        self
    }

    pub fn dimmed(mut self, dimmed: bool) -> Self {
        self.dimmed = dimmed;
        self
    }
}

/// A model holding its rows in memory.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VecModel {
    rows: Vec<VecRow>,
}

impl VecModel {
    pub fn new(rows: Vec<VecRow>) -> Self {
        Self { rows }
    }

    /// One column of plain strings.
    pub fn from_strings<S: AsRef<str>>(items: &[S]) -> Self {
        Self::new(items.iter().map(|s| VecRow::new(&[s])).collect())
    }

    pub fn rows(&self) -> &[VecRow] {
        &self.rows
    }

    pub fn rows_mut(&mut self) -> &mut Vec<VecRow> {
        &mut self.rows
    }

    /// Sort by a column in natural order, so "Bild 9" comes before
    /// "Bild 10"; equal cells keep their order.
    pub fn sort(&mut self, column: usize, ascending: bool) {
        self.rows.sort_by(|a, b| {
            let a = a.cells.get(column).map_or("", String::as_str);
            let b = b.cells.get(column).map_or("", String::as_str);
            let o = natural_cmp(a, b);
            if ascending {
                o
            } else {
                o.reverse()
            }
        });
    }
}

impl ListModel for VecModel {
    fn len(&self) -> usize {
        self.rows.len()
    }

    fn text(&self, row: usize, column: usize) -> Cow<'_, str> {
        self.rows
            .get(row)
            .and_then(|r| r.cells.get(column))
            .map_or(Cow::Borrowed(""), |s| Cow::Borrowed(s.as_str()))
    }

    fn icon(&self, row: usize) -> Option<&str> {
        self.rows.get(row).and_then(|r| r.icon.as_deref())
    }

    fn dimmed(&self, row: usize) -> bool {
        self.rows.get(row).is_some_and(|r| r.dimmed)
    }
}

/// Compares like people read: case-insensitive, runs of digits by their
/// value. Ties are broken by the plain comparison so the order is total.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut x = a.chars().peekable();
    let mut y = b.chars().peekable();
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let n = take_number(&mut x);
                let m = take_number(&mut y);
                // Without leading zeros a longer run is the larger number.
                let o = n.len().cmp(&m.len()).then_with(|| n.cmp(&m));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(c), Some(d)) => {
                let o = c.to_lowercase().cmp(d.to_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                x.next();
                y.next();
            }
        }
    }
}

/// Consume a run of digits and return it without leading zeros.
fn take_number(it: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
    let mut s = String::new();
    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
        s.push(c);
        it.next();
    }
    let trimmed = s.trim_start_matches('0');
    if trimmed.is_empty() {
        "0".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Selected items, the current item (where the keyboard is) and the
/// anchor that Shift ranges start from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    rows: BTreeSet<usize>,
    current: Option<usize>,
    anchor: Option<usize>,
}

impl Selection {
    pub fn contains(&self, row: usize) -> bool {
        self.rows.contains(&row)
    }

    pub fn rows(&self) -> impl Iterator<Item = usize> + '_ {
        self.rows.iter().copied()
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn current(&self) -> Option<usize> {
        self.current
    }

    /// The item an application acts on: the current one if selected,
    /// otherwise the first selected.
    pub fn primary(&self) -> Option<usize> {
        self.current
            .filter(|c| self.rows.contains(c))
            .or_else(|| self.rows.first().copied())
    }

    pub fn select_only(&mut self, row: usize) {
        self.rows.clear();
        self.rows.insert(row);
        self.current = Some(row);
        self.anchor = Some(row);
    }

    pub fn toggle(&mut self, row: usize) {
        if !self.rows.remove(&row) {
            self.rows.insert(row);
        }
        self.current = Some(row);
        self.anchor = Some(row);
    }

    /// Select from the anchor to `row`; `keep` adds the range to the
    /// selection instead of replacing it (Ctrl+Shift).
    pub fn extend_to(&mut self, row: usize, keep: bool) {
        let anchor = self.anchor.unwrap_or(row);
        if !keep {
            self.rows.clear();
        }
        self.rows.extend(anchor.min(row)..=anchor.max(row));
        self.current = Some(row);
        self.anchor = Some(anchor);
    }

    /// Move the current item without changing the selection (Ctrl+arrows).
    pub fn set_current(&mut self, row: Option<usize>) {
        self.current = row;
        self.anchor = row;
    }

    pub fn select_all(&mut self, len: usize) {
        self.rows = (0..len).collect();
        if len > 0 && self.current.is_none() {
            self.current = Some(0);
            self.anchor = Some(0);
        }
    }

    /// Select exactly `rows`; the current item moves to the first of them.
    pub fn set(&mut self, rows: impl IntoIterator<Item = usize>) {
        self.rows = rows.into_iter().collect();
        self.current = self.rows.first().copied();
        self.anchor = self.current;
    }

    pub fn clear(&mut self) {
        self.rows.clear();
    }

    /// Forget items at or past `len` after the model shrank.
    pub fn clamp(&mut self, len: usize) {
        self.rows.retain(|&r| r < len);
        let fix = |v: Option<usize>| v.map(|v| v.min(len.saturating_sub(1))).filter(|_| len > 0);
        self.current = fix(self.current);
        self.anchor = fix(self.anchor);
    }
}

/// What a press does to the selection once the button is released without
/// dragging. A press on a selected item waits, so several selected items
/// can be dragged together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Deferred {
    Only(usize),
    Toggle(usize),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Pressed {
    origin: Point,
    item: Option<usize>,
    deferred: Option<Deferred>,
    moved: bool,
}

/// What a pointer move with the button held means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PickMove {
    /// Still within the drag threshold, or nothing to do.
    Nothing,
    /// The threshold was crossed on a selected item: drag these items.
    Drag(Vec<usize>),
    /// The threshold was crossed elsewhere, or earlier: the view selects
    /// by sweeping (rows) or with a rubber band (grids).
    Sweep,
}

/// What [`Picker::common_key`] did with a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyOutcome {
    /// Not one of the shared keys.
    Ignored,
    /// Taken without effect, like a letter no item starts with.
    Consumed,
    /// The selection changed in place.
    Changed,
    /// Type-ahead selected this item; the view scrolls to it.
    Moved(usize),
    /// Enter on this item.
    Activate(usize),
}

/// Pointer and keyboard selection logic of list views and icon grids.
#[derive(Debug, Clone, Default)]
pub(crate) struct Picker {
    pub sel: Selection,
    pub multi: bool,
    pressed: Option<Pressed>,
    typed: String,
    typed_at: Option<Instant>,
    /// Items of a drag started here; they are no drop targets.
    pub dragging: Vec<usize>,
    /// Drop feedback: `Some(Some(row))` on a row, `Some(None)` on the view.
    pub drop: Option<Option<usize>>,
}

impl Picker {
    pub fn pressing(&self) -> bool {
        self.pressed.is_some()
    }

    /// Where the button went down.
    pub fn origin(&self) -> Option<Point> {
        self.pressed.map(|p| p.origin)
    }

    /// The item the button went down on.
    pub fn pressed_item(&self) -> Option<usize> {
        self.pressed.and_then(|p| p.item)
    }

    /// Left press on `item`, `None` for empty space. Returns whether the
    /// set of selected items changed.
    pub fn press(&mut self, item: Option<usize>, pos: Point, mods: Modifiers) -> bool {
        let before = self.sel.rows.clone();
        let mut deferred = None;
        match item {
            Some(i) if self.multi && mods.shift => self.sel.extend_to(i, mods.ctrl),
            Some(i) if self.multi && mods.ctrl => {
                if self.sel.contains(i) {
                    deferred = Some(Deferred::Toggle(i));
                    self.sel.set_current(Some(i));
                } else {
                    self.sel.toggle(i);
                }
            }
            Some(i) if self.sel.contains(i) => {
                deferred = Some(Deferred::Only(i));
                self.sel.set_current(Some(i));
            }
            Some(i) => self.sel.select_only(i),
            None if mods.ctrl || mods.shift => {}
            None => self.sel.clear(),
        }
        self.pressed = Some(Pressed {
            origin: pos,
            item,
            deferred,
            moved: false,
        });
        self.sel.rows != before
    }

    /// Pointer moved with the left button down.
    pub fn moved(&mut self, pos: Point, threshold: f32) -> PickMove {
        let Some(p) = &mut self.pressed else {
            return PickMove::Nothing;
        };
        if p.moved {
            return PickMove::Sweep;
        }
        let (dx, dy) = (pos.x - p.origin.x, pos.y - p.origin.y);
        if dx.abs() <= threshold && dy.abs() <= threshold {
            return PickMove::Nothing;
        }
        p.moved = true;
        p.deferred = None;
        match p.item {
            Some(i) if self.sel.contains(i) => PickMove::Drag(self.sel.rows().collect()),
            _ => PickMove::Sweep,
        }
    }

    /// The left button went up. Returns whether the selection changed.
    pub fn release(&mut self) -> bool {
        self.dragging.clear();
        let Some(p) = self.pressed.take() else {
            return false;
        };
        match p.deferred {
            Some(Deferred::Only(i)) if self.sel.len() != 1 || !self.sel.contains(i) => {
                self.sel.select_only(i);
                true
            }
            Some(Deferred::Toggle(i)) => {
                self.sel.toggle(i);
                true
            }
            _ => false,
        }
    }

    /// Move the keyboard to `row` as an arrow key with `mods` does.
    /// Returns whether the application should hear about it: the primary
    /// item or the number of selected items changed.
    pub fn navigate(&mut self, row: usize, mods: Modifiers) -> bool {
        let before = (self.sel.primary(), self.sel.len());
        if self.multi && mods.shift {
            self.sel.extend_to(row, mods.ctrl);
        } else if self.multi && mods.ctrl {
            self.sel.set_current(Some(row));
        } else {
            self.sel.select_only(row);
        }
        (self.sel.primary(), self.sel.len()) != before
    }

    /// Keys list views and icon grids handle alike: Space, Enter, Ctrl+A
    /// and type-ahead. Navigation keys depend on the layout and stay with
    /// the view.
    pub fn common_key(&mut self, k: &KeyEvent, now: Instant, model: &dyn ListModel) -> KeyOutcome {
        let len = model.len();
        let mods = k.mods;
        if mods.alt || len == 0 {
            return KeyOutcome::Ignored;
        }
        if k.keysym == Keysym::SPACE {
            let Some(c) = self.sel.current() else {
                return KeyOutcome::Consumed;
            };
            if mods.ctrl && self.multi {
                self.sel.toggle(c);
            } else {
                self.sel.select_only(c);
            }
            return KeyOutcome::Changed;
        }
        if k.keysym.is_enter() {
            return self
                .sel
                .primary()
                .map_or(KeyOutcome::Ignored, KeyOutcome::Activate);
        }
        if mods.ctrl {
            if k.keysym.letter() == Some('a') && self.multi {
                self.sel.select_all(len);
                return KeyOutcome::Changed;
            }
            return KeyOutcome::Ignored;
        }
        let typed = k.text.as_deref().and_then(|t| t.chars().next());
        let Some(ch) = typed.filter(|c| !c.is_control()) else {
            return KeyOutcome::Ignored;
        };
        match self.typeahead(ch, now, len, |r| model.text(r, 0).into_owned()) {
            Some(r) => {
                self.sel.select_only(r);
                KeyOutcome::Moved(r)
            }
            None => KeyOutcome::Consumed,
        }
    }

    /// Type-ahead: the next item whose label starts with what was typed in
    /// the last second. Typing one letter repeatedly cycles through the
    /// items starting with it.
    pub fn typeahead(
        &mut self,
        ch: char,
        now: Instant,
        len: usize,
        label: impl Fn(usize) -> String,
    ) -> Option<usize> {
        if len == 0 {
            return None;
        }
        let fresh = self
            .typed_at
            .is_none_or(|t| now.saturating_duration_since(t) > TYPEAHEAD_TIMEOUT);
        if fresh {
            self.typed.clear();
        }
        self.typed_at = Some(now);
        self.typed.extend(ch.to_lowercase());
        let mut chars = self.typed.chars();
        let first = chars.next()?;
        let repeated = chars.all(|c| c == first);
        let (prefix, start) = match self.sel.current() {
            Some(c) if repeated => (first.to_string(), c + 1),
            Some(c) => (self.typed.clone(), c),
            None => (self.typed.clone(), 0),
        };
        (0..len)
            .map(|k| (start + k) % len)
            .find(|&r| label(r).to_lowercase().starts_with(&prefix))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order_reads_numbers() {
        let mut v = vec!["Bild 10", "bild 9", "Bild 1", "Akte", "Bild 09"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, ["Akte", "Bild 1", "Bild 09", "bild 9", "Bild 10"]);
        assert_eq!(natural_cmp("a", "a"), Ordering::Equal);
        assert_eq!(natural_cmp("x2", "x10"), Ordering::Less);
        assert_eq!(natural_cmp("", "a"), Ordering::Less);
    }

    #[test]
    fn vec_model_sorts_by_column() {
        let mut m = VecModel::new(vec![
            VecRow::new(&["b", "2"]),
            VecRow::new(&["a", "10"]),
            VecRow::new(&["c", "1"]),
        ]);
        m.sort(1, true);
        assert_eq!(m.text(0, 0), "c");
        assert_eq!(m.text(2, 0), "a");
        m.sort(0, false);
        assert_eq!(m.text(0, 0), "c");
        assert_eq!(m.text(5, 0), "");
    }

    #[test]
    fn selection_ranges_and_toggles() {
        let mut s = Selection::default();
        s.select_only(3);
        s.extend_to(6, false);
        assert_eq!(s.rows().collect::<Vec<_>>(), [3, 4, 5, 6]);
        s.extend_to(1, false);
        assert_eq!(s.rows().collect::<Vec<_>>(), [1, 2, 3]);
        s.toggle(9);
        s.extend_to(10, true);
        assert_eq!(s.rows().collect::<Vec<_>>(), [1, 2, 3, 9, 10]);
        assert_eq!(s.primary(), Some(10));
        s.clamp(3);
        assert_eq!(s.rows().collect::<Vec<_>>(), [1, 2]);
        assert_eq!(s.current(), Some(2));
        s.clamp(0);
        assert!(s.is_empty());
        assert_eq!(s.current(), None);
    }

    #[test]
    fn press_on_a_multi_selection_waits_for_release() {
        let mut p = Picker {
            multi: true,
            ..Picker::default()
        };
        let at = Point::new(10.0, 10.0);
        p.press(Some(1), at, Modifiers::NONE);
        p.release();
        p.press(Some(4), at, Modifiers::SHIFT);
        p.release();
        assert_eq!(p.sel.len(), 4);
        // Pressing a selected row keeps the selection for dragging ...
        assert!(!p.press(Some(2), at, Modifiers::NONE));
        assert_eq!(p.moved(Point::new(11.0, 11.0), 4.0), PickMove::Nothing);
        assert_eq!(
            p.moved(Point::new(30.0, 10.0), 4.0),
            PickMove::Drag(vec![1, 2, 3, 4])
        );
        assert!(!p.release());
        assert_eq!(p.sel.len(), 4);
        // ... and a click without moving selects only that row.
        p.press(Some(2), at, Modifiers::NONE);
        assert!(p.release());
        assert_eq!(p.sel.rows().collect::<Vec<_>>(), [2]);
        // Ctrl toggles; a press on empty space clears.
        p.press(Some(5), at, Modifiers::CTRL);
        p.release();
        assert_eq!(p.sel.len(), 2);
        p.press(Some(5), at, Modifiers::CTRL);
        p.release();
        assert_eq!(p.sel.len(), 1);
        p.press(None, at, Modifiers::NONE);
        assert_eq!(p.moved(Point::new(40.0, 40.0), 4.0), PickMove::Sweep);
        p.release();
        assert!(p.sel.is_empty());
    }

    #[test]
    fn typeahead_finds_and_cycles() {
        let names = ["Anna", "Bert", "Berta", "Carl", "bob"];
        let label = |r: usize| names[r].to_owned();
        let mut p = Picker::default();
        let t = Instant::now();
        assert_eq!(p.typeahead('b', t, 5, label), Some(1));
        p.sel.select_only(1);
        assert_eq!(p.typeahead('e', t, 5, label), Some(1));
        assert_eq!(p.typeahead('r', t, 5, label), Some(1));
        assert_eq!(p.typeahead('t', t, 5, label), Some(1));
        assert_eq!(p.typeahead('a', t, 5, label), Some(2));
        // After a pause a new search starts; one letter typed again cycles.
        let later = t + Duration::from_secs(2);
        assert_eq!(p.typeahead('b', later, 5, label), Some(2));
        p.sel.select_only(2);
        assert_eq!(p.typeahead('b', later, 5, label), Some(4));
        assert_eq!(p.typeahead('x', later, 5, label), None);
        assert_eq!(p.typeahead('x', later, 0, label), None);
    }
}
