// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Placement of popup surfaces.
//!
//! The kit places every popup itself; the positioner tells the compositor
//! the same place, expressed relative to the anchor so that a compositor
//! that keeps popups on screen flips and slides them the way the kit would.
//! Popups of layer surfaces are not moved by every compositor, so for them
//! the kit gets the output area as bounds and places them on screen itself.

use crate::geom::{Point, Rect, Size};
use crate::Placement;

/// Anchor edge or gravity direction of a positioner; the values match
/// `xdg_positioner.anchor` and `xdg_positioner.gravity`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Edge {
    None,
    TopLeft,
    BottomLeft,
    TopRight,
    BottomRight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Adjust {
    pub flip_x: bool,
    pub flip_y: bool,
    pub slide_x: bool,
    pub slide_y: bool,
}

/// Everything an `xdg_positioner` needs, in logical surface coordinates
/// relative to the window geometry of the parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Spec {
    pub size: (i32, i32),
    pub anchor_rect: (i32, i32, i32, i32),
    pub anchor: Edge,
    pub gravity: Edge,
    pub offset: (i32, i32),
    pub adjust: Adjust,
}

/// Positioner for a popup the kit placed at `rect` (window coordinates);
/// `parent` is the window geometry of the parent surface in window
/// coordinates.
pub(super) fn spec(placement: Placement, rect: Rect, parent: Rect) -> Spec {
    let pw = (parent.w.round() as i32).max(1);
    let ph = (parent.h.round() as i32).max(1);
    let to_parent = |r: Rect| r.translate(-parent.x, -parent.y);
    let r = to_parent(rect);
    let (rx, ry) = (r.x.round() as i32, r.y.round() as i32);
    let (rw, rh) = ((r.w.round() as i32).max(1), (r.h.round() as i32).max(1));
    let size = (rw, rh);
    match placement {
        Placement::Below(a) => {
            let (ax, ay, aw, ah) = clamp_anchor(to_parent(a), pw, ph);
            let below = rect.y >= a.bottom() - 0.5;
            let (anchor, gravity, offset) = if below {
                (
                    Edge::BottomLeft,
                    Edge::BottomRight,
                    (rx - ax, ry - (ay + ah)),
                )
            } else {
                (Edge::TopLeft, Edge::TopRight, (rx - ax, ry + rh - ay))
            };
            Spec {
                size,
                anchor_rect: (ax, ay, aw, ah),
                anchor,
                gravity,
                offset,
                adjust: Adjust {
                    flip_y: true,
                    slide_x: true,
                    slide_y: true,
                    ..Adjust::default()
                },
            }
        }
        Placement::RightOf(a) => {
            let (ax, ay, aw, ah) = clamp_anchor(to_parent(a), pw, ph);
            let right = rect.x >= a.right() - 0.5;
            let (anchor, gravity, offset) = if right {
                (Edge::TopRight, Edge::BottomRight, (rx - (ax + aw), ry - ay))
            } else {
                (Edge::TopLeft, Edge::BottomLeft, (rx + rw - ax, ry - ay))
            };
            Spec {
                size,
                anchor_rect: (ax, ay, aw, ah),
                anchor,
                gravity,
                offset,
                adjust: Adjust {
                    flip_x: true,
                    slide_x: true,
                    slide_y: true,
                    ..Adjust::default()
                },
            }
        }
        Placement::At(p) => {
            let point = Rect::new(p.x, p.y, 1.0, 1.0);
            let (ax, ay, aw, ah) = clamp_anchor(to_parent(point), pw, ph);
            let right = rect.x >= p.x - 0.5;
            let down = rect.y >= p.y - 0.5;
            let gravity = match (right, down) {
                (true, true) => Edge::BottomRight,
                (false, true) => Edge::BottomLeft,
                (true, false) => Edge::TopRight,
                (false, false) => Edge::TopLeft,
            };
            let dx = if right { rx - ax } else { rx + rw - ax };
            let dy = if down { ry - ay } else { ry + rh - ay };
            Spec {
                size,
                anchor_rect: (ax, ay, aw, ah),
                anchor: Edge::TopLeft,
                gravity,
                offset: (dx, dy),
                adjust: Adjust {
                    flip_x: true,
                    flip_y: true,
                    slide_x: true,
                    slide_y: true,
                },
            }
        }
        Placement::Center => Spec {
            size,
            anchor_rect: (0, 0, pw, ph),
            anchor: Edge::None,
            gravity: Edge::None,
            // Centred gravity puts the middle of the popup on the middle of
            // the anchor rectangle, both rounded down.
            offset: (rx - (pw / 2 - rw / 2), ry - (ph / 2 - rh / 2)),
            adjust: Adjust {
                slide_x: true,
                slide_y: true,
                ..Adjust::default()
            },
        },
    }
}

