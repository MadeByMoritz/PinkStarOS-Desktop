// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Swipes with three fingers that do something on the desktop. Those with
//! more fingers, which many touchpads cannot tell, go to the programs, as do
//! all if none is set up.

use pinkstar_ipc::Action;
use pinkstar_settings::{Gestures, Side};
use tracing::{debug, warn};

use crate::state::Comp;

/// How far the fingers have to go, in units of the pointer.
const FAR: f64 = 70.0;

/// The swipe going on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Swipe {
    fingers: u32,
    way: (f64, f64),
    /// One swipe does one thing.
    done: bool,
}

/// Whether swipes with so many fingers are ours.
fn taken(gestures: &Gestures, fingers: u32) -> bool {
    Side::ALL
        .iter()
        .any(|s| gestures.action(fingers, *s).is_some())
}

impl Swipe {
    fn new(fingers: u32) -> Self {
        Self {
            fingers,
            way: (0.0, 0.0),
            done: false,
        }
    }

    /// The side the fingers have gone to, the moment they are far enough.
    fn moved(&mut self, dx: f64, dy: f64) -> Option<Side> {
        if self.done {
            return None;
        }
        self.way.0 += dx;
        self.way.1 += dy;
        let (x, y) = self.way;
        if x.abs().max(y.abs()) < FAR {
            return None;
        }
        self.done = true;
        Some(if x.abs() >= y.abs() {
            if x < 0.0 {
                Side::Left
            } else {
                Side::Right
            }
        } else if y < 0.0 {
            Side::Up
        } else {
            Side::Down
        })
    }
}

impl Comp {
    /// Returns whether the swipe is ours; its other events follow then.
    pub(crate) fn swipe_begins(&mut self, fingers: u32) -> bool {
        let ours = !self.lock.is_locked() && taken(&self.settings.input.gestures, fingers);
        self.swipe = ours.then(|| Swipe::new(fingers));
        ours
    }

    pub(crate) fn swipe_moves(&mut self, dx: f64, dy: f64) -> bool {
        let Some(swipe) = &mut self.swipe else {
            return false;
        };
        let fingers = swipe.fingers;
        if let Some(side) = swipe.moved(dx, dy) {
            let text = self.settings.input.gestures.action(fingers, side);
            if let Some(text) = text.map(str::to_owned) {
                debug!(fingers, ?side, action = text, "swipe");
                let result = text
                    .parse::<Action>()
                    .map_err(|e| e.to_string())
                    .and_then(|a| self.run_action(&a));
                if let Err(e) = result {
                    warn!(action = text, "swipe: {e}");
                }
            }
        }
        true
    }

    pub(crate) fn swipe_ends(&mut self) -> bool {
        self.swipe.take().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_swipe_counts_once_and_goes_to_the_longer_side() {
        let mut s = Swipe::new(3);
        assert_eq!(s.moved(-30.0, 10.0), None);
        assert_eq!(s.moved(-45.0, 20.0), Some(Side::Left));
        assert_eq!(s.moved(-200.0, 0.0), None);
        assert_eq!(Swipe::new(3).moved(5.0, -90.0), Some(Side::Up));
        assert_eq!(Swipe::new(3).moved(5.0, 90.0), Some(Side::Down));
    }

    #[test]
    fn unused_fingers_belong_to_the_programs() {
        let mut g = Gestures::default();
        assert!(taken(&g, 3) && !taken(&g, 4));
        for side in Side::ALL {
            if let Some(a) = g.action_mut(3, side) {
                a.clear();
            }
        }
        assert!(!taken(&g, 3));
    }
}
