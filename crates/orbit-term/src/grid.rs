// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The line store: screen rows plus scrollback in one ring buffer.
//!
//! All lines live in a `VecDeque`; the last `rows` entries are the screen,
//! everything before is scrollback. Scrolling the full screen pushes a row
//! at the back and, once the limit is reached, recycles the oldest row from
//! the front, so steady output allocates almost nothing.
//!
//! Lines are addressed absolutely: line number `n` is the n-th line that
//! ever entered this grid. [`Grid::dropped`] lines have been evicted, so
//! index `n - dropped` is the position in the deque. Selections and search
//! results keep working while output scrolls.

use std::collections::VecDeque;

use crate::cell::{Cell, Flags};
use crate::row::{Row, ROW_PROMPT, ROW_WRAPPED};

/// The line store of one screen (main or alternate).
#[derive(Debug, Clone)]
pub struct Grid {
    lines: VecDeque<Row>,
    cols: usize,
    rows: usize,
    max_history: usize,
    max_history_bytes: usize,
    history_bytes: usize,
    dropped: u64,
    spare: Option<Row>,
}

/// A position for [`Grid::reflow`]: index into the deque and column.
pub type ReflowPoint = Option<(usize, usize)>;

impl Grid {
    /// A blank grid.
    pub fn new(cols: usize, rows: usize, max_history: usize, max_history_bytes: usize) -> Grid {
        let mut lines = VecDeque::with_capacity(rows);
        for _ in 0..rows {
            lines.push_back(Row::new(cols));
        }
        Grid {
            lines,
            cols,
            rows,
            max_history,
            max_history_bytes,
            history_bytes: 0,
            dropped: 0,
            spare: None,
        }
    }

    /// Screen width.
    pub fn cols(&self) -> usize {
        self.cols
    }

    /// Screen height.
    pub fn rows(&self) -> usize {
        self.rows
    }

    /// Number of scrollback lines.
    pub fn history_len(&self) -> usize {
        self.lines.len() - self.rows
    }

    /// Total number of lines (scrollback + screen).
    pub fn total_len(&self) -> usize {
        self.lines.len()
    }

    /// Number of lines evicted from the front so far.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Absolute line number of screen row `row`.
    pub fn abs_of_screen(&self, row: usize) -> u64 {
        self.dropped + (self.history_len() + row) as u64
    }

    /// Deque index of an absolute line, if it still exists.
    pub fn index_of_abs(&self, abs: u64) -> Option<usize> {
        let i = abs.checked_sub(self.dropped)?;
        let i = usize::try_from(i).ok()?;
        (i < self.lines.len()).then_some(i)
    }

    /// Line by deque index.
    pub fn line(&self, idx: usize) -> Option<&Row> {
        self.lines.get(idx)
    }

    /// Screen row (0 = top of the screen).
    pub fn row(&self, row: usize) -> &Row {
        let h = self.history_len();
        &self.lines[h + row.min(self.rows - 1)]
    }

    /// Mutable screen row.
    pub fn row_mut(&mut self, row: usize) -> &mut Row {
        let h = self.history_len();
        let r = row.min(self.rows - 1);
        &mut self.lines[h + r]
    }

    /// Two different mutable screen rows.
    pub fn rows_pair_mut(&mut self, a: usize, b: usize) -> Option<(&mut Row, &mut Row)> {
        if a == b || a >= self.rows || b >= self.rows {
            return None;
        }
        let h = self.history_len();
        let (s1, s2) = self.lines.as_mut_slices();
        let n1 = s1.len();
        let all_len = n1 + s2.len();
        let (ia, ib) = (h + a, h + b);
        if ia >= all_len || ib >= all_len {
            return None;
        }
        // Resolve both indices to slice references without overlap.
        let (lo, hi, swap) = if ia < ib {
            (ia, ib, false)
        } else {
            (ib, ia, true)
        };
        let (rlo, rhi) = if hi < n1 {
            let (x, y) = s1.split_at_mut(hi);
            (&mut x[lo], &mut y[0])
        } else if lo >= n1 {
            let (x, y) = s2.split_at_mut(hi - n1);
            (&mut x[lo - n1], &mut y[0])
        } else {
            (&mut s1[lo], &mut s2[hi - n1])
        };
        Some(if swap { (rhi, rlo) } else { (rlo, rhi) })
    }

    /// Bytes used by the scrollback (approximate).
    pub fn history_bytes(&self) -> usize {
        self.history_bytes
    }

