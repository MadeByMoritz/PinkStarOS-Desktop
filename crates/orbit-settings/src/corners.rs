// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `[corners]` of `input.toml`: what happens when the pointer is pushed into
//! a corner of the screen.

use orbit_i18n::mark;
use serde::{Deserialize, Serialize};

/// Actions of the corners, as for shortcuts; empty means none. All are off
/// at first, since a corner is easily reached by accident.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Corners {
    pub top_left: String,
    pub top_right: String,
    pub bottom_left: String,
    pub bottom_right: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    pub const ALL: [Corner; 4] = [
        Corner::TopLeft,
        Corner::TopRight,
        Corner::BottomLeft,
        Corner::BottomRight,
    ];
}

impl Corners {
    pub fn action(&self, corner: Corner) -> Option<&str> {
        let text = match corner {
            Corner::TopLeft => &self.top_left,
            Corner::TopRight => &self.top_right,
            Corner::BottomLeft => &self.bottom_left,
            Corner::BottomRight => &self.bottom_right,
        };
        (!text.trim().is_empty()).then_some(text.as_str())
    }

    pub fn action_mut(&mut self, corner: Corner) -> &mut String {
        match corner {
            Corner::TopLeft => &mut self.top_left,
            Corner::TopRight => &mut self.top_right,
            Corner::BottomLeft => &mut self.bottom_left,
            Corner::BottomRight => &mut self.bottom_right,
        }
    }
}

pub(crate) const CORNERS_DOCS: &[(&str, &str)] = &[(
    "top_left",
    mark("Was geschieht, wenn der Zeiger in eine Ecke des Bildschirms stößt. Aktionen wie\nbei den Tastenkürzeln in compositor.toml, leer schaltet ab."),
)];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_corner_has_its_place_and_starts_empty() {
        let mut c = Corners::default();
        for corner in Corner::ALL {
            assert_eq!(c.action(corner), None);
        }
        for corner in Corner::ALL {
            *c.action_mut(corner) = format!("{corner:?}");
        }
        for corner in Corner::ALL {
            assert_eq!(c.action(corner), Some(format!("{corner:?}").as_str()));
        }
    }
}
