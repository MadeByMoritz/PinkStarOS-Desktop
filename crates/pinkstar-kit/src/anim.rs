// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! A tiny eased transition between two values.
//!
//! Widgets keep an [`Anim`] per animated property, start it with a target
//! and register with [`crate::app::Cx::animate`]; the app then calls the
//! widget once per frame until [`Anim::running`] turns false. There is no
//! timer: a finished animation costs nothing.

use std::time::{Duration, Instant};

use crate::theme::ease_out;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anim {
    from: f32,
    to: f32,
    start: Option<Instant>,
    duration: Duration,
}

impl Anim {
    pub const fn new(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            start: None,
            duration: Duration::ZERO,
        }
    }

    /// Head towards `to` from the current value. Returns whether something
    /// changed; a zero duration jumps immediately.
    pub fn set(&mut self, to: f32, now: Instant, duration: Duration) -> bool {
        if to == self.to {
            return false;
        }
        self.from = self.value(now);
        self.to = to;
        if duration.is_zero() {
            self.from = to;
            self.start = None;
        } else {
            self.start = Some(now);
            self.duration = duration;
        }
        true
    }

    /// Jump to `value` without a transition.
    pub fn jump(&mut self, value: f32) {
        self.from = value;
        self.to = value;
        self.start = None;
    }

    pub fn target(&self) -> f32 {
        self.to
    }

    pub fn value(&self, now: Instant) -> f32 {
        let Some(start) = self.start else {
            return self.to;
        };
        let t = now.saturating_duration_since(start).as_secs_f32() / self.duration.as_secs_f32();
        if t >= 1.0 {
            return self.to;
        }
        self.from + (self.to - self.from) * ease_out(t)
    }

    pub fn running(&self, now: Instant) -> bool {
        self.start
            .is_some_and(|start| now.saturating_duration_since(start) < self.duration)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eases_towards_target_and_stops() {
        let t0 = Instant::now();
        let mut a = Anim::new(0.0);
        assert!(a.set(1.0, t0, Duration::from_millis(100)));
        assert!(!a.set(1.0, t0, Duration::from_millis(100)));
        assert_eq!(a.value(t0), 0.0);
        let mid = a.value(t0 + Duration::from_millis(50));
        assert!(mid > 0.5 && mid < 1.0, "{mid}");
        assert!(a.running(t0 + Duration::from_millis(99)));
        assert!(!a.running(t0 + Duration::from_millis(100)));
        assert_eq!(a.value(t0 + Duration::from_millis(150)), 1.0);
    }

    #[test]
    fn retarget_starts_from_current_value() {
        let t0 = Instant::now();
        let mut a = Anim::new(0.0);
        a.set(1.0, t0, Duration::from_millis(100));
        let t1 = t0 + Duration::from_millis(50);
        let v = a.value(t1);
        a.set(0.0, t1, Duration::from_millis(100));
        assert_eq!(a.value(t1), v);
    }

    #[test]
    fn zero_duration_jumps() {
        let t0 = Instant::now();
        let mut a = Anim::new(0.0);
        a.set(2.0, t0, Duration::ZERO);
        assert_eq!(a.value(t0), 2.0);
        assert!(!a.running(t0));
    }
}
