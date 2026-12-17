// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Ends the programs of a closed terminal.
//!
//! The hang-up is enough for nearly every program. Some catch it and then
//! spin on the terminal that is gone, out of sight and at full load; those
//! are ended after a while. Programs that *ignore* the hang-up, as `nohup`
//! arranges it, were told to go on and are left alone.

use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, WaitOptions};

/// Time a program has to save its things after each signal.
const GRACE: Duration = Duration::from_secs(3);
const STEP: Duration = Duration::from_millis(40);

static PENDING: Mutex<usize> = Mutex::new(0);
static DONE: Condvar = Condvar::new();

/// Waits until the programs of all closed terminals are gone or were ended.
/// Call it before the process exits: the ending happens on threads of it.
pub fn finish() {
    let pending = PENDING.lock().unwrap_or_else(PoisonError::into_inner);
    let _ = DONE.wait_timeout_while(pending, GRACE * 2 + GRACE / 2, |n| *n > 0);
}

fn count(up: bool) {
    let mut n = PENDING.lock().unwrap_or_else(PoisonError::into_inner);
    *n = if up { *n + 1 } else { n.saturating_sub(1) };
    DONE.notify_all();
}

/// Looks after the hung-up `child` and the process group that had the
/// foreground of its terminal, and reaps the child.
pub(crate) fn watch(child: Pid, foreground: Option<Pid>) {
    count(true);
    let spawned = std::thread::Builder::new()
        .name("pty-reaper".into())
        .spawn(move || {
            let reaped = end(child, foreground.filter(|g| *g != child));
            count(false);
            if !reaped {
                let _ = rustix::process::waitpid(Some(child), WaitOptions::empty());
            }
        });
    if let Err(e) = spawned {
        count(false);
        tracing::debug!("cannot start reaper thread: {e}");
    }
}

/// Returns whether the child was reaped.
fn end(child: Pid, foreground: Option<Pid>) -> bool {
    let mut reaped = false;
    for signal in [Some(Signal::TERM), Some(Signal::KILL), None] {
        let until = Instant::now() + GRACE;
        loop {
            if !reaped {
                // An error means that there is no such child any more.
                reaped = !matches!(
                    rustix::process::waitpid(Some(child), WaitOptions::NOHANG),
                    Ok(None)
                );
            }
            let child_left = !reaped && !told_to_stay(child);
            let group_left = foreground.is_some_and(|g| exists(g) && !told_to_stay(g));
            if !child_left && !group_left {
                return reaped;
            }
            if Instant::now() >= until {
                break;
            }
            std::thread::sleep(STEP);
        }
        let Some(signal) = signal else { break };
        let left = [(!reaped).then_some(child), foreground];
        for group in left.into_iter().flatten() {
            if exists(group) && !told_to_stay(group) {
                tracing::debug!("process group {group:?} outlived its terminal: {signal:?}");
                let _ = rustix::process::kill_process_group(group, signal);
            }
        }
    }
    reaped
}

fn exists(group: Pid) -> bool {
    rustix::process::test_kill_process_group(group).is_ok()
}

/// Whether the leader of `group` ignores the hang-up.
fn told_to_stay(group: Pid) -> bool {
    std::fs::read_to_string(format!("/proc/{}/status", group.as_raw_nonzero()))
        .is_ok_and(|status| ignores_hangup(&status))
}

fn ignores_hangup(status: &str) -> bool {
    status
        .lines()
        .find_map(|l| l.strip_prefix("SigIgn:"))
        .and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok())
        .is_some_and(|mask| mask & 1 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ignored_hangup_is_told_from_a_caught_one() {
        let caught = "SigIgn:\t0000000000001000\nSigCgt:\t0000000008004441\n";
        assert!(!ignores_hangup(caught));
        assert!(ignores_hangup("Name:\tx\nSigIgn:\t0000000000000001\n"));
        assert!(!ignores_hangup(""));
    }
}
