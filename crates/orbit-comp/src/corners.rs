// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Corners of the screen that do something when the pointer is pushed into
//! them (`[corners]` of `input.toml`).
//!
//! Only corners where the pointer stops count: where another screen goes on,
//! it would pass through all the time. A corner acts once and again only
//! after the pointer has left its surroundings.

use orbit_ipc::Action;
use orbit_settings::Corner;
use smithay::utils::{Logical, Point, Rectangle};
use tracing::{debug, warn};

use crate::state::Comp;

/// How close to both edges counts as in the corner.
const REACH: f64 = 2.0;
/// How far the pointer has to go before the corner acts again.
const AWAY: f64 = 40.0;

/// The point of a corner.
fn point(screen: Rectangle<i32, Logical>, corner: Corner) -> Point<f64, Logical> {
    let s = screen.to_f64();
    let (right, bottom) = (s.loc.x + s.size.w, s.loc.y + s.size.h);
    match corner {
        Corner::TopLeft => (s.loc.x, s.loc.y),
        Corner::TopRight => (right, s.loc.y),
        Corner::BottomLeft => (s.loc.x, bottom),
        Corner::BottomRight => (right, bottom),
    }
    .into()
}

/// Both coordinates closer than `reach`.
fn near(a: Point<f64, Logical>, b: Point<f64, Logical>, reach: f64) -> bool {
    (a.x - b.x).abs() <= reach && (a.y - b.y).abs() <= reach
}

/// The free corner of `screens` the pointer is in.
fn corner_at(
    screens: &[Rectangle<i32, Logical>],
    pos: Point<f64, Logical>,
) -> Option<(Corner, Point<f64, Logical>)> {
    let (corner, at) = screens.iter().find_map(|s| {
        Corner::ALL
            .into_iter()
            .map(|c| (c, point(*s, c)))
            .find(|(_, p)| near(*p, pos, REACH))
    })?;
    // One of the four quarters around a free corner is a screen.
    let covered = [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)]
        .into_iter()
        .filter(|(dx, dy)| {
            let p = at + Point::from((*dx, *dy));
            screens.iter().any(|s| s.to_f64().contains(p))
        })
        .count();
    (covered == 1).then_some((corner, at))
}

impl Comp {
    /// The pointer was moved to `pos` by its user.
    pub(crate) fn corner_motion(&mut self, pos: Point<f64, Logical>) {
        if let Some(at) = self.corner {
            if near(at, pos, AWAY) {
                return;
            }
            self.corner = None;
        }
        // Reaching for a corner with a button held is drawing or dragging.
        if self.buttons_down > 0
            || self.drag.is_some()
            || self.screenshots.selection.is_some()
            || self.lock.is_locked()
        {
            return;
        }
        let corners = &self.settings.input.corners;
        if Corner::ALL.iter().all(|c| corners.action(*c).is_none()) {
            return;
        }
        let screens: Vec<_> = self
            .space
            .outputs()
            .filter_map(|o| self.space.output_geometry(o))
            .collect();
        let Some((corner, at)) = corner_at(&screens, pos) else {
            return;
        };
        let Some(text) = corners.action(corner).map(str::to_owned) else {
            return;
        };
        // Games and films use the whole screen.
        if self.fullscreen_at(pos) {
            return;
        }
        self.corner = Some(at);
        debug!(?corner, action = text, "corner");
        let result = text
            .parse::<Action>()
            .map_err(|e| e.to_string())
            .and_then(|a| self.run_action(&a));
        if let Err(e) = result {
            warn!(action = text, "corner: {e}");
        }
    }

    fn fullscreen_at(&self, pos: Point<f64, Logical>) -> bool {
        self.space
            .output_under(pos)
            .next()
            .and_then(|o| self.workspaces.get(&o.name()))
            .is_some_and(|ws| ws.active().fullscreen_window().is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Logical> {
        Rectangle::new((x, y).into(), (w, h).into())
    }

    fn at(screens: &[Rectangle<i32, Logical>], x: f64, y: f64) -> Option<Corner> {
        corner_at(screens, (x, y).into()).map(|(c, _)| c)
    }

    #[test]
    fn one_screen_has_four_corners() {
        let s = [screen(0, 0, 800, 600)];
        assert_eq!(at(&s, 0.0, 0.0), Some(Corner::TopLeft));
        assert_eq!(at(&s, 799.0, 1.0), Some(Corner::TopRight));
        assert_eq!(at(&s, 0.5, 599.0), Some(Corner::BottomLeft));
        assert_eq!(at(&s, 799.0, 599.0), Some(Corner::BottomRight));
        assert_eq!(at(&s, 400.0, 0.0), None);
        assert_eq!(at(&s, 0.0, 10.0), None);
    }

    #[test]
    fn corners_between_screens_do_nothing() {
        let same = [screen(0, 0, 800, 600), screen(800, 0, 800, 600)];
        assert_eq!(at(&same, 799.0, 0.0), None);
        assert_eq!(at(&same, 800.0, 599.0), None);
        assert_eq!(at(&same, 0.0, 0.0), Some(Corner::TopLeft));
        assert_eq!(at(&same, 1599.0, 0.0), Some(Corner::TopRight));
        // The lower neighbour leaves a corner of the taller screen free.
        let lower = [screen(0, 0, 800, 600), screen(800, 200, 800, 600)];
        assert_eq!(at(&lower, 799.0, 0.0), Some(Corner::TopRight));
        assert_eq!(at(&lower, 799.0, 599.0), None);
    }
}
