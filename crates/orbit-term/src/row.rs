// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! One line of cells with its side table of rarely used cell data.

use crate::cell::{Cell, CellExtra, Flags};

/// Row flag: the line continues on the next row (soft wrap).
pub const ROW_WRAPPED: u8 = 1;
/// Row flag: an OSC 133 `A` (prompt start) mark is on this row.
pub const ROW_PROMPT: u8 = 1 << 1;

/// A line of cells.
///
/// Only the cells up to the last written one are stored; everything beyond
/// reads as [`Cell::BLANK`] (use [`Row::cell`]). A fresh or erased line
/// therefore costs no memory and no time to clear, and rows move into the
/// scrollback without copying.
#[derive(Debug, Clone, Default)]
pub struct Row {
    pub(crate) cells: Vec<Cell>,
    pub(crate) extras: Vec<CellExtra>,
    pub(crate) flags: u8,
}

impl Row {
    /// A blank row with room for `cols` cells.
    pub fn new(cols: usize) -> Row {
        Row {
            cells: Vec::with_capacity(cols),
            extras: Vec::new(),
            flags: 0,
        }
    }

    /// Resets the row to blanks, keeping its allocation. Default blanks are
    /// not stored at all; a coloured blank (background colour erase) fills
    /// all `cols` cells.
    pub(crate) fn reset(&mut self, cols: usize, blank: Cell) {
        self.cells.clear();
        if blank != Cell::BLANK {
            self.cells.resize(cols, blank);
        }
        self.extras.clear();
        self.flags = 0;
    }

    /// Makes sure at least `len` cells are stored (new ones are blank).
    #[inline]
    pub(crate) fn ensure(&mut self, len: usize) {
        if self.cells.len() < len {
            self.cells.resize(len, Cell::BLANK);
        }
    }

    /// Number of stored cells.
    pub fn len(&self) -> usize {
        self.cells.len()
    }

    /// Whether no cell is stored.
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// The cell at `col`, or a blank one beyond the stored cells.
    pub fn cell(&self, col: usize) -> &Cell {
        self.cells.get(col).unwrap_or(&Cell::BLANK)
    }

    /// The stored cells.
    pub fn cells(&self) -> &[Cell] {
        &self.cells
    }

    /// The side-table entry of a cell.
    pub fn extra(&self, cell: &Cell) -> Option<&CellExtra> {
        if cell.extra == 0 {
            None
        } else {
            self.extras.get(cell.extra as usize - 1)
        }
    }

    /// Whether the line continues on the next row.
    pub fn is_wrapped(&self) -> bool {
        self.flags & ROW_WRAPPED != 0
    }

    pub(crate) fn set_wrapped(&mut self, on: bool) {
        if on {
            self.flags |= ROW_WRAPPED;
        } else {
            self.flags &= !ROW_WRAPPED;
        }
    }

    /// Whether a prompt (OSC 133 A) starts on this row.
    pub fn is_prompt(&self) -> bool {
        self.flags & ROW_PROMPT != 0
    }

    /// Number of cells up to the last one that is not a default blank.
    pub fn content_len(&self) -> usize {
        self.cells
            .iter()
            .rposition(|c| !c.is_default_blank())
            .map_or(0, |p| p + 1)
    }

    /// Text of the grapheme cluster in `cell` appended to `out`.
    pub fn push_text(&self, cell: &Cell, out: &mut String) {
        if cell
            .flags
            .intersects(Flags::WIDE_SPACER | Flags::LEAD_SPACER)
        {
            return;
        }
        out.push(cell.ch);
        if let Some(cluster) = self.extra(cell).and_then(|e| e.cluster.as_deref()) {
            out.push_str(cluster);
        }
    }