    /// Approximate memory use of all lines.
    pub fn memory_bytes(&self) -> usize {
        let h = self.history_len();
        self.history_bytes
            + self
                .lines
                .iter()
                .skip(h)
                .map(Row::memory_bytes)
                .sum::<usize>()
            + self.lines.capacity() * std::mem::size_of::<Row>()
    }

    /// Changes the scrollback limits; evicts lines when they shrink.
    /// Returns the number of evicted lines.
    pub fn set_history_limits(&mut self, lines: usize, bytes: usize) -> usize {
        self.max_history = lines;
        self.max_history_bytes = bytes;
        self.enforce_limits()
    }

    fn take_blank(&mut self, blank: Cell) -> Row {
        let mut r = self.spare.take().unwrap_or_default();
        r.reset(self.cols, blank);
        // Room for a full line, so printing never grows the buffer bit by bit.
        r.cells.reserve_exact(self.cols);
        r
    }

    fn enforce_limits(&mut self) -> usize {
        let mut evicted = 0;
        while self.history_len() > 0
            && (self.history_len() > self.max_history
                || self.history_bytes > self.max_history_bytes)
        {
            if let Some(r) = self.lines.pop_front() {
                self.history_bytes = self.history_bytes.saturating_sub(r.memory_bytes());
                self.spare = Some(r);
                self.dropped += 1;
                evicted += 1;
            }
        }
        evicted
    }

    /// Scrolls screen rows `top..=bottom` up by `n`. With `to_history` and
    /// `top == 0`, the rows leaving the screen go into the scrollback.
    /// Returns the number of lines evicted from the scrollback.
    pub fn scroll_up(
        &mut self,
        top: usize,
        bottom: usize,
        n: usize,
        blank: Cell,
        to_history: bool,
    ) -> usize {
        if top > bottom || bottom >= self.rows || n == 0 {
            return 0;
        }
        let n = n.min(bottom - top + 1);
        let mut evicted = 0;
        if to_history && top == 0 && self.max_history > 0 {
            for _ in 0..n {
                // The row leaving the screen stays where it is and becomes
                // scrollback; the new row is a recycled one. Clearing it is
                // free because blank cells are not stored.
                let new = self.take_blank(blank);
                let h = self.history_len();
                self.lines[h].shrink_for_history();
                if bottom == self.rows - 1 {
                    self.lines.push_back(new);
                } else {
                    self.lines.insert(h + bottom + 1, new);
                }
                self.history_bytes += self.lines[h].memory_bytes();
                evicted += self.enforce_limits();
            }
        } else {
            let h = self.history_len();
            for _ in 0..n {
                if let Some(mut r) = self.lines.remove(h + top) {
                    r.reset(self.cols, blank);
                    self.lines.insert(h + bottom, r);
                }
            }
        }
        evicted
    }

    /// Scrolls screen rows `top..=bottom` down by `n`, inserting blanks at
    /// the top.
    pub fn scroll_down(&mut self, top: usize, bottom: usize, n: usize, blank: Cell) {
        if top > bottom || bottom >= self.rows || n == 0 {
            return;
        }
        let n = n.min(bottom - top + 1);
        let h = self.history_len();
        for _ in 0..n {
            if let Some(mut r) = self.lines.remove(h + bottom) {
                r.reset(self.cols, blank);
                self.lines.insert(h + top, r);
            }
        }
    }

    /// Removes all scrollback lines.
    pub fn clear_history(&mut self) -> usize {
        let h = self.history_len();
        self.lines.drain(..h);
        self.dropped += h as u64;
        self.history_bytes = 0;
        h
    }

    /// Moves the whole screen content into the scrollback (used when the
    /// screen is erased with content, as xterm does for `ED 2` on request).
    pub fn push_screen_to_history(&mut self, blank: Cell) -> usize {
        let rows = self.rows;
        let mut content = rows;
        while content > 0 && self.row(content - 1).content_len() == 0 {
            content -= 1;
        }
        self.scroll_up(0, rows - 1, content, blank, true)
    }

