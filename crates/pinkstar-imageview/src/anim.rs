// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Frame timing for animations without a timer of its own: the caller asks
//! which frame is due at a given instant and when the next change comes,
//! and arms its own timer for that.

use std::time::{Duration, Instant};

/// How often an animation plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Repeat {
    /// Forever.
    #[default]
    Infinite,
    /// This many times in total, then it rests on the last frame.
    Times(u32),
}

/// What to show now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameAt {
    /// Frame index.
    pub index: usize,
    /// When the next frame is due; `None` when paused or finished.
    pub next_change: Option<Instant>,
}

/// Playback state of one animation.
#[derive(Clone, Debug)]
pub struct Player {
    delays: Vec<Duration>,
    cycle: Duration,
    repeat: Repeat,
    started: Instant,
    paused_at: Option<Duration>,
}

impl Player {
    /// Starts playing at `now`. Zero delays count as one millisecond so
    /// the cycle always has a length.
    pub fn new(delays: Vec<Duration>, repeat: Repeat, now: Instant) -> Self {
        let delays: Vec<Duration> = delays
            .into_iter()
            .map(|d| d.max(Duration::from_millis(1)))
            .collect();
        let cycle = delays.iter().sum();
        Self {
            delays,
            cycle,
            repeat,
            started: now,
            paused_at: None,
        }
    }

    /// Number of frames.
    pub fn len(&self) -> usize {
        self.delays.len()
    }

    /// No frames at all.
    pub fn is_empty(&self) -> bool {
        self.delays.is_empty()
    }

    /// Whether playback is paused.
    pub fn is_paused(&self) -> bool {
        self.paused_at.is_some()
    }

    fn elapsed(&self, now: Instant) -> Duration {
        self.paused_at
            .unwrap_or_else(|| now.saturating_duration_since(self.started))
    }

    /// Pauses at `now`.
    pub fn pause(&mut self, now: Instant) {
        if self.paused_at.is_none() {
            self.paused_at = Some(self.elapsed(now));
        }
    }

    /// Resumes where it was paused.
    pub fn resume(&mut self, now: Instant) {
        if let Some(at) = self.paused_at.take() {
            self.started = now.checked_sub(at).unwrap_or(now);
        }
    }

    /// Restarts from the first frame.
    pub fn restart(&mut self, now: Instant) {
        self.started = now;
        if self.paused_at.is_some() {
            self.paused_at = Some(Duration::ZERO);
        }
    }

    /// Shows frame `index` paused (stepping through frames by hand).
    pub fn seek(&mut self, index: usize, now: Instant) {
        let index = index.min(self.delays.len().saturating_sub(1));
        let at: Duration = self.delays[..index].iter().sum();
        if self.paused_at.is_some() {
            self.paused_at = Some(at);
        } else {
            self.started = now.checked_sub(at).unwrap_or(now);
        }
    }

    /// The frame due at `now` and when the next one comes.
    pub fn frame_at(&self, now: Instant) -> FrameAt {
        if self.delays.len() <= 1 || self.cycle.is_zero() {
            return FrameAt {
                index: 0,
                next_change: None,
            };
        }
        let elapsed = self.elapsed(now);
        let cycles = elapsed.as_nanos() / self.cycle.as_nanos();
        if let Repeat::Times(n) = self.repeat {
            if cycles >= u128::from(n.max(1)) {
                return FrameAt {
                    index: self.delays.len() - 1,
                    next_change: None,
                };
            }
        }
        let cycle_ns = (cycles * self.cycle.as_nanos()) as u64;
        let mut pos = elapsed.saturating_sub(Duration::from_nanos(cycle_ns));
        for (i, d) in self.delays.iter().enumerate() {
            if pos < *d {
                let next_change = if self.paused_at.is_some() {
                    None
                } else {
                    Some(now + (*d - pos))
                };
                return FrameAt {
                    index: i,
                    next_change,
                };
            }
            pos -= *d;
        }
        FrameAt {
            index: self.delays.len() - 1,
            next_change: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(v: u64) -> Duration {
        Duration::from_millis(v)
    }

    #[test]
    fn walks_through_frames() {
        let t0 = Instant::now();
        let p = Player::new(vec![ms(100), ms(50), ms(200)], Repeat::Infinite, t0);
        assert_eq!(
            p.frame_at(t0),
            FrameAt {
                index: 0,
                next_change: Some(t0 + ms(100))
            }
        );
        assert_eq!(p.frame_at(t0 + ms(99)).index, 0);
        assert_eq!(
            p.frame_at(t0 + ms(100)),
            FrameAt {
                index: 1,
                next_change: Some(t0 + ms(150))
            }
        );
        assert_eq!(p.frame_at(t0 + ms(150)).index, 2);
        assert_eq!(p.frame_at(t0 + ms(350)).index, 0);
        assert_eq!(p.frame_at(t0 + ms(350 * 1000 + 120)).index, 1);
    }

    #[test]
    fn limited_repeats_rest_on_last_frame() {
        let t0 = Instant::now();
        let p = Player::new(vec![ms(10), ms(10)], Repeat::Times(2), t0);
        assert_eq!(p.frame_at(t0 + ms(25)).index, 0);
        assert_eq!(
            p.frame_at(t0 + ms(40)),
            FrameAt {
                index: 1,
                next_change: None
            }
        );
    }

    #[test]
    fn pause_resume_seek() {
        let t0 = Instant::now();
        let mut p = Player::new(vec![ms(100), ms(100)], Repeat::Infinite, t0);
        p.pause(t0 + ms(150));
        assert!(p.is_paused());
        assert_eq!(
            p.frame_at(t0 + ms(10_000)),
            FrameAt {
                index: 1,
                next_change: None
            }
        );
        p.resume(t0 + ms(10_000));
        assert_eq!(
            p.frame_at(t0 + ms(10_000)).next_change,
            Some(t0 + ms(10_050))
        );
        p.seek(0, t0 + ms(20_000));
        assert_eq!(p.frame_at(t0 + ms(20_000)).index, 0);
        p.pause(t0 + ms(20_000));
        p.seek(5, t0 + ms(20_000));
        assert_eq!(p.frame_at(t0 + ms(30_000)).index, 1);
        p.restart(t0 + ms(30_000));
        assert_eq!(p.frame_at(t0 + ms(30_000)).index, 0);
    }

    #[test]
    fn still_images_never_change() {
        let t0 = Instant::now();
        let p = Player::new(vec![ms(100)], Repeat::Infinite, t0);
        assert_eq!(
            p.frame_at(t0 + ms(500)),
            FrameAt {
                index: 0,
                next_change: None
            }
        );
        let e = Player::new(Vec::new(), Repeat::Infinite, t0);
        assert!(e.is_empty());
        assert_eq!(e.frame_at(t0).index, 0);
    }
}
