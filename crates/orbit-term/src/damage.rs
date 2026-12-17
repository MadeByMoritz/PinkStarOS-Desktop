// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Damage tracking: which parts of the view changed since the frontend
//! last asked.

/// Changed cells of one view row, `left..=right` inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineDamage {
    /// View row (0 = top of the visible area).
    pub row: usize,
    /// First changed column.
    pub left: usize,
    /// Last changed column.
    pub right: usize,
}

/// What the frontend has to redraw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Damage {
    /// Nothing changed.
    None,
    /// Everything (resize, scroll, colour change, screen switch).
    Full,
    /// Only these ranges.
    Lines(Vec<LineDamage>),
}

impl Damage {
    /// Whether anything must be redrawn.
    pub fn is_empty(&self) -> bool {
        matches!(self, Damage::None)
    }

    /// Whether view row `row` must be redrawn.
    pub fn contains_row(&self, row: usize) -> bool {
        match self {
            Damage::None => false,
            Damage::Full => true,
            Damage::Lines(l) => l.iter().any(|d| d.row == row),
        }
    }
}

/// Accumulates damage between two [`Tracker::take`] calls.
#[derive(Debug, Clone)]
pub(crate) struct Tracker {
    rows: Vec<(usize, usize)>,
    cols: usize,
    full: bool,
}

const CLEAN: (usize, usize) = (usize::MAX, 0);

impl Tracker {
    pub fn new(rows: usize, cols: usize) -> Tracker {
        Tracker {
            rows: vec![CLEAN; rows],
            cols,
            full: true,
        }
    }

    pub fn resize(&mut self, rows: usize, cols: usize) {
        self.rows = vec![CLEAN; rows];
        self.cols = cols;
        self.full = true;
    }

    pub fn full(&mut self) {
        self.full = true;
    }

    #[inline]
    pub fn mark(&mut self, row: usize, left: usize, right: usize) {
        if self.full {
            return;
        }
        if let Some(r) = self.rows.get_mut(row) {
            r.0 = r.0.min(left);
            r.1 = r.1.max(right.min(self.cols.saturating_sub(1)));
        }
    }

    pub fn mark_row(&mut self, row: usize) {
        self.mark(row, 0, self.cols.saturating_sub(1));
    }

    pub fn mark_rows(&mut self, top: usize, bottom: usize) {
        for r in top..=bottom {
            self.mark_row(r);
        }
    }

    pub fn take(&mut self) -> Damage {
        if self.full {
            self.full = false;
            self.rows.fill(CLEAN);
            return Damage::Full;
        }
        let mut out = Vec::new();
        for (row, r) in self.rows.iter_mut().enumerate() {
            if r.0 <= r.1 {
                out.push(LineDamage {
                    row,
                    left: r.0,
                    right: r.1,
                });
            }
            *r = CLEAN;
        }
        if out.is_empty() {
            Damage::None
        } else {
            Damage::Lines(out)
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn accumulates_ranges() {
        let mut t = Tracker::new(3, 10);
        assert_eq!(t.take(), Damage::Full);
        assert_eq!(t.take(), Damage::None);
        t.mark(1, 4, 5);
        t.mark(1, 2, 3);
        t.mark(2, 9, 20);
        assert_eq!(
            t.take(),
            Damage::Lines(vec![
                LineDamage {
                    row: 1,
                    left: 2,
                    right: 5
                },
                LineDamage {
                    row: 2,
                    left: 9,
                    right: 9
                }
            ])
        );
    }
}
