// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Fixed-size history for graphs.

/// A ring buffer of the last `capacity` values. Allocates once.
#[derive(Clone, Debug, PartialEq)]
pub struct History<T> {
    buf: Vec<T>,
    capacity: usize,
    head: usize,
}

impl<T: Copy> History<T> {
    /// An empty history holding at most `capacity` values (at least one).
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            buf: Vec::with_capacity(capacity),
            capacity,
            head: 0,
        }
    }

    /// Appends a value, dropping the oldest when full.
    pub fn push(&mut self, value: T) {
        if self.buf.len() < self.capacity {
            self.buf.push(value);
        } else {
            self.buf[self.head] = value;
            self.head = (self.head + 1) % self.capacity;
        }
    }

    /// Number of values stored.
    pub fn len(&self) -> usize {
        self.buf.len()
    }

    /// Nothing stored yet.
    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    /// Maximum number of values.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Values from oldest to newest.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = T> + '_ {
        let (newer, older) = self.buf.split_at(self.head);
        older.iter().chain(newer.iter()).copied()
    }

    /// The newest value.
    pub fn latest(&self) -> Option<T> {
        if self.buf.is_empty() {
            None
        } else {
            let idx = (self.head + self.buf.len() - 1) % self.buf.len();
            self.buf.get(idx).copied()
        }
    }

    /// Removes all values, keeping the allocation.
    pub fn clear(&mut self) {
        self.buf.clear();
        self.head = 0;
    }
}

impl<T: Copy + PartialOrd> History<T> {
    /// The largest value, for scaling a graph's axis.
    pub fn max(&self) -> Option<T> {
        self.iter().fold(None, |m, v| match m {
            Some(m) if m >= v => Some(m),
            _ => Some(v),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_order() {
        let mut h = History::new(3);
        assert_eq!(h.latest(), None);
        assert_eq!(h.max(), None);
        h.push(1);
        h.push(5);
        assert_eq!(h.iter().collect::<Vec<_>>(), [1, 5]);
        h.push(2);
        h.push(4);
        assert_eq!(h.iter().collect::<Vec<_>>(), [5, 2, 4]);
        assert_eq!(h.latest(), Some(4));
        assert_eq!(h.max(), Some(5));
        h.push(0);
        h.push(0);
        assert_eq!(h.iter().collect::<Vec<_>>(), [4, 0, 0]);
        assert_eq!(h.iter().next_back(), Some(0));
        assert_eq!(h.len(), 3);
        h.clear();
        assert!(h.is_empty());
        assert_eq!(History::<u8>::new(0).capacity(), 1);
    }
}