    /// Resizes without rewrapping (alternate screen). Rows are cut at the
    /// bottom first as long as they are below `cursor_row`, then at the top.
    /// Returns the new cursor row.
    pub fn resize_simple(&mut self, cols: usize, rows: usize, cursor_row: usize) -> usize {
        let mut cursor_row = cursor_row.min(self.rows.saturating_sub(1));
        let h = self.history_len();
        // Drop scrollback of a grid that has none by design; keep otherwise.
        while self.rows > rows {
            if self.rows - 1 > cursor_row {
                self.lines.pop_back();
            } else {
                self.lines.remove(h);
                cursor_row = cursor_row.saturating_sub(1);
            }
            self.rows -= 1;
        }
        while self.rows < rows {
            self.lines.push_back(Row::new(cols));
            self.rows += 1;
        }
        let h = self.history_len();
        for r in self.lines.iter_mut().skip(h) {
            r.cells.truncate(cols);
            if r.cells.len() == cols {
                if let Some(last) = r.cells.last_mut() {
                    if last.flags.contains(Flags::WIDE) {
                        *last = Cell::BLANK;
                    }
                }
            }
            r.set_wrapped(false);
        }
        self.cols = cols;
        cursor_row
    }

    /// Rewraps all lines to a new width and sets a new height.
    ///
    /// `points[0]` must be the cursor (as deque index and column); it decides
    /// which lines end up on the screen. All points are translated to the new
    /// layout in place; points whose line was evicted become `None`.
    /// Returns the number of evicted lines.
    pub fn reflow(&mut self, cols: usize, rows: usize, points: &mut [ReflowPoint]) -> usize {
        let old: Vec<Row> = std::mem::take(&mut self.lines).into();
        let old_cols = self.cols;
        let cursor_idx = points
            .first()
            .copied()
            .flatten()
            .map_or(old.len().saturating_sub(1), |(i, _)| {
                i.min(old.len().saturating_sub(1))
            });
        // Lines below the cursor that hold nothing are dropped.
        let mut end = cursor_idx + 1;
        for i in (cursor_idx + 1..old.len()).rev() {
            if old[i].content_len() > 0 || old[i].flags & ROW_PROMPT != 0 {
                end = i + 1;
                break;
            }
        }

        let mut out: Vec<Row> = Vec::with_capacity(end + rows);
        let mut new_points: Vec<ReflowPoint> = vec![None; points.len()];
        let mut i = 0;
        while i < end {
            let start = i;
            while i + 1 < end && old[i].is_wrapped() {
                i += 1;
            }
            let stop = i;
            i += 1;
            // Join the rows of one logical line.
            let mut logical = Row::default();
            let mut offsets = Vec::with_capacity(stop - start + 1);
            for row in &old[start..=stop] {
                offsets.push(logical.cells.len());
                // A soft-wrapped row spans the full old width even if its
                // trailing blanks are not stored.
                let width = if row.is_wrapped() {
                    old_cols.max(row.cells.len())
                } else {
                    row.cells.len()
                };
                for c in (0..width).map(|i| row.cell(i)) {
                    if c.flags.contains(Flags::LEAD_SPACER) {
                        continue;
                    }
                    logical.push_cell_from(row, c);
                }
            }
            let len = logical.content_len();
            logical.cells.truncate(len);
            // Offsets of the points on this line.
            let mut line_points: Vec<(usize, usize)> = Vec::new();
            for (pi, p) in points.iter().enumerate() {
                if let Some((idx, col)) = *p {
                    if (start..=stop).contains(&idx) {
                        line_points.push((pi, offsets[idx - start] + col));
                    }
                }
            }
            let first_out = out.len();
            let mut cur = Row {
                cells: Vec::with_capacity(cols),
                extras: Vec::new(),
                flags: 0,
            };
            let mut placed: Vec<(usize, usize, usize)> = Vec::new();
            for (k, c) in logical.cells.iter().enumerate() {
                if cur.cells.len() == cols
                    || (c.flags.contains(Flags::WIDE) && cur.cells.len() + 1 == cols)
                {
                    if cur.cells.len() + 1 == cols {
                        cur.cells.push(Cell {
                            flags: Flags::LEAD_SPACER,
                            ..Cell::BLANK
                        });
                    }
                    cur.flags |= ROW_WRAPPED;
                    out.push(std::mem::replace(
                        &mut cur,
                        Row {
                            cells: Vec::with_capacity(cols),
                            extras: Vec::new(),
                            flags: 0,
                        },
                    ));
                }
                for &(pi, off) in &line_points {
                    if off == k {
                        placed.push((pi, out.len(), cur.cells.len()));
                    }
                }
                cur.push_cell_from(&logical, c);
            }
            // Points behind the text of the line.
            for &(pi, off) in &line_points {
                if off >= len {
                    let extra = off - len;
                    let mut col = cur.cells.len() + extra;
                    if col >= cols {
                        if cur.cells.len() < cols {
                            col = cols - 1;
                        } else {
                            cur.flags |= ROW_WRAPPED;
                            out.push(std::mem::replace(
                                &mut cur,
                                Row {
                                    cells: Vec::with_capacity(cols),
                                    extras: Vec::new(),
                                    flags: 0,
                                },
                            ));
                            col = extra.min(cols - 1);
                        }
                    }
                    placed.push((pi, out.len(), col));
                }
            }
            out.push(cur);
            if old[start].flags & ROW_PROMPT != 0 {
                out[first_out].flags |= ROW_PROMPT;
            }
            for (pi, idx, col) in placed {
                new_points[pi] = Some((idx, col));
            }
        }
        if out.is_empty() {
            out.push(Row::new(cols));
        }
        let cursor_out = new_points
            .first()
            .copied()
            .flatten()
            .map_or(out.len() - 1, |(i, _)| i);
        if out.len() > cursor_out + rows {
            out.truncate(cursor_out + rows);
        }
        while out.len() < rows {
            out.push(Row::new(cols));
        }
        let hist = out.len() - rows;
        self.history_bytes = 0;
        for (k, r) in out.iter_mut().enumerate() {
            if k < hist {
                r.shrink_for_history();
                self.history_bytes += r.memory_bytes();
            } else {
                r.cells.truncate(cols);
            }
        }
        // Points that pointed beyond the dropped bottom lines are clamped.
        for p in new_points.iter_mut() {
            if let Some((idx, col)) = *p {
                *p = Some((idx.min(out.len() - 1), col.min(cols - 1)));
            }
        }
        self.lines = out.into();
        self.cols = cols;
        self.rows = rows;
        let evicted = self.enforce_limits();
        for (dst, src) in points.iter_mut().zip(new_points) {
            *dst = src.and_then(|(idx, col)| idx.checked_sub(evicted).map(|i| (i, col)));
        }
        evicted
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn put(g: &mut Grid, row: usize, text: &str) {
        let r = g.row_mut(row);
        r.ensure(text.chars().count());
        for (i, ch) in text.chars().enumerate() {
            r.cells[i].ch = ch;
        }
    }

    #[test]
    fn scroll_into_history_and_evict() {
        let mut g = Grid::new(4, 2, 3, usize::MAX);
        for i in 0..6 {
            put(&mut g, 1, &format!("{i}"));
            g.scroll_up(0, 1, 1, Cell::BLANK, true);
        }
        assert_eq!(g.history_len(), 3);
        // The blank first row and "0", "1" were evicted.
        assert_eq!(g.dropped(), 3);
        assert_eq!(g.line(0).unwrap().text(), "2");
        assert_eq!(g.index_of_abs(3), Some(0));
        assert_eq!(g.index_of_abs(2), None);
    }

    #[test]
    fn region_scroll_keeps_outside_rows() {
        let mut g = Grid::new(3, 4, 0, usize::MAX);
        for (i, t) in ["a", "b", "c", "d"].iter().enumerate() {
            put(&mut g, i, t);
        }
        g.scroll_up(1, 2, 1, Cell::BLANK, false);
        let texts: Vec<String> = (0..4).map(|i| g.row(i).text()).collect();
        assert_eq!(texts, ["a", "c", "", "d"]);
        g.scroll_down(0, 3, 2, Cell::BLANK);
        let texts: Vec<String> = (0..4).map(|i| g.row(i).text()).collect();
        assert_eq!(texts, ["", "", "a", "c"]);
    }

    #[test]
    fn byte_limit_evicts() {
        let mut g = Grid::new(100, 2, 1000, 2000);
        for _ in 0..50 {
            put(&mut g, 1, &"x".repeat(100));
            g.scroll_up(0, 1, 1, Cell::BLANK, true);
        }
        assert!(g.history_bytes() <= 2000);
        assert!(g.history_len() < 50);
    }

    #[test]
    fn pair_access() {
        let mut g = Grid::new(2, 3, 5, usize::MAX);
        let (a, b) = g.rows_pair_mut(2, 0).unwrap();
        a.ensure(1);
        b.ensure(1);
        a.cells[0].ch = 'a';
        b.cells[0].ch = 'b';
        assert_eq!(g.row(2).text(), "a");
        assert_eq!(g.row(0).text(), "b");
        assert!(g.rows_pair_mut(1, 1).is_none());
    }
}
