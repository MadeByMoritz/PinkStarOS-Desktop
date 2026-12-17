// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Short ease-out animations for opening, closing, moving windows and
//! switching desktops.
//!
//! Animations only run while something changes; the output keeps asking
//! for frames until the last one ends, then the compositor is idle again.

use std::any::Any;
use std::time::{Duration, Instant};

use crate::layout::Rect;

/// Default duration of layout changes (moves, tiling toggle, desktops).
pub const LAYOUT_MS: u64 = 160;
/// Opening and closing windows.
pub const OPEN_CLOSE_MS: u64 = 140;

/// Cubic ease-out, `t` in `0.0..=1.0`.
pub fn ease_out(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

#[derive(Debug, Clone, Copy)]
pub struct Animation {
    start: Instant,
    duration: Duration,
}

impl Animation {
    pub fn new(ms: u64) -> Self {
        Self {
            start: Instant::now(),
            duration: Duration::from_millis(ms.max(1)),
        }
    }

    /// Eased progress from 0 to 1.
    pub fn progress(&self) -> f64 {
        ease_out(self.start.elapsed().as_secs_f64() / self.duration.as_secs_f64())
    }

    pub fn finished(&self) -> bool {
        self.start.elapsed() >= self.duration
    }
}

/// Linear interpolation of rectangles.
pub fn lerp_rect(from: Rect, to: Rect, t: f64) -> Rect {
    let l = |a: i32, b: i32| (f64::from(a) + (f64::from(b) - f64::from(a)) * t).round() as i32;
    Rect::new(
        l(from.x, to.x),
        l(from.y, to.y),
        l(from.w, to.w),
        l(from.h, to.h),
    )
}

/// Animation state of one window.
#[derive(Debug, Clone, Copy)]
pub enum WindowAnim {
    /// Fades in and grows slightly.
    Open(Animation),
    /// Moves and resizes from `from` to the current frame.
    Move { from: Rect, anim: Animation },
}

impl WindowAnim {
    pub fn finished(&self) -> bool {
        match self {
            WindowAnim::Open(a) | WindowAnim::Move { anim: a, .. } => a.finished(),
        }
    }

    /// Displayed frame and opacity for a window whose target frame is `to`.
    pub fn apply(&self, to: Rect) -> (Rect, f32) {
        match self {
            WindowAnim::Open(a) => {
                let t = a.progress();
                let scale = 0.94 + 0.06 * t;
                let w = (f64::from(to.w) * scale).round() as i32;
                let h = (f64::from(to.h) * scale).round() as i32;
                (to.centered_on(w, h), t as f32)
            }
            WindowAnim::Move { from, anim } => (lerp_rect(*from, to, anim.progress()), 1.0),
        }
    }
}

/// A desktop switch on one output: the old desktop slides out, the new one
/// slides in.
#[derive(Debug, Clone, Copy)]
pub struct DesktopSlide {
    pub from: usize,
    pub to: usize,
    pub anim: Animation,
}

impl DesktopSlide {
    /// Horizontal offsets (in logical pixels) of the old and new desktop.
    pub fn offsets(&self, width: i32) -> (i32, i32) {
        let t = self.anim.progress();
        let dir = if self.to > self.from { 1.0 } else { -1.0 };
        let w = f64::from(width);
        let old = (-dir * t * w).round() as i32;
        let new = (dir * (1.0 - t) * w).round() as i32;
        (old, new)
    }
}

/// A closed window fading out from a snapshot of its last frame.
pub struct Closing {
    pub output: String,
    pub frame: Rect,
    /// Renderer specific texture (`TextureBuffer<R::TextureId>`).
    pub snapshot: Box<dyn Any>,
    pub anim: Animation,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_bounds() {
        assert_eq!(ease_out(0.0), 0.0);
        assert_eq!(ease_out(1.0), 1.0);
        assert_eq!(ease_out(2.0), 1.0);
        assert!(ease_out(0.5) > 0.5);
    }

    #[test]
    fn rect_interpolation() {
        let a = Rect::new(0, 0, 100, 100);
        let b = Rect::new(100, 50, 300, 200);
        assert_eq!(lerp_rect(a, b, 0.0), a);
        assert_eq!(lerp_rect(a, b, 1.0), b);
        assert_eq!(lerp_rect(a, b, 0.5), Rect::new(50, 25, 200, 150));
    }

    #[test]
    fn slide_directions() {
        let s = DesktopSlide {
            from: 0,
            to: 1,
            anim: Animation::new(1),
        };
        std::thread::sleep(Duration::from_millis(3));
        assert_eq!(s.offsets(1000), (-1000, 0));
    }

    #[test]
    fn open_starts_small_and_transparent() {
        let anim = WindowAnim::Open(Animation::new(10_000));
        let (r, alpha) = anim.apply(Rect::new(0, 0, 1000, 500));
        assert!(r.w < 1000 && r.w > 900);
        assert!(alpha < 0.1);
    }
}
