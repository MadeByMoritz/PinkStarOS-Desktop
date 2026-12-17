// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Supervision of the shell parts as a pure state machine.
//!
//! The caller starts and reaps processes and feeds the results in; the
//! machine decides when a part starts again. A part that crashes is
//! restarted after 1, 2, 4 ... seconds, at most 60 s apart; a run longer
//! than 30 s counts as healthy and resets the delay. A part that ends
//! cleanly is restarted only with [`Restart::Always`].

use std::time::{Duration, Instant};

use serde::Deserialize;

/// When a part comes back after it ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Restart {
    /// After a crash or an exit code other than 0 (default).
    #[default]
    OnFailure,
    /// After every end.
    Always,
    /// Never.
    Never,
}

/// How a process ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exit {
    Success,
    /// Exit code other than 0 or killed by a signal.
    Failure,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    pub first_delay: Duration,
    pub max_delay: Duration,
    /// A run at least this long resets the delay.
    pub healthy_after: Duration,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            first_delay: Duration::from_secs(1),
            max_delay: Duration::from_secs(60),
            healthy_after: Duration::from_secs(30),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Start at this instant.
    Waiting(Instant),
    Running {
        pid: i32,
        since: Instant,
    },
    /// Ended and not to be started again.
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub name: String,
    pub restart: Restart,
    pub state: State,
    /// Crashes in a row without a healthy run in between.
    pub failures: u32,
}

/// All supervised parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Supervisor {
    pub policy: Policy,
    pub parts: Vec<Part>,
    /// Set during shutdown: nothing starts any more.
    pub stopping: bool,
}

impl Supervisor {
    pub fn new(policy: Policy, parts: &[(String, Restart)], now: Instant) -> Self {
        Self {
            policy,
            parts: parts
                .iter()
                .map(|(name, restart)| Part {
                    name: name.clone(),
                    restart: *restart,
                    state: State::Waiting(now),
                    failures: 0,
                })
                .collect(),
            stopping: false,
        }
    }

    /// Parts whose start is due now.
    pub fn due(&self, now: Instant) -> Vec<usize> {
        if self.stopping {
            return Vec::new();
        }
        self.parts
            .iter()
            .enumerate()
            .filter(|(_, p)| matches!(p.state, State::Waiting(at) if at <= now))
            .map(|(i, _)| i)
            .collect()
    }

    /// The next instant something is due, if any.
    pub fn next_deadline(&self) -> Option<Instant> {
        if self.stopping {
            return None;
        }
        self.parts
            .iter()
            .filter_map(|p| match p.state {
                State::Waiting(at) => Some(at),
                _ => None,
            })
            .min()
    }

    pub fn started(&mut self, index: usize, pid: i32, now: Instant) {
        if let Some(p) = self.parts.get_mut(index) {
            p.state = State::Running { pid, since: now };
        }
    }

    /// Starting failed (program vanished): try again like after a crash.
    pub fn start_failed(&mut self, index: usize, now: Instant) {
        let policy = self.policy;
        if let Some(p) = self.parts.get_mut(index) {
            p.state = State::Waiting(now + delay(policy, p.failures));
            p.failures = p.failures.saturating_add(1);
        }
    }

    /// A process ended. Returns the part and when it starts again, if it
    /// does.
    pub fn exited(
        &mut self,
        pid: i32,
        exit: Exit,
        now: Instant,
    ) -> Option<(usize, Option<Instant>)> {
        let policy = self.policy;
        let stopping = self.stopping;
        let (index, part) = self
            .parts
            .iter_mut()
            .enumerate()
            .find(|(_, p)| matches!(p.state, State::Running { pid: q, .. } if q == pid))?;
        let State::Running { since, .. } = part.state else {
            return None;
        };
        if now.saturating_duration_since(since) >= policy.healthy_after {
            part.failures = 0;
        }
        let again = !stopping
            && match (part.restart, exit) {
                (Restart::Never, _) => false,
                (Restart::Always, _) => true,
                (Restart::OnFailure, e) => e == Exit::Failure,
            };
        if again {
            let at = now + delay(policy, part.failures);
            if exit == Exit::Failure {
                part.failures = part.failures.saturating_add(1);
            }
            part.state = State::Waiting(at);
            Some((index, Some(at)))
        } else {
            part.state = State::Done;
            Some((index, None))
        }
    }

