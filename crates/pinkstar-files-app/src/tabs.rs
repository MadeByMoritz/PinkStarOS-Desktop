// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The tabs of a window as plain data: order, the active one, and what
//! becomes active when one closes.

/// Tabs of one window, each holding a `T`. The window keeps at least one
/// tab; closing the last one is the caller's business (closing the
/// window).
#[derive(Debug)]
pub struct TabList<T> {
    tabs: Vec<T>,
    active: usize,
}

impl<T> TabList<T> {
    pub fn new(first: T) -> Self {
        Self {
            tabs: vec![first],
            active: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn active(&self) -> usize {
        self.active
    }

    pub fn current(&self) -> &T {
        &self.tabs[self.active]
    }

    pub fn current_mut(&mut self) -> &mut T {
        &mut self.tabs[self.active]
    }

    pub fn get(&self, index: usize) -> Option<&T> {
        self.tabs.get(index)
    }

    pub fn get_mut(&mut self, index: usize) -> Option<&mut T> {
        self.tabs.get_mut(index)
    }

    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.tabs.iter()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.tabs.iter_mut()
    }

    /// Insert `tab` right after the active one, like browsers do, and
    /// return its index. It becomes active when `activate` is set.
    pub fn open(&mut self, tab: T, activate: bool) -> usize {
        let at = (self.active + 1).min(self.tabs.len());
        self.tabs.insert(at, tab);
        if activate {
            self.active = at;
        }
        at
    }

    /// Add `tab` at the end.
    pub fn push(&mut self, tab: T) -> usize {
        self.tabs.push(tab);
        self.tabs.len() - 1
    }

    /// Make `index` active; false when there is no such tab.
    pub fn select(&mut self, index: usize) -> bool {
        if index < self.tabs.len() {
            self.active = index;
            true
        } else {
            false
        }
    }

    /// The tab after the active one, wrapping around.
    pub fn next_index(&self) -> usize {
        (self.active + 1) % self.tabs.len()
    }

    pub fn prev_index(&self) -> usize {
        (self.active + self.tabs.len() - 1) % self.tabs.len()
    }

    /// Remove tab `index`. The last tab is never removed: `None` then.
    /// When the active tab closes, the one to its right takes over, or
    /// the one to its left at the end.
    pub fn close(&mut self, index: usize) -> Option<T> {
        if self.tabs.len() <= 1 || index >= self.tabs.len() {
            return None;
        }
        let tab = self.tabs.remove(index);
        if index < self.active || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        Some(tab)
    }

    /// Take tab `index` out even if it is the last one (it moves to
    /// another window); `None` for a bad index.
    pub fn take(&mut self, index: usize) -> Option<T> {
        if index >= self.tabs.len() {
            return None;
        }
        let tab = self.tabs.remove(index);
        if index < self.active || (self.active >= self.tabs.len() && self.active > 0) {
            self.active -= 1;
        }
        Some(tab)
    }

    /// Move tab `from` to position `to`; the active tab stays active.
    pub fn reorder(&mut self, from: usize, to: usize) -> bool {
        let n = self.tabs.len();
        if from >= n || to >= n || from == to {
            return false;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = if self.active == from {
            to
        } else if from < self.active && to >= self.active {
            self.active - 1
        } else if from > self.active && to <= self.active {
            self.active + 1
        } else {
            self.active
        };
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(n: usize) -> TabList<usize> {
        let mut t = TabList::new(0);
        for i in 1..n {
            t.push(i);
        }
        t
    }

    fn order(t: &TabList<usize>) -> Vec<usize> {
        t.iter().copied().collect()
    }

    #[test]
    fn opens_next_to_the_active_tab() {
        let mut t = list(3);
        t.select(0);
        assert_eq!(t.open(9, false), 1);
        assert_eq!(order(&t), [0, 9, 1, 2]);
        assert_eq!(t.active(), 0);
        assert_eq!(t.open(8, true), 1);
        assert_eq!(*t.current(), 8);
    }

    #[test]
    fn closing_picks_a_neighbour() {
        let mut t = list(4);
        t.select(1);
        assert_eq!(t.close(1), Some(1));
        assert_eq!(*t.current(), 2);
        t.select(2);
        assert_eq!(t.close(2), Some(3));
        assert_eq!(*t.current(), 2);
        assert_eq!(t.close(0), Some(0));
        assert_eq!(*t.current(), 2);
        assert_eq!(t.close(0), None, "the last tab stays");
        assert_eq!(t.close(5), None);
    }

    #[test]
    fn take_may_empty_the_list() {
        let mut t = list(2);
        t.select(1);
        assert_eq!(t.take(1), Some(1));
        assert_eq!(t.active(), 0);
        assert_eq!(t.take(0), Some(0));
        assert!(t.is_empty());
    }

    #[test]
    fn reorder_keeps_the_active_tab() {
        let mut t = list(4);
        t.select(1);
        assert!(t.reorder(1, 3));
        assert_eq!(order(&t), [0, 2, 3, 1]);
        assert_eq!(*t.current(), 1);
        assert!(t.reorder(0, 2));
        assert_eq!(order(&t), [2, 3, 0, 1]);
        assert_eq!(*t.current(), 1);
        assert!(t.reorder(3, 0));
        assert_eq!(*t.current(), 1);
        assert_eq!(t.active(), 0);
        assert!(!t.reorder(0, 0));
        assert!(!t.reorder(0, 9));
    }

    #[test]
    fn cycles_both_ways() {
        let mut t = list(3);
        t.select(2);
        assert_eq!(t.next_index(), 0);
        t.select(0);
        assert_eq!(t.prev_index(), 2);
    }
}