/// The anchor rectangle has to lie inside the parent's window geometry;
/// anchors at or beyond the edge (a context menu at the last pixel) are
/// pulled in, the offset then makes up for it.
fn clamp_anchor(a: Rect, pw: i32, ph: i32) -> (i32, i32, i32, i32) {
    let x0 = (a.x.round() as i32).clamp(0, pw - 1);
    let y0 = (a.y.round() as i32).clamp(0, ph - 1);
    let x1 = (a.right().round() as i32).clamp(x0 + 1, pw);
    let y1 = (a.bottom().round() as i32).clamp(y0 + 1, ph);
    (x0, y0, x1 - x0, y1 - y0)
}

/// Content origin in window coordinates of a popup the compositor put at
/// `position` relative to its parent's window geometry.
pub(super) fn configured_origin(parent: Rect, position: (i32, i32)) -> Point {
    Point::new(parent.x + position.0 as f32, parent.y + position.1 as f32)
}

/// Edges a layer surface is anchored to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Edges {
    pub top: bool,
    pub bottom: bool,
    pub left: bool,
    pub right: bool,
}

/// Distance of a layer surface from the edges it is anchored to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Margins {
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub left: i32,
}

/// The output area in coordinates of a layer surface of `size`, which the
/// compositor put on an output of `output` size following its anchors:
/// at an anchored edge, or centred when anchored to both or neither.
pub(super) fn layer_bounds(output: Size, size: Size, anchor: Edges, margin: Margins) -> Rect {
    let along = |start: bool, end: bool, avail: f32, len: f32, m0: i32, m1: i32| match (start, end)
    {
        (true, false) => m0 as f32,
        (false, true) => avail - len - m1 as f32,
        _ => ((avail - len) / 2.0).round(),
    };
    let x = along(
        anchor.left,
        anchor.right,
        output.w,
        size.w,
        margin.left,
        margin.right,
    );
    let y = along(
        anchor.top,
        anchor.bottom,
        output.h,
        size.h,
        margin.top,
        margin.bottom,
    );
    Rect::new(-x, -y, output.w, output.h)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Rect = Rect::new(0.0, 0.0, 400.0, 300.0);

    #[test]
    fn dropdown_below_its_anchor() {
        let a = Rect::new(20.0, 40.0, 100.0, 24.0);
        let s = spec(
            Placement::Below(a),
            Rect::new(20.0, 64.0, 120.0, 80.0),
            WINDOW,
        );
        assert_eq!(s.size, (120, 80));
        assert_eq!(s.anchor_rect, (20, 40, 100, 24));
        assert_eq!((s.anchor, s.gravity), (Edge::BottomLeft, Edge::BottomRight));
        assert_eq!(s.offset, (0, 0));
        assert!(s.adjust.flip_y && s.adjust.slide_x && !s.adjust.flip_x);
    }

    #[test]
    fn dropdown_the_kit_flipped_opens_upwards() {
        // A start menu of a bar at the bottom: the kit put it above.
        let a = Rect::new(4.0, 4.0, 80.0, 32.0);
        let s = spec(
            Placement::Below(a),
            Rect::new(4.0, -196.0, 200.0, 200.0),
            Rect::new(0.0, 0.0, 1280.0, 40.0),
        );
        assert_eq!((s.anchor, s.gravity), (Edge::TopLeft, Edge::TopRight));
        assert_eq!(s.offset, (0, 0));
    }

    #[test]
    fn submenu_beside_its_entry_relative_to_the_parent_popup() {
        let parent = Rect::new(100.0, 50.0, 160.0, 200.0);
        let entry = Rect::new(104.0, 80.0, 152.0, 24.0);
        let s = spec(
            Placement::RightOf(entry),
            Rect::new(256.0, 76.0, 140.0, 100.0),
            parent,
        );
        assert_eq!(s.anchor_rect, (4, 30, 152, 24));
        assert_eq!((s.anchor, s.gravity), (Edge::TopRight, Edge::BottomRight));
        assert_eq!(s.offset, (0, -4));
        let left = spec(
            Placement::RightOf(entry),
            Rect::new(-36.0, 80.0, 140.0, 100.0),
            parent,
        );
        assert_eq!(
            (left.anchor, left.gravity),
            (Edge::TopLeft, Edge::BottomLeft)
        );
        assert_eq!(left.offset, (0, 0));
    }

    #[test]
    fn context_menu_at_the_edge_keeps_its_place() {
        // Pointer at the last pixel: the anchor is pulled inside, the
        // offset keeps the menu where the kit wanted it.
        let s = spec(
            Placement::At(Point::new(400.0, 300.0)),
            Rect::new(400.0, 300.0, 100.0, 60.0),
            WINDOW,
        );
        assert_eq!(s.anchor_rect, (399, 299, 1, 1));
        assert_eq!(s.gravity, Edge::BottomRight);
        assert_eq!(s.offset, (1, 1));
        // Flipped by the kit to the upper left of the point.
        let s = spec(
            Placement::At(Point::new(390.0, 290.0)),
            Rect::new(290.0, 230.0, 100.0, 60.0),
            WINDOW,
        );
        assert_eq!(s.gravity, Edge::TopLeft);
        assert_eq!(s.offset, (0, 0));
        assert!(s.adjust.flip_x && s.adjust.flip_y);
    }

    #[test]
    fn message_box_in_the_middle() {
        let s = spec(
            Placement::Center,
            Rect::new(100.0, 90.0, 200.0, 120.0),
            WINDOW,
        );
        assert_eq!(s.anchor_rect, (0, 0, 400, 300));
        assert_eq!((s.anchor, s.gravity), (Edge::None, Edge::None));
        assert_eq!(s.offset, (0, 0));
    }

    #[test]
    fn configured_position_is_relative_to_the_parent() {
        let parent = Rect::new(100.0, 50.0, 160.0, 200.0);
        assert_eq!(
            configured_origin(parent, (156, 26)),
            Point::new(256.0, 76.0)
        );
    }

    #[test]
    fn layer_bounds_follow_the_anchors() {
        let out = Size::new(1280.0, 800.0);
        let bar = Edges {
            bottom: true,
            left: true,
            right: true,
            ..Edges::default()
        };
        let b = layer_bounds(out, Size::new(1280.0, 40.0), bar, Margins::default());
        assert_eq!(b, Rect::new(0.0, -760.0, 1280.0, 800.0));
        let corner = Edges {
            top: true,
            right: true,
            ..Edges::default()
        };
        let m = Margins {
            top: 8,
            right: 12,
            ..Margins::default()
        };
        let b = layer_bounds(out, Size::new(300.0, 100.0), corner, m);
        assert_eq!(b, Rect::new(-968.0, -8.0, 1280.0, 800.0));
        let b = layer_bounds(out, Size::new(400.0, 200.0), Edges::default(), m);
        assert_eq!(b, Rect::new(-440.0, -300.0, 1280.0, 800.0));
    }
}
