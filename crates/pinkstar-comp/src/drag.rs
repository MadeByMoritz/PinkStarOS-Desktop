// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Moving and resizing windows with the mouse.
//!
//! Floating windows follow the pointer. Tiled windows stay in place while a
//! preview shows where they would land: next to another tile, swapped with
//! it, or floating when dragged out. Resizing a tile moves the split line
//! next to the dragged edge.

use pinkstar_ipc::Direction;
use smithay::input::pointer::{CursorIcon, CursorImageStatus};
use smithay::utils::{Logical, Point};

use crate::layout::{Axis, Rect};
use crate::state::{Comp, WinId};

/// Pointer travel before a press on a title bar becomes a drag.
const DRAG_THRESHOLD: f64 = 6.0;
/// Smallest frame a window can be resized to.
const MIN_SIZE: (i32, i32) = (160, 100);
/// Width of the resize handles along the frame edges.
pub const EDGE_GRIP: i32 = 8;

/// Edges taking part in a resize.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Edges {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
}

impl Edges {
    pub fn any(&self) -> bool {
        self.left || self.right || self.top || self.bottom
    }

    /// Edges near a point on (or just outside) a frame.
    pub fn at(frame: Rect, x: f64, y: f64) -> Edges {
        let g = f64::from(EDGE_GRIP);
        Edges {
            left: x < f64::from(frame.x) + g,
            right: x >= f64::from(frame.right()) - g,
            top: y < f64::from(frame.y) + 4.0,
            bottom: y >= f64::from(frame.bottom()) - g,
        }
    }

    /// The corner closest to a point, for Super + right drag.
    pub fn nearest_corner(frame: Rect, x: f64, y: f64) -> Edges {
        let (cx, cy) = frame.center();
        Edges {
            left: x < f64::from(cx),
            right: x >= f64::from(cx),
            top: y < f64::from(cy),
            bottom: y >= f64::from(cy),
        }
    }

    pub fn cursor(&self) -> CursorIcon {
        match (self.left, self.right, self.top, self.bottom) {
            (true, _, true, _) => CursorIcon::NwResize,
            (_, true, true, _) => CursorIcon::NeResize,
            (true, _, _, true) => CursorIcon::SwResize,
            (_, true, _, true) => CursorIcon::SeResize,
            (true, _, _, _) => CursorIcon::WResize,
            (_, true, _, _) => CursorIcon::EResize,
            (_, _, true, _) => CursorIcon::NResize,
            _ => CursorIcon::SResize,
        }
    }

    /// Apply a pointer delta to a frame, which keeps at least the size
    /// `least` its program works with.
    pub fn resize(&self, start: Rect, dx: i32, dy: i32, least: (i32, i32)) -> Rect {
        let least = (least.0.max(MIN_SIZE.0), least.1.max(MIN_SIZE.1));
        let mut r = start;
        if self.left {
            let w = (start.w - dx).max(least.0);
            r.x = start.right() - w;
            r.w = w;
        }
        if self.right {
            r.w = (start.w + dx).max(least.0);
        }
        if self.top {
            let h = (start.h - dy).max(least.1);
            r.y = start.bottom() - h;
            r.h = h;
        }
        if self.bottom {
            r.h = (start.h + dy).max(least.1);
        }
        r
    }
}

/// Where a dragged window lands on release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropTarget {
    Beside(WinId, Direction),
    Swap(WinId),
    Float(Rect),
}

