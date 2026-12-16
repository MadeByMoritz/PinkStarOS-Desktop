// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Window layout without any dependency on Smithay.
//!
//! Each output has nine desktops ([`Workspace`]); each desktop has a binary
//! tiling tree, a floating layer and the minimised, maximised and fullscreen
//! state ([`Desktop`]). Windows are opaque handles (`W`), the compositor maps
//! them to real surfaces. Everything here is plain data and fully unit tested.

mod desktop;
mod geometry;
mod tree;

pub use desktop::{Desktop, Mode, Placement, Workspace, DESKTOP_COUNT};
pub use geometry::Rect;
pub use tree::{Axis, Divider, Minimums, NodePath, Tree};

pub use pinkstar_ipc::Direction;

/// Bound for window handles.
pub trait WindowHandle: Copy + Eq + std::hash::Hash + std::fmt::Debug {}

impl<T: Copy + Eq + std::hash::Hash + std::fmt::Debug> WindowHandle for T {}

/// Pick the nearest rectangle in `dir` as seen from `from`.
///
/// Candidates that overlap `from` on the perpendicular axis win over those
/// that do not; among them the smallest gap wins, then the smallest offset of
/// the centres.
pub fn neighbor<W: WindowHandle>(
    from: Rect,
    dir: Direction,
    candidates: &[(W, Rect)],
) -> Option<W> {
    let (fx, fy) = from.center();
    let mut best: Option<(bool, i64, i64, W)> = None;
    for &(w, r) in candidates {
        if r == from {
            continue;
        }
        let (cx, cy) = r.center();
        let (in_half_plane, distance, perpendicular, overlap) = match dir {
            Direction::Left => (
                cx < fx && r.x < from.x,
                from.x - r.right(),
                (cy - fy).abs(),
                r.overlaps_y(&from),
            ),
            Direction::Right => (
                cx > fx && r.right() > from.right(),
                r.x - from.right(),
                (cy - fy).abs(),
                r.overlaps_y(&from),
            ),
            Direction::Up => (
                cy < fy && r.y < from.y,
                from.y - r.bottom(),
                (cx - fx).abs(),
                r.overlaps_x(&from),
            ),
            Direction::Down => (
                cy > fy && r.bottom() > from.bottom(),
                r.y - from.bottom(),
                (cx - fx).abs(),
                r.overlaps_x(&from),
            ),
        };
        if !in_half_plane {
            continue;
        }
        let key = (
            !overlap,
            i64::from(distance.max(0)),
            i64::from(perpendicular),
            w,
        );
        let better = match &best {
            None => true,
            Some((o, d, p, _)) => (key.0, key.1, key.2) < (*o, *d, *p),
        };
        if better {
            best = Some(key);
        }
    }
    best.map(|(_, _, _, w)| w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neighbor_prefers_overlapping_windows() {
        let from = Rect::new(500, 0, 100, 100);
        let candidates = [
            (1, Rect::new(0, 0, 100, 100)),
            (2, Rect::new(300, 400, 100, 100)),
            (3, Rect::new(500, 200, 100, 100)),
        ];
        assert_eq!(neighbor(from, Direction::Left, &candidates), Some(1));
        assert_eq!(neighbor(from, Direction::Down, &candidates), Some(3));
        assert_eq!(neighbor(from, Direction::Right, &candidates), None);
        assert_eq!(neighbor(from, Direction::Up, &candidates), None);
    }

    #[test]
    fn neighbor_falls_back_to_half_plane() {
        let from = Rect::new(500, 0, 100, 100);
        let candidates = [(7, Rect::new(0, 400, 100, 100))];
        assert_eq!(neighbor(from, Direction::Left, &candidates), Some(7));
        assert_eq!(neighbor(from, Direction::Down, &candidates), Some(7));
    }
}
