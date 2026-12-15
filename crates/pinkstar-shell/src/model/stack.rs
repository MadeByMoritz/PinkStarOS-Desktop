// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The stack of notification popups in the top right corner.
//!
//! The notification server decides which notifications are popups. This
//! model adds what only the display knows: cards fade and slide in and
//! out, a card under the pointer stays even when the server already moved
//! it to the history, and the cards below it move up smoothly when one
//! leaves.

use std::time::{Duration, Instant};

use pinkstar_system::notifications::{Notification, NotificationState};

/// Fade and slide time of a card.
pub const FADE: Duration = Duration::from_millis(160);
/// A card the pointer left stays this long before it goes.
pub const LINGER: Duration = Duration::from_millis(1200);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Entering(Instant),
    Shown,
    Leaving(Instant),
}

#[derive(Debug, Clone)]
pub struct Card {
    pub notification: Notification,
    pub phase: Phase,
    pub hovered: bool,
    /// The server no longer lists it as popup; it stays for the pointer.
    pub held_since: Option<Instant>,
}

impl Card {
    pub fn id(&self) -> u32 {
        self.notification.id
    }

    /// Opacity and horizontal slide (0 = in place, 1 = fully outside).
    pub fn visibility(&self, now: Instant, animate: bool) -> (f32, f32) {
        if !animate {
            return match self.phase {
                Phase::Leaving(_) => (0.0, 1.0),
                _ => (1.0, 0.0),
            };
        }
        let t = |start: Instant| {
            (now.saturating_duration_since(start).as_secs_f32() / FADE.as_secs_f32())
                .clamp(0.0, 1.0)
        };
        let ease = |x: f32| 1.0 - (1.0 - x).powi(3);
        match self.phase {
            Phase::Entering(s) => {
                let e = ease(t(s));
                (e, 1.0 - e)
            }
            Phase::Shown => (1.0, 0.0),
            Phase::Leaving(s) => {
                let e = ease(t(s));
                (1.0 - e, e)
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Stack {
    cards: Vec<Card>,
    animate: bool,
}

impl Stack {
    pub fn new(animate: bool) -> Self {
        Self {
            cards: Vec::new(),
            animate,
        }
    }

    pub fn set_animate(&mut self, animate: bool) {
        self.animate = animate;
    }

    pub fn cards(&self) -> &[Card] {
        &self.cards
    }

    pub fn is_empty(&self) -> bool {
        self.cards.is_empty()
    }

    /// Follow a new server snapshot; returns whether anything changed.
    pub fn sync(&mut self, state: &NotificationState, now: Instant) -> bool {
        let mut changed = false;
        let start = self.start(now);
        for n in &state.popups {
            match self.cards.iter_mut().find(|c| c.id() == n.id) {
                Some(c) => {
                    if c.notification != *n {
                        c.notification = n.clone();
                        changed = true;
                    }
                    if c.held_since.take().is_some() {
                        changed = true;
                    }
                    if matches!(c.phase, Phase::Leaving(_)) {
                        c.phase = start;
                        changed = true;
                    }
                }
                None => {
                    self.cards.push(Card {
                        notification: n.clone(),
                        phase: start,
                        hovered: false,
                        held_since: None,
                    });
                    changed = true;
                }
            }
        }
        let animate = self.animate;
        for c in &mut self.cards {
            if state.popups.iter().any(|n| n.id == c.id()) || matches!(c.phase, Phase::Leaving(_)) {
                continue;
            }
            let open = state.history.iter().any(|n| n.id == c.id());
            if open && c.hovered {
                if c.held_since.is_none() {
                    c.held_since = Some(now);
                }
                continue;
            }
            c.phase = Phase::Leaving(now);
            changed = true;
        }
        if !animate {
            let before = self.cards.len();
            self.cards.retain(|c| !matches!(c.phase, Phase::Leaving(_)));
            changed |= before != self.cards.len();
        }
        changed
    }

    fn start(&self, now: Instant) -> Phase {
        if self.animate {
            Phase::Entering(now)
        } else {
            Phase::Shown
        }
    }

    /// The pointer entered or left a card.
    pub fn hover(&mut self, id: u32, hovered: bool, now: Instant) -> bool {
        let Some(c) = self.cards.iter_mut().find(|c| c.id() == id) else {
            return false;
        };
        if c.hovered == hovered {
            return false;
        }
        c.hovered = hovered;
        if !hovered && c.held_since.is_some() {
            // Count the linger time from when the pointer left.
            c.held_since = Some(now);
        }
        true
    }

    /// Advance animations; returns whether something is still moving or
    /// waiting, i.e. whether another tick is needed.
    pub fn tick(&mut self, now: Instant) -> bool {
        let animate = self.animate;
        for c in &mut self.cards {
            if let Phase::Entering(s) = c.phase {
                if now >= s + FADE {
                    c.phase = Phase::Shown;
                }
            }
            if let Some(h) = c.held_since {
                if !c.hovered && now >= h + LINGER {
                    c.held_since = None;
                    c.phase = if animate {
                        Phase::Leaving(now)
                    } else {
                        Phase::Leaving(now - FADE)
                    };
                }
            }
        }
        self.cards
            .retain(|c| !matches!(c.phase, Phase::Leaving(s) if now >= s + FADE));
        self.next_deadline(now).is_some()
    }

    /// When the next tick is due without input.
    pub fn next_deadline(&self, now: Instant) -> Option<Instant> {
        let frame = now + Duration::from_millis(16);
        self.cards
            .iter()
            .filter_map(|c| match c.phase {
                Phase::Entering(_) | Phase::Leaving(_) => Some(frame),
                Phase::Shown => c.held_since.filter(|_| !c.hovered).map(|h| h + LINGER),
            })
            .min()
    }

    /// Top of every card for the given card heights and gap, with leaving
    /// cards shrinking their slot so the ones below glide up.
    pub fn positions(&self, heights: &[f32], gap: f32, now: Instant) -> Vec<f32> {
        let mut y = 0.0;
        let mut out = Vec::with_capacity(self.cards.len());
        for (c, h) in self.cards.iter().zip(heights) {
            out.push(y);
            let share = match c.phase {
                Phase::Leaving(_) => c.visibility(now, self.animate).0,
                _ => 1.0,
            };
            y += (h + gap) * share;
        }
        out
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use pinkstar_system::notifications::Urgency;
    use std::time::SystemTime;

    fn note(id: u32, summary: &str) -> Notification {
        Notification {
            id,
            app_name: "test".into(),
            app_icon: String::new(),
            summary: summary.into(),
            body: String::new(),
            actions: Vec::new(),
            urgency: Urgency::Normal,
            category: None,
            desktop_entry: None,
            image: None,
            action_icons: false,
            transient: false,
            resident: false,
            suppress_sound: false,
            sound_file: None,
            sound_name: None,
            expire_timeout: -1,
            received: SystemTime::UNIX_EPOCH,
        }
    }

    fn state(popups: Vec<Notification>, history: Vec<Notification>) -> NotificationState {
        NotificationState {
            popups,
            history,
            ..NotificationState::default()
        }
    }

    #[test]
    fn cards_enter_show_and_leave() {
        let t = Instant::now();
        let mut s = Stack::new(true);
        assert!(s.sync(&state(vec![note(1, "a"), note(2, "b")], vec![]), t));
        assert_eq!(s.cards().len(), 2);
        assert_eq!(s.cards()[0].visibility(t, true).0, 0.0);
        assert!(s.tick(t + FADE / 2));
        assert!(!s.tick(t + FADE));
        assert_eq!(s.cards()[0].phase, Phase::Shown);
        // 1 expired into the history.
        assert!(s.sync(&state(vec![note(2, "b")], vec![note(1, "a")]), t + FADE));
        assert!(matches!(s.cards()[0].phase, Phase::Leaving(_)));
        let mid = t + FADE + FADE / 2;
        let pos = s.positions(&[60.0, 60.0], 8.0, mid);
        assert!(pos[1] > 0.0 && pos[1] < 68.0);
        s.tick(t + FADE * 2);
        assert_eq!(s.cards().len(), 1);
        assert_eq!(s.positions(&[60.0], 8.0, t + FADE * 2), [0.0]);
    }

    #[test]
    fn hovered_cards_stay_until_the_pointer_leaves() {
        let t = Instant::now();
        let mut s = Stack::new(true);
        s.sync(&state(vec![note(1, "a")], vec![]), t);
        s.tick(t + FADE);
        assert!(s.hover(1, true, t + FADE));
        assert!(!s.hover(1, true, t + FADE));
        s.sync(&state(vec![], vec![note(1, "a")]), t + FADE);
        assert_eq!(s.cards()[0].phase, Phase::Shown);
        assert_eq!(s.next_deadline(t + FADE), None);
        let left = t + Duration::from_secs(10);
        s.hover(1, false, left);
        assert_eq!(s.next_deadline(left), Some(left + LINGER));
        s.tick(left + LINGER);
        assert!(matches!(s.cards()[0].phase, Phase::Leaving(_)));
        // Closed by the sender: goes even while hovered.
        let mut s = Stack::new(true);
        s.sync(&state(vec![note(5, "x")], vec![]), t);
        s.hover(5, true, t);
        s.sync(&state(vec![], vec![]), t);
        assert!(matches!(s.cards()[0].phase, Phase::Leaving(_)));
    }

    #[test]
    fn replacement_updates_in_place_and_no_animation_is_instant() {
        let t = Instant::now();
        let mut s = Stack::new(false);
        s.sync(&state(vec![note(1, "a")], vec![]), t);
        assert_eq!(s.cards()[0].phase, Phase::Shown);
        assert!(s.sync(&state(vec![note(1, "neu")], vec![]), t));
        assert_eq!(s.cards()[0].notification.summary, "neu");
        assert!(!s.sync(&state(vec![note(1, "neu")], vec![]), t));
        assert!(s.sync(&state(vec![], vec![]), t));
        assert!(s.is_empty());
    }
}
