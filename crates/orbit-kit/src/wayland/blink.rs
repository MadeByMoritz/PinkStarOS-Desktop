// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Text cursor blinking.
//!
//! The caret blinks only for a while after the last input. Afterwards it
//! stays solid, so a window with a focused text field sleeps like any other
//! idle window instead of waking up twice a second forever.

use std::time::{Duration, Instant};

/// The caret is shown and hidden this long each.
pub(super) const PHASE: Duration = Duration::from_millis(530);
/// After this long without input the caret stays solid.
pub(super) const SETTLE: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy)]
pub(super) struct Blink {
    since: Instant,
}

impl Blink {
    pub(super) fn new(now: Instant) -> Self {
        Self { since: now }
    }

    /// Input or focus changed: start over with the caret shown.
    pub(super) fn reset(&mut self, now: Instant) {
        self.since = now;
    }

    /// Whether the caret shows at `now` and when that changes next.
    /// `running` is false while the window is inactive or no text widget
    /// has the focus; the caret then neither blinks nor wakes anybody up.
    pub(super) fn state(&self, now: Instant, running: bool) -> (bool, Option<Instant>) {
        if !running {
            return (true, None);
        }
        let elapsed = now.saturating_duration_since(self.since);
        if elapsed >= SETTLE {
            return (true, None);
        }
        let phase = elapsed.as_millis() / PHASE.as_millis();
        let visible = phase.is_multiple_of(2);
        let next_phase = u32::try_from(phase + 1).unwrap_or(u32::MAX);
        let next = (self.since + PHASE * next_phase).min(self.since + SETTLE);
        (visible, Some(next))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blinks_after_input_then_settles() {
        let t = Instant::now();
        let b = Blink::new(t);
        assert_eq!(b.state(t, true), (true, Some(t + PHASE)));
        let (shown, next) = b.state(t + PHASE, true);
        assert!(!shown);
        assert_eq!(next, Some(t + PHASE * 2));
        assert!(b.state(t + PHASE * 2, true).0);
        // The last deadline is the end of blinking, where the caret is solid.
        let (_, last) = b.state(t + SETTLE - Duration::from_millis(1), true);
        assert_eq!(last, Some(t + SETTLE));
        assert_eq!(b.state(t + SETTLE, true), (true, None));
    }

    #[test]
    fn inactive_caret_needs_no_timer() {
        let t = Instant::now();
        let b = Blink::new(t);
        assert_eq!(b.state(t + PHASE, false), (true, None));
    }

    #[test]
    fn input_restarts_blinking() {
        let t = Instant::now();
        let mut b = Blink::new(t);
        let later = t + SETTLE * 2;
        assert_eq!(b.state(later, true), (true, None));
        b.reset(later);
        assert_eq!(b.state(later, true), (true, Some(later + PHASE)));
    }
}
