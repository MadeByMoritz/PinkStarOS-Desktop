// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The bar that hides: where it is between the edge of the screen and
//! behind it, and when it goes which way.

use std::time::{Duration, Instant};

use crate::ui::common::{BAR_HEIGHT, PANEL_HEIGHT};

/// What stays at the edge, to be met by the pointer.
const LEFT_OVER: f32 = 2.0;
/// The pointer may leave for a moment.
const PATIENCE: Duration = Duration::from_millis(500);
const SLIDE: Duration = Duration::from_millis(160);
const STEP: Duration = Duration::from_millis(12);

/// Where the bar is: the space it keeps free and how far it is pushed over
/// the edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub exclusive: i32,
    pub margin: i32,
}

impl Place {
    const SHOWN: Self = Self {
        exclusive: BAR_HEIGHT as i32,
        margin: 0,
    };
}

#[derive(Debug)]
pub struct Hiding {
    on: bool,
    inside: bool,
    /// The pointer left at this time.
    left: Option<Instant>,
    /// From 0, in sight, to 1, behind the edge.
    out: f32,
    moving: Option<(Instant, f32, f32)>,
    told: Place,
}

impl Default for Hiding {
    fn default() -> Self {
        Self {
            on: false,
            inside: false,
            left: None,
            out: 0.0,
            moving: None,
            told: Place::SHOWN,
        }
    }
}

impl Hiding {
    pub fn set(&mut self, on: bool, now: Instant) {
        if on != self.on {
            self.on = on;
            self.left = on.then_some(now);
            if !on {
                self.out = 0.0;
                self.moving = None;
            }
        }
    }

    /// The bar is a new surface, which starts in sight.
    pub fn renewed(&mut self, now: Instant) {
        self.told = Place::SHOWN;
        self.out = 0.0;
        self.moving = None;
        self.left = self.on.then_some(now);
    }

    pub fn hover(&mut self, inside: bool, now: Instant) {
        self.inside = inside;
        self.left = (!inside).then_some(now);
    }

    fn go(&mut self, to: f32, now: Instant, animate: bool) {
        let target = self.moving.map_or(self.out, |(_, _, to)| to);
        if target == to {
            return;
        }
        if animate {
            self.moving = Some((now, self.out, to));
        } else {
            self.moving = None;
            self.out = to;
        }
    }

    /// One step; `busy` while something of the bar is open. Returns a new
    /// place, if it changed, and when to ask again.
    pub fn step(
        &mut self,
        now: Instant,
        busy: bool,
        animate: bool,
    ) -> (Option<Place>, Option<Duration>) {
        let mut again = None;
        if self.on {
            if self.inside || busy {
                self.go(0.0, now, animate);
                if !self.inside {
                    // Nobody tells when the last menu closes.
                    again = Some(PATIENCE);
                }
            } else if let Some(left) = self.left {
                let gone = now.saturating_duration_since(left);
                if gone >= PATIENCE {
                    self.left = None;
                    self.go(1.0, now, animate);
                } else {
                    again = Some(PATIENCE - gone);
                }
            } else {
                self.go(1.0, now, animate);
            }
        }
        if let Some((start, from, to)) = self.moving {
            let t = now.saturating_duration_since(start).as_secs_f32() / SLIDE.as_secs_f32();
            let t = t.min(1.0);
            self.out = from + (to - from) * orbit_kit::theme::ease_out(t);
            if t >= 1.0 {
                self.out = to;
                self.moving = None;
            } else {
                again = Some(STEP);
            }
        }
        let place = if self.on {
            Place {
                exclusive: 0,
                margin: -((PANEL_HEIGHT - LEFT_OVER) * self.out).round() as i32,
            }
        } else {
            Place::SHOWN
        };
        let changed = (place != self.told).then_some(place);
        self.told = place;
        (changed, again)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_waits_hides_and_comes_back() {
        let mut h = Hiding::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert_eq!(h.step(start, false, false), (None, None));
        h.set(true, start);
        // Windows get the space at once, the bar stays a moment.
        let (place, again) = h.step(start, false, false);
        let free = Place {
            exclusive: 0,
            margin: 0,
        };
        assert_eq!((place, again), (Some(free), Some(PATIENCE)));
        let (place, again) = h.step(at(600), false, false);
        assert_eq!(place.map(|p| p.margin), Some(-44));
        assert_eq!(again, None, "nothing to do while it is hidden");
        h.hover(true, at(700));
        assert_eq!(h.step(at(700), false, false).0, Some(free));
        // A menu keeps it, also without the pointer.
        h.hover(false, at(800));
        assert_eq!(h.step(at(2000), true, false), (None, Some(PATIENCE)));
        assert!(h.step(at(2500), false, false).0.is_some());
        h.set(false, at(2600));
        assert_eq!(h.step(at(2600), false, false), (Some(Place::SHOWN), None));
    }

    #[test]
    fn it_slides() {
        let mut h = Hiding::default();
        let start = Instant::now();
        h.set(true, start);
        h.step(start, false, true);
        let gone = start + PATIENCE;
        assert_eq!(h.step(gone, false, true).1, Some(STEP));
        let (half, _) = h.step(gone + SLIDE / 2, false, true);
        let margin = half.map_or(0, |p| p.margin);
        assert!(margin < -10 && margin > -44, "{margin}");
        assert_eq!(
            h.step(gone + SLIDE, false, true).0.map(|p| p.margin),
            Some(-44)
        );
    }
}
