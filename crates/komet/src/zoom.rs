// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Zooming with the wheel: Super or Ctrl plus wheel or two-finger
//! scrolling changes the font size in small steps.
//!
//! Nothing here knows about terminals. The type turns scroll events into
//! size changes in points and could serve any program of the desktop
//! that scales its content.

use pinkstar_kit::event::{Modifiers, ScrollDelta};

/// Points one wheel notch changes the size by.
pub const POINTS_PER_NOTCH: f32 = 0.5;
/// Touchpad distance in logical pixels for one point.
pub const PIXELS_PER_POINT: f32 = 48.0;
/// Changes are reported in multiples of this, so sizes stay on a small
/// set of values and fingers resting on the pad do not make the text
/// shimmer.
pub const QUANTUM: f32 = 0.25;

/// Whether a scroll with these modifiers zooms instead of scrolling.
pub fn zooms(mods: Modifiers) -> bool {
    (mods.logo || mods.ctrl) && !mods.alt
}

/// Collects scroll input and hands out size changes.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ZoomWheel {
    rest: f32,
}

impl ZoomWheel {
    /// Points to add to the font size for this event (negative shrinks).
    /// Scrolling up enlarges, like in browsers and editors.
    pub fn feed(&mut self, delta: ScrollDelta) -> f32 {
        let points = match delta {
            ScrollDelta::Lines { y, .. } => -y * POINTS_PER_NOTCH,
            ScrollDelta::Pixels { y, .. } => -y / PIXELS_PER_POINT,
        };
        if !points.is_finite() {
            return 0.0;
        }
        let total = self.rest + points;
        let steps = (total / QUANTUM).trunc();
        self.rest = total - steps * QUANTUM;
        steps * QUANTUM
    }

    /// Forgets a started step, when the modifier is released.
    pub fn reset(&mut self) {
        self.rest = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifiers_that_zoom() {
        assert!(zooms(Modifiers {
            logo: true,
            ..Modifiers::NONE
        }));
        assert!(zooms(Modifiers::CTRL));
        assert!(zooms(Modifiers {
            logo: true,
            shift: true,
            ..Modifiers::NONE
        }));
        assert!(!zooms(Modifiers::NONE));
        assert!(!zooms(Modifiers::SHIFT));
        assert!(!zooms(Modifiers {
            ctrl: true,
            alt: true,
            ..Modifiers::NONE
        }));
    }

    #[test]
    fn wheel_up_enlarges_by_half_a_point() {
        let mut z = ZoomWheel::default();
        assert_eq!(z.feed(ScrollDelta::Lines { x: 0.0, y: -1.0 }), 0.5);
        assert_eq!(z.feed(ScrollDelta::Lines { x: 0.0, y: 2.0 }), -1.0);
    }

    #[test]
    fn small_movements_add_up_to_quarter_points() {
        let mut z = ZoomWheel::default();
        let mut total = 0.0;
        for _ in 0..24 {
            let step = z.feed(ScrollDelta::Pixels { x: 0.0, y: -2.0 });
            assert!(step == 0.0 || step == QUANTUM);
            total += step;
        }
        // 48 px are one point.
        assert_eq!(total, 1.0);
        // High-resolution wheels report parts of a notch.
        let mut z = ZoomWheel::default();
        assert_eq!(z.feed(ScrollDelta::Lines { x: 0.0, y: -0.25 }), 0.0);
        assert_eq!(z.feed(ScrollDelta::Lines { x: 0.0, y: -0.25 }), 0.25);
    }

    #[test]
    fn reset_drops_the_remainder() {
        let mut z = ZoomWheel::default();
        z.feed(ScrollDelta::Pixels { x: 0.0, y: -10.0 });
        z.reset();
        assert_eq!(z.feed(ScrollDelta::Pixels { x: 0.0, y: -10.0 }), 0.0);
    }
}