    /// Stores `extra` and returns its 1-based index. Consecutive cells
    /// printed with the same pen share one entry.
    pub(crate) fn add_extra(&mut self, extra: CellExtra) -> u16 {
        if let Some(last) = self.extras.last() {
            if last.same_as(&extra) {
                return self.extras.len() as u16;
            }
        }
        if self.extras.len() >= self.cells.len().max(16) * 2
            || self.extras.len() >= u16::MAX as usize
        {
            self.compact_extras();
        }
        if self.extras.len() >= u16::MAX as usize {
            // Cannot happen with at most MAX_COLS cells per row; the cell
            // simply loses its extra data instead of corrupting the table.
            return 0;
        }
        self.extras.push(extra);
        self.extras.len() as u16
    }

    /// Drops side-table entries no cell refers to any more.
    pub(crate) fn compact_extras(&mut self) {
        if self.extras.is_empty() {
            return;
        }
        let mut map = vec![0u16; self.extras.len() + 1];
        let mut new = Vec::new();
        for cell in &mut self.cells {
            if cell.extra == 0 {
                continue;
            }
            let old = cell.extra as usize;
            if old > self.extras.len() {
                cell.extra = 0;
                continue;
            }
            if map[old] == 0 {
                new.push(std::mem::take(&mut self.extras[old - 1]));
                map[old] = new.len() as u16;
            }
            cell.extra = map[old];
        }
        self.extras = new;
    }

    /// Copies a cell from another row, including its side-table entry.
    pub(crate) fn push_cell_from(&mut self, src: &Row, cell: &Cell) {
        let mut c = *cell;
        if c.extra != 0 {
            c.extra = match src.extra(cell) {
                Some(e) => self.add_extra(e.clone()),
                None => 0,
            };
        }
        self.cells.push(c);
    }

    /// Prepares a row that moves into the scrollback: drops trailing
    /// default blanks and unused memory.
    pub(crate) fn shrink_for_history(&mut self) {
        // A wrapped row keeps its full width: its trailing blanks are part
        // of the text that continues on the next row.
        if !self.is_wrapped() {
            let len = self.content_len();
            self.cells.truncate(len);
        }
        let len = self.cells.len();
        // Reallocate only when a lot would be saved; recycled buffers keep
        // their size so steady scrolling does not allocate.
        if self.cells.capacity() > 2 * len + 64 {
            self.cells.shrink_to(len);
        }
        if !self.extras.is_empty() {
            self.compact_extras();
            self.extras.shrink_to_fit();
        }
    }

    /// Approximate memory use in bytes.
    pub fn memory_bytes(&self) -> usize {
        std::mem::size_of::<Row>()
            + self.cells.capacity() * std::mem::size_of::<Cell>()
            + self.extras.capacity() * std::mem::size_of::<CellExtra>()
            + self.extras.iter().map(CellExtra::heap_bytes).sum::<usize>()
    }

    /// Plain text of the row (spacers skipped, trailing blanks trimmed).
    pub fn text(&self) -> String {
        let mut s = String::new();
        for c in &self.cells {
            self.push_text(c, &mut s);
        }
        let t = s.trim_end_matches(' ').len();
        s.truncate(t);
        s
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::cell::Color;

    #[test]
    fn extras_are_shared_and_compacted() {
        let mut r = Row::new(4);
        r.ensure(4);
        let e = CellExtra {
            underline_color: Color::indexed(1),
            ..Default::default()
        };
        let a = r.add_extra(e.clone());
        let b = r.add_extra(e);
        assert_eq!(a, b);
        r.cells[0].extra = a;
        for i in 0..40 {
            let idx = r.add_extra(CellExtra {
                cluster: Some(format!("{i}").into()),
                ..Default::default()
            });
            r.cells[1].extra = idx;
        }
        assert!(r.extras.len() <= 33);
        assert_eq!(
            r.extra(&r.cells[0]).unwrap().underline_color,
            Color::indexed(1)
        );
        assert_eq!(r.extra(&r.cells[1]).unwrap().cluster.as_deref(), Some("39"));
    }

    #[test]
    fn shrink_drops_trailing_blanks() {
        let mut r = Row::new(80);
        r.ensure(80);
        r.cells[2].ch = 'x';
        r.shrink_for_history();
        assert_eq!(r.len(), 3);
        assert_eq!(r.cell(50).ch, ' ');
        assert_eq!(r.text(), "  x");
    }
}