    /// Running processes, for the shutdown.
    pub fn running(&self) -> Vec<i32> {
        self.parts
            .iter()
            .filter_map(|p| match p.state {
                State::Running { pid, .. } => Some(pid),
                _ => None,
            })
            .collect()
    }
}

/// Delay before the next start after `failures` crashes in a row.
pub fn delay(policy: Policy, failures: u32) -> Duration {
    let factor = 1u32.checked_shl(failures.min(16)).unwrap_or(u32::MAX);
    policy
        .first_delay
        .saturating_mul(factor)
        .min(policy.max_delay)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(restart: Restart) -> (Supervisor, Instant) {
        let now = Instant::now();
        (
            Supervisor::new(Policy::default(), &[("panel".into(), restart)], now),
            now,
        )
    }

    #[test]
    fn crashes_back_off_exponentially_and_cap() {
        let (mut s, t0) = one(Restart::OnFailure);
        assert_eq!(s.due(t0), vec![0]);
        let mut now = t0;
        let mut waits = Vec::new();
        for pid in 1..=9 {
            s.started(0, pid, now);
            now += Duration::from_millis(100);
            let (_, at) = s.exited(pid, Exit::Failure, now).unwrap_or_default();
            let at = at.unwrap_or(now);
            waits.push((at - now).as_secs());
            now = at;
        }
        assert_eq!(waits, vec![1, 2, 4, 8, 16, 32, 60, 60, 60]);
        assert_eq!(s.next_deadline(), Some(now));
    }

    #[test]
    fn a_healthy_run_resets_the_delay() {
        let (mut s, t0) = one(Restart::OnFailure);
        s.started(0, 1, t0);
        let t1 = t0 + Duration::from_secs(1);
        let (_, at) = s.exited(1, Exit::Failure, t1).unwrap_or_default();
        let at = at.unwrap_or(t1);
        s.started(0, 2, at);
        let (_, at2) = s
            .exited(2, Exit::Failure, at + Duration::from_secs(1))
            .unwrap_or_default();
        assert_eq!(
            at2.map(|a| a - (at + Duration::from_secs(1))),
            Some(Duration::from_secs(2))
        );
        let at2 = at2.unwrap_or(at);
        s.started(0, 3, at2);
        let late = at2 + Duration::from_secs(45);
        let (_, at3) = s.exited(3, Exit::Failure, late).unwrap_or_default();
        assert_eq!(at3.map(|a| a - late), Some(Duration::from_secs(1)));
    }

    #[test]
    fn clean_exit_follows_the_policy() {
        let (mut s, t0) = one(Restart::OnFailure);
        s.started(0, 5, t0);
        assert_eq!(s.exited(5, Exit::Success, t0), Some((0, None)));
        assert_eq!(s.parts[0].state, State::Done);
        let (mut s, t0) = one(Restart::Always);
        s.started(0, 5, t0);
        assert!(matches!(s.exited(5, Exit::Success, t0), Some((0, Some(_)))));
        let (mut s, t0) = one(Restart::Never);
        s.started(0, 5, t0);
        assert_eq!(s.exited(5, Exit::Failure, t0), Some((0, None)));
    }

    #[test]
    fn nothing_restarts_while_stopping_and_unknown_pids_are_ignored() {
        let (mut s, t0) = one(Restart::Always);
        s.started(0, 7, t0);
        assert_eq!(s.running(), vec![7]);
        assert_eq!(s.exited(99, Exit::Failure, t0), None);
        s.stopping = true;
        assert_eq!(s.exited(7, Exit::Failure, t0), Some((0, None)));
        assert!(s.due(t0 + Duration::from_secs(100)).is_empty());
        assert_eq!(s.next_deadline(), None);
    }
}
