// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Back and forward of a tab. Each step remembers the selection and the
//! scroll position, so going back lands where the user left.

use std::ffi::OsString;

use crate::location::Location;

/// Steps kept in each direction.
const LIMIT: usize = 100;

#[derive(Debug, Clone, PartialEq)]
pub struct Visit {
    pub location: Location,
    pub selected: Vec<OsString>,
    pub scroll: f32,
}

impl Visit {
    pub fn new(location: Location) -> Self {
        Self {
            location,
            selected: Vec::new(),
            scroll: 0.0,
        }
    }
}

#[derive(Debug, Default)]
pub struct History {
    back: Vec<Visit>,
    forward: Vec<Visit>,
}

impl History {
    /// Leaving `current` for a new location: it becomes the step back and
    /// the forward steps are gone.
    pub fn push(&mut self, current: Visit) {
        if self.back.last().map(|v| &v.location) != Some(&current.location) {
            self.back.push(current);
        } else if let Some(last) = self.back.last_mut() {
            *last = current;
        }
        if self.back.len() > LIMIT {
            self.back.remove(0);
        }
        self.forward.clear();
    }

    pub fn back(&mut self, current: Visit) -> Option<Visit> {
        let to = self.back.pop()?;
        self.forward.push(current);
        Some(to)
    }

    pub fn forward(&mut self, current: Visit) -> Option<Visit> {
        let to = self.forward.pop()?;
        self.back.push(current);
        Some(to)
    }

    pub fn can_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    /// The step back of a location that no longer exists is skipped.
    pub fn forget(&mut self, location: &Location) {
        self.back.retain(|v| &v.location != location);
        self.forward.retain(|v| &v.location != location);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn at(p: &str) -> Visit {
        Visit::new(Location::Dir(PathBuf::from(p)))
    }

    #[test]
    fn back_and_forward_walk_the_steps() {
        let mut h = History::default();
        assert!(!h.can_back() && !h.can_forward());
        h.push(at("/a"));
        h.push(at("/b"));
        let back = h.back(at("/c"));
        assert_eq!(back, Some(at("/b")));
        assert!(h.can_forward());
        assert_eq!(h.back(at("/b")), Some(at("/a")));
        assert_eq!(h.back(at("/a")), None);
        assert_eq!(h.forward(at("/a")), Some(at("/b")));
        assert_eq!(h.forward(at("/b")), Some(at("/c")));
        assert!(!h.can_forward());
    }

    #[test]
    fn a_new_step_drops_forward() {
        let mut h = History::default();
        h.push(at("/a"));
        h.back(at("/b"));
        h.push(at("/a"));
        assert!(!h.can_forward());
    }

    #[test]
    fn remembers_selection_and_scroll() {
        let mut h = History::default();
        let mut v = at("/a");
        v.selected = vec![OsString::from("x")];
        v.scroll = 120.0;
        h.push(v.clone());
        assert_eq!(h.back(at("/b")), Some(v));
    }

    #[test]
    fn repeated_locations_collapse_and_forget_works() {
        let mut h = History::default();
        h.push(at("/a"));
        h.push(at("/a"));
        h.push(at("/b"));
        h.forget(&Location::Dir(PathBuf::from("/b")));
        assert_eq!(h.back(at("/c")), Some(at("/a")));
        assert_eq!(h.back(at("/a")), None);
    }

    #[test]
    fn keeps_at_most_the_limit() {
        let mut h = History::default();
        for i in 0..LIMIT + 10 {
            h.push(at(&format!("/{i}")));
        }
        let mut n = 0;
        let mut cur = at("/x");
        while let Some(v) = h.back(cur) {
            cur = v;
            n += 1;
        }
        assert_eq!(n, LIMIT);
    }
}