/// The drop zone of a point over a tile: the outer quarters insert next to
/// it, the middle swaps. Floating windows only use the outer zones.
pub fn zone(tile: Rect, x: f64, y: f64, allow_swap: bool) -> Option<(Option<Direction>, Rect)> {
    let fx = (x - f64::from(tile.x)) / f64::from(tile.w.max(1));
    let fy = (y - f64::from(tile.y)) / f64::from(tile.h.max(1));
    let half_w = tile.w / 2;
    let half_h = tile.h / 2;
    let candidates = [
        (
            fx,
            Direction::Left,
            Rect::new(tile.x, tile.y, half_w, tile.h),
        ),
        (
            1.0 - fx,
            Direction::Right,
            Rect::new(tile.x + half_w, tile.y, tile.w - half_w, tile.h),
        ),
        (fy, Direction::Up, Rect::new(tile.x, tile.y, tile.w, half_h)),
        (
            1.0 - fy,
            Direction::Down,
            Rect::new(tile.x, tile.y + half_h, tile.w, tile.h - half_h),
        ),
    ];
    let (closest, dir, rect) = candidates.into_iter().min_by(|a, b| a.0.total_cmp(&b.0))?;
    if closest < 0.25 {
        Some((Some(dir), rect))
    } else if allow_swap {
        Some((None, tile))
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Drag {
    Move {
        window: WinId,
        /// Pointer position relative to the frame origin at the start.
        grab: (f64, f64),
        start: Point<f64, Logical>,
        started: bool,
        target: Option<DropTarget>,
    },
    Resize {
        window: WinId,
        edges: Edges,
        start: Point<f64, Logical>,
        frame: Rect,
    },
}

impl Drag {
    pub fn window(&self) -> WinId {
        match self {
            Drag::Move { window, .. } | Drag::Resize { window, .. } => *window,
        }
    }
}

impl Comp {
    fn frame_of(&self, id: WinId) -> Option<Rect> {
        self.windows
            .get(&id)
            .and_then(|i| i.frame)
            .map(|(f, _, _)| f)
    }

    pub fn start_move(&mut self, id: WinId, pos: Point<f64, Logical>, immediate: bool) {
        let Some(frame) = self.frame_of(id) else {
            return;
        };
        self.drag = Some(Drag::Move {
            window: id,
            grab: (pos.x - f64::from(frame.x), pos.y - f64::from(frame.y)),
            start: pos,
            started: immediate,
            target: None,
        });
    }

    pub fn start_resize(&mut self, id: WinId, edges: Edges, pos: Point<f64, Logical>) {
        let Some(frame) = self.frame_of(id) else {
            return;
        };
        if !edges.any() {
            return;
        }
        self.drag = Some(Drag::Resize {
            window: id,
            edges,
            start: pos,
            frame,
        });
        self.set_cursor_icon(Some(edges.cursor()));
    }

    /// Show a resize cursor over frame edges, the default elsewhere.
    pub fn set_cursor_icon(&mut self, icon: Option<CursorIcon>) {
        let wanted = icon.unwrap_or(CursorIcon::Default);
        let current = match &self.cursor_status {
            CursorImageStatus::Named(i) => Some(*i),
            _ => None,
        };
        // Only replace named cursors: a client surface cursor belongs to the
        // client under the pointer, which is not a frame.
        if current != Some(wanted) && (current.is_some() || icon.is_some()) {
            self.cursor_status = CursorImageStatus::Named(wanted);
            self.redraw_pointer_outputs();
        }
    }

    fn tiling_context(&self, id: WinId) -> Option<(String, usize, Rect)> {
        let info = self.windows.get(&id)?;
        let output = self.output_by_name(&info.output)?;
        let work = self.work_area(&output)?;
        let index = self.workspaces.get(&info.output)?.find(id)?;
        Some((info.output.clone(), index, work))
    }

    /// Update a running drag for a new pointer position.
    pub fn drag_motion(&mut self, pos: Point<f64, Logical>) {
        let Some(drag) = self.drag else {
            return;
        };
        match drag {
            Drag::Move {
                window,
                grab,
                start,
                started,
                ..
            } => {
                let moved = (pos.x - start.x).hypot(pos.y - start.y);
                if !started && moved < DRAG_THRESHOLD {
                    return;
                }
                let target = self.move_to(window, pos, grab);
                self.drag = Some(Drag::Move {
                    window,
                    grab,
                    start,
                    started: true,
                    target,
                });
            }
            Drag::Resize {
                window,
                edges,
                start,
                frame,
            } => {
                let dx = (pos.x - start.x).round() as i32;
                let dy = (pos.y - start.y).round() as i32;
                self.resize_to(window, edges, frame, dx, dy, pos);
            }
        }
    }

    fn move_to(
        &mut self,
        id: WinId,
        pos: Point<f64, Logical>,
        grab: (f64, f64),
    ) -> Option<DropTarget> {
        let (output, index, work) = self.tiling_context(id)?;
        let frame = self.frame_of(id)?;
        let gap = self.gap();
        let ws = self.workspaces.get_mut(&output)?;
        let desktop = ws.desktop_mut(index)?;
        if desktop.is_maximized(id) {
            desktop.set_maximized(id, false);
        }
        let floating = desktop.is_floating(id);
        let tiling = desktop.is_tiling();
        let tiles = desktop.tree().arrange(work.inset(gap), gap);

        // Drop zones over other tiles.
        let over = tiles
            .iter()
            .find(|(w, r)| *w != id && r.contains(pos.x, pos.y))
            .copied();
        let zoned = over.and_then(|(w, r)| {
            zone(r, pos.x, pos.y, !floating).map(|(dir, preview)| {
                let target = match dir {
                    Some(d) => DropTarget::Beside(w, d),
                    None => DropTarget::Swap(w),
                };
                (target, preview)
            })
        });

        let follow = Rect::new(
            (pos.x - grab.0).round() as i32,
            (pos.y - grab.1).round() as i32,
            frame.w,
            frame.h,
        );
        // Keep the title bar reachable.
        let follow = Rect::new(
            follow.x.clamp(work.x - follow.w + 64, work.right() - 64),
            follow.y.clamp(work.y, work.bottom() - 32),
            follow.w,
            follow.h,
        );

        let (target, preview) = if floating {
            desktop.set_floating_rect(id, follow);
            match zoned {
                Some((t, p)) if tiling => (Some(t), Some(p)),
                _ => (None, None),
            }
        } else {
            match zoned {
                Some((t, p)) => (Some(t), Some(p)),
                None => {
                    // Dragged out of the tiles: float it where it is dropped,
                    // at most two thirds of the work area.
                    let w = frame.w.min(work.w * 2 / 3);
                    let h = frame.h.min(work.h * 2 / 3);
                    let fx = grab.0 / f64::from(frame.w.max(1));
                    let r = Rect::new(
                        (pos.x - fx * f64::from(w)).round() as i32,
                        (pos.y - grab.1.min(f64::from(h))).round() as i32,
                        w,
                        h,
                    )
                    .clamp_into(work);
                    (Some(DropTarget::Float(r)), Some(r))
                }
            }
        };
        self.drop_preview = preview.map(|p| (output.clone(), p));
        self.relayout(&output);
        target
    }

    fn resize_to(
        &mut self,
        id: WinId,
        edges: Edges,
        frame: Rect,
        dx: i32,
        dy: i32,
        pos: Point<f64, Logical>,
    ) {
        let Some((output, index, work)) = self.tiling_context(id) else {
            return;
        };
        let gap = self.gap();
        let Some(desktop) = self
            .workspaces
            .get_mut(&output)
            .and_then(|ws| ws.desktop_mut(index))
        else {
            return;
        };
        if desktop.is_floating(id) {
            desktop.set_floating_rect(id, edges.resize(frame, dx, dy, desktop.tree().minimum(id)));
        } else {
            let dividers = desktop.tree().dividers(work.inset(gap), gap);
            for d in dividers {
                let hit = match d.axis {
                    Axis::Horizontal => {
                        let touches = (edges.right && d.rect.x == frame.right())
                            || (edges.left && d.rect.right() == frame.x);
                        touches && d.rect.overlaps_y(&frame)
                    }
                    Axis::Vertical => {
                        let touches = (edges.bottom && d.rect.y == frame.bottom())
                            || (edges.top && d.rect.bottom() == frame.y);
                        touches && d.rect.overlaps_x(&frame)
                    }
                };
                if !hit {
                    continue;
                }
                let ratio = match d.axis {
                    Axis::Horizontal => {
                        (pos.x - f64::from(d.parent.x) - f64::from(gap) / 2.0)
                            / f64::from((d.parent.w - gap).max(1))
                    }
                    Axis::Vertical => {
                        (pos.y - f64::from(d.parent.y) - f64::from(gap) / 2.0)
                            / f64::from((d.parent.h - gap).max(1))
                    }
                };
                desktop.tree_mut().set_ratio(&d.path, ratio as f32);
            }
        }
        self.relayout(&output);
    }

    /// Release: apply the drop target and let the layout settle (animated).
    pub fn drag_finish(&mut self) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        self.drop_preview = None;
        self.set_cursor_icon(None);
        let id = drag.window();
        let Some((output, index, _)) = self.tiling_context(id) else {
            return;
        };
        if let Drag::Move {
            target: Some(target),
            started: true,
            ..
        } = drag
        {
            if let Some(desktop) = self
                .workspaces
                .get_mut(&output)
                .and_then(|ws| ws.desktop_mut(index))
            {
                match target {
                    DropTarget::Beside(other, side) => {
                        desktop.move_next_to(id, other, side);
                    }
                    DropTarget::Swap(other) => {
                        desktop.tree_mut().swap(id, other);
                    }
                    DropTarget::Float(rect) => {
                        desktop.float_at(id, rect);
                    }
                }
            }
        }
        self.relayout(&output);
    }
}

/// Pointer offset of a scripted drag after the fraction `t` of its time:
/// straight to the target and back, so the window ends where it started.
fn bench_offset(delta: (i32, i32), t: f64) -> (f64, f64) {
    let there = 1.0 - (2.0 * t.clamp(0.0, 1.0) - 1.0).abs();
    (f64::from(delta.0) * there, f64::from(delta.1) * there)
}

impl Comp {
    /// Measuring: drag a window like the mouse would, by `delta` and back
    /// within `ms` milliseconds. A move grabs the title bar, a resize the
    /// lower right corner. The pointer itself stays where it is.
    pub fn bench_drag(
        &mut self,
        id: WinId,
        resize: bool,
        delta: (i32, i32),
        ms: u32,
    ) -> Result<(), String> {
        use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
        use std::time::{Duration, Instant};
        if self.drag.is_some() {
            return Err("a drag is already running".into());
        }
        let frame = self.frame_of(id).ok_or("the window is not shown")?;
        let start: Point<f64, Logical> = if resize {
            (f64::from(frame.right() - 1), f64::from(frame.bottom() - 1)).into()
        } else {
            (f64::from(frame.x + frame.w / 2), f64::from(frame.y + 8)).into()
        };
        if resize {
            let edges = Edges {
                right: true,
                bottom: true,
                ..Edges::default()
            };
            self.start_resize(id, edges, start);
        } else {
            self.start_move(id, start, true);
        }
        if self.drag.is_none() {
            return Err("the window cannot be dragged".into());
        }
        let began = Instant::now();
        let duration = Duration::from_millis(u64::from(ms.max(1)));
        // Mice report about every 8 ms.
        let step = Duration::from_millis(8);
        self.lh
            .insert_source(Timer::from_duration(step), move |_, _, comp| {
                if comp.drag.map(|d| d.window()) != Some(id) {
                    return TimeoutAction::Drop;
                }
                let t = began.elapsed().as_secs_f64() / duration.as_secs_f64();
                let (ox, oy) = bench_offset(delta, t);
                comp.drag_motion((start.x + ox, start.y + oy).into());
                if t >= 1.0 {
                    comp.drag_finish();
                    return TimeoutAction::Drop;
                }
                TimeoutAction::ToDuration(step)
            })
            .map(|_| ())
            .map_err(|e| format!("cannot start the drag: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripted_drag_goes_there_and_back() {
        assert_eq!(bench_offset((200, -100), 0.0), (0.0, 0.0));
        assert_eq!(bench_offset((200, -100), 0.25), (100.0, -50.0));
        assert_eq!(bench_offset((200, -100), 0.5), (200.0, -100.0));
        assert_eq!(bench_offset((200, -100), 1.0), (0.0, 0.0));
        assert_eq!(bench_offset((200, -100), 7.0), (0.0, 0.0));
    }

    #[test]
    fn edges_and_cursors() {
        let f = Rect::new(100, 100, 400, 300);
        let e = Edges::at(f, 101.0, 399.0);
        assert!(e.left && e.bottom && !e.right && !e.top);
        assert_eq!(e.cursor(), CursorIcon::SwResize);
        assert!(!Edges::at(f, 300.0, 250.0).any());
        assert_eq!(
            Edges::nearest_corner(f, 450.0, 120.0).cursor(),
            CursorIcon::NeResize
        );
    }

    #[test]
    fn resize_keeps_minimum_and_anchors() {
        let f = Rect::new(100, 100, 400, 300);
        let left = Edges {
            left: true,
            ..Edges::default()
        };
        assert_eq!(left.resize(f, 50, 0, (0, 0)), Rect::new(150, 100, 350, 300));
        assert_eq!(
            left.resize(f, 1000, 0, (0, 0)),
            Rect::new(340, 100, 160, 300)
        );
        let br = Edges {
            right: true,
            bottom: true,
            ..Edges::default()
        };
        assert_eq!(br.resize(f, 20, 30, (0, 0)), Rect::new(100, 100, 420, 330));
        // Not below what the program needs.
        assert_eq!(
            br.resize(f, -500, -500, (300, 50)),
            Rect::new(100, 100, 300, 100)
        );
    }

    #[test]
    fn drop_zones() {
        let t = Rect::new(0, 0, 400, 400);
        assert_eq!(
            zone(t, 10.0, 200.0, true).map(|z| z.0),
            Some(Some(Direction::Left))
        );
        assert_eq!(
            zone(t, 200.0, 390.0, true).map(|z| z.0),
            Some(Some(Direction::Down))
        );
        assert_eq!(zone(t, 200.0, 200.0, true), Some((None, t)));
        assert_eq!(zone(t, 200.0, 200.0, false), None);
        let right = zone(t, 395.0, 200.0, false).map(|z| z.1);
        assert_eq!(right, Some(Rect::new(200, 0, 200, 400)));
    }
}
