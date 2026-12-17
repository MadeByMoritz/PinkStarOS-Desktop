// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Text selection: by character, word, line or block, with text export
//! that only puts line breaks where lines really end (not at soft wraps).

use crate::cell::Flags;
use crate::grid::Grid;
use crate::row::Row;

/// An absolute cell position: line number since the terminal started (see
/// [`Grid`]) and column. Ordered by line, then column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Point {
    /// Absolute line number.
    pub line: u64,
    /// Column.
    pub col: usize,
}

/// How a selection grows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionKind {
    /// Cell by cell (single click and drag).
    Simple,
    /// Whole words (double click).
    Word,
    /// Whole logical lines (triple click).
    Line,
    /// A rectangle (Alt/Ctrl+drag).
    Block,
}

/// A selection between an anchor and a moving end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    kind: SelectionKind,
    anchor: Point,
    head: Point,
    moved: bool,
}

impl Selection {
    /// A selection starting at `p`.
    pub fn new(kind: SelectionKind, p: Point) -> Selection {
        Selection {
            kind,
            anchor: p,
            head: p,
            moved: false,
        }
    }

    /// Moves the free end.
    pub fn update(&mut self, p: Point) {
        if p != self.anchor {
            self.moved = true;
        }
        self.head = p;
    }

    /// Makes a selection of a single cell count as non-empty.
    pub fn force_nonempty(&mut self) {
        self.moved = true;
    }

    /// Anchor and free end.
    pub fn points(&self) -> (Point, Point) {
        (self.anchor, self.head)
    }

    /// Replaces anchor and free end (after a reflow).
    pub fn set_points(&mut self, anchor: Point, head: Point) {
        self.anchor = anchor;
        self.head = head;
    }

    /// The kind.
    pub fn kind(&self) -> SelectionKind {
        self.kind
    }

    /// Smallest line touched.
    pub fn min_line(&self) -> u64 {
        self.anchor.line.min(self.head.line)
    }

    /// Largest line touched.
    pub fn max_line(&self) -> u64 {
        self.anchor.line.max(self.head.line)
    }

    /// The selected range, inclusive, and whether it is a block.
    pub fn range(&self, grid: &Grid, word_chars: &str) -> Option<(Point, Point, bool)> {
        let (s, e) = if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        };
        match self.kind {
            SelectionKind::Simple => self.moved.then_some((s, e, false)),
            SelectionKind::Block => self.moved.then(|| {
                let a = Point {
                    line: s.line,
                    col: self.anchor.col.min(self.head.col),
                };
                let b = Point {
                    line: e.line,
                    col: self.anchor.col.max(self.head.col),
                };
                (a, b, true)
            }),
            SelectionKind::Word => Some((
                word_edge(grid, s, false, word_chars),
                word_edge(grid, e, true, word_chars),
                false,
            )),
            SelectionKind::Line => {
                let start = Point {
                    line: logical_start(grid, s.line),
                    col: 0,
                };
                let end = Point {
                    line: logical_end(grid, e.line),
                    col: grid.cols().saturating_sub(1),
                };
                Some((start, end, false))
            }
        }
    }
}

/// Whether `(line, col)` lies in the inclusive range.
pub fn contains(s: Point, e: Point, block: bool, line: u64, col: usize) -> bool {
    if block {
        (s.line..=e.line).contains(&line) && (s.col..=e.col).contains(&col)
    } else {
        let p = Point { line, col };
        s <= p && p <= e
    }
}

fn row_at(grid: &Grid, line: u64) -> Option<&Row> {
    grid.index_of_abs(line).and_then(|i| grid.line(i))
}

fn logical_start(grid: &Grid, mut line: u64) -> u64 {
    while line > 0 && row_at(grid, line - 1).is_some_and(Row::is_wrapped) {
        line -= 1;
    }
    line
}

fn logical_end(grid: &Grid, mut line: u64) -> u64 {
    while row_at(grid, line).is_some_and(Row::is_wrapped) && row_at(grid, line + 1).is_some() {
        line += 1;
    }
    line
}

/// Character class for word selection: 0 space, 1 word, otherwise the
/// character itself (runs of the same punctuation form a word).
fn class(c: char, word_chars: &str) -> u32 {
    if c.is_whitespace() || c == '\0' {
        0
    } else if c.is_alphanumeric() || word_chars.contains(c) {
        1
    } else {
        c as u32 + 2
    }
}

fn cell_class(grid: &Grid, p: Point, word_chars: &str) -> Option<u32> {
    let row = row_at(grid, p.line)?;
    let mut col = p.col;
    if row.cell(col).flags.contains(Flags::WIDE_SPACER) && col > 0 {
        col -= 1;
    }
    let c = row.cell(col);
    if c.flags.contains(Flags::LEAD_SPACER) {
        return None;
    }
    Some(class(c.ch, word_chars))
}

/// Walks from `p` to the first (or last) cell of its word.
fn word_edge(grid: &Grid, p: Point, forward: bool, word_chars: &str) -> Point {
    let cols = grid.cols();
    let Some(cls) = cell_class(grid, p, word_chars) else {
        return p;
    };
    let mut cur = p;
    loop {
        let next = if forward {
            if cur.col + 1 < cols {
                Point {
                    line: cur.line,
                    col: cur.col + 1,
                }
            } else if row_at(grid, cur.line).is_some_and(Row::is_wrapped)
                && row_at(grid, cur.line + 1).is_some()
            {
                Point {
                    line: cur.line + 1,
                    col: 0,
                }
            } else {
                return cur;
            }
        } else if cur.col > 0 {
            Point {
                line: cur.line,
                col: cur.col - 1,
            }
        } else if cur.line > 0 && row_at(grid, cur.line - 1).is_some_and(Row::is_wrapped) {
            Point {
                line: cur.line - 1,
                col: cols - 1,
            }
        } else {
            return cur;
        };
        let Some(row) = row_at(grid, next.line) else {
            return cur;
        };
        let cell = row.cell(next.col);
        if cell
            .flags
            .intersects(Flags::WIDE_SPACER | Flags::LEAD_SPACER)
        {
            cur = next;
            continue;
        }
        if cell_class(grid, next, word_chars) != Some(cls) {
            return cur;
        }
        cur = next;
    }
}

/// Text between two points (inclusive).
pub fn text(grid: &Grid, s: Point, e: Point, block: bool) -> String {
    let cols = grid.cols();
    let mut out = String::new();
    for line in s.line..=e.line {
        let Some(row) = row_at(grid, line) else {
            continue;
        };
        let (c0, c1) = if block {
            (s.col, e.col)
        } else {
            (
                if line == s.line { s.col } else { 0 },
                if line == e.line { e.col } else { cols - 1 },
            )
        };
        let c1 = c1.min(cols - 1);
        let mut seg = String::new();
        let mut col = c0;
        if col > 0 && row.cell(col).flags.contains(Flags::WIDE_SPACER) {
            col -= 1;
        }
        while col <= c1 {
            row.push_text(row.cell(col), &mut seg);
            col += 1;
        }
        let continues = !block && line != e.line && row.is_wrapped() && c1 == cols - 1;
        if !continues {
            let t = seg.trim_end_matches(' ').len();
            seg.truncate(t);
        }
        out.push_str(&seg);
        if line != e.line && !continues {
            out.push('\n');
        }
    }
    out
}
