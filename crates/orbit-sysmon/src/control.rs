// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Signals and priorities.

use std::fmt;

use rustix::{io::Errno, process::Pid};

/// Signals the UI offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Signal {
    /// Ask to quit (`SIGTERM`).
    Terminate,
    /// Kill at once (`SIGKILL`).
    Kill,
    /// Pause (`SIGSTOP`).
    Stop,
    /// Resume a paused process (`SIGCONT`).
    Continue,
}

impl Signal {
    fn raw(self) -> rustix::process::Signal {
        match self {
            Self::Terminate => rustix::process::Signal::TERM,
            Self::Kill => rustix::process::Signal::KILL,
            Self::Stop => rustix::process::Signal::STOP,
            Self::Continue => rustix::process::Signal::CONT,
        }
    }
}

/// Why a process could not be controlled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControlError {
    /// The process belongs to another user or the change needs privileges
    /// (raising the priority, i.e. lowering the nice value).
    PermissionDenied {
        /// Target.
        pid: u32,
    },
    /// The process has exited.
    NoSuchProcess {
        /// Target.
        pid: u32,
    },
    /// PID 0 or a nice value outside -20..=19.
    InvalidArgument,
    /// Anything else the kernel reported.
    Os {
        /// Target.
        pid: u32,
        /// errno value.
        errno: i32,
    },
}

impl fmt::Display for ControlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PermissionDenied { pid } => write!(
                f,
                "permission denied for process {pid}: it belongs to another user or the change needs administrator rights"
            ),
            Self::NoSuchProcess { pid } => write!(f, "process {pid} no longer exists"),
            Self::InvalidArgument => write!(f, "invalid process ID or priority"),
            Self::Os { pid, errno } => write!(f, "process {pid}: system error {errno}"),
        }
    }
}

impl std::error::Error for ControlError {}

fn map(pid: u32, e: Errno) -> ControlError {
    match e {
        Errno::PERM | Errno::ACCESS => ControlError::PermissionDenied { pid },
        Errno::SRCH => ControlError::NoSuchProcess { pid },
        Errno::INVAL => ControlError::InvalidArgument,
        other => ControlError::Os {
            pid,
            errno: other.raw_os_error(),
        },
    }
}

fn pid_of(pid: u32) -> Result<Pid, ControlError> {
    i32::try_from(pid)
        .ok()
        .and_then(Pid::from_raw)
        .ok_or(ControlError::InvalidArgument)
}

/// Sends `signal` to one process (never to a process group).
pub fn send_signal(pid: u32, signal: Signal) -> Result<(), ControlError> {
    rustix::process::kill_process(pid_of(pid)?, signal.raw()).map_err(|e| map(pid, e))
}

/// Sets the nice value (-20 highest priority, 19 lowest). Lowering it below
/// the current value needs `CAP_SYS_NICE` (or an `RLIMIT_NICE`) and fails
/// with [`ControlError::PermissionDenied`] otherwise.
pub fn set_nice(pid: u32, nice: i32) -> Result<(), ControlError> {
    if !(-20..=19).contains(&nice) {
        return Err(ControlError::InvalidArgument);
    }
    rustix::process::setpriority_process(Some(pid_of(pid)?), nice).map_err(|e| map(pid, e))
}

/// Reads the nice value.
pub fn nice(pid: u32) -> Result<i32, ControlError> {
    rustix::process::getpriority_process(Some(pid_of(pid)?)).map_err(|e| map(pid, e))
}

/// Check process identity again before acting on an older snapshot.
pub fn still_running(pid: u32, start_ticks: u64) -> bool {
    std::fs::read(format!("/proc/{pid}/stat"))
        .ok()
        .is_some_and(|s| {
            crate::process::parse_stat(&s).is_some_and(|p| {
                // A zombie only waits for its parent to take note.
                p.pid == pid && p.start_ticks == start_ticks && !matches!(p.state, b'Z' | b'X')
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    #[test]
    fn invalid_targets() {
        assert_eq!(
            send_signal(0, Signal::Continue),
            Err(ControlError::InvalidArgument)
        );
        assert_eq!(set_nice(1, 20), Err(ControlError::InvalidArgument));
        assert_eq!(set_nice(1, -21), Err(ControlError::InvalidArgument));
        assert_eq!(
            send_signal(i32::MAX as u32, Signal::Continue),
            Err(ControlError::NoSuchProcess {
                pid: i32::MAX as u32
            })
        );
    }

    #[test]
    fn permission_errors_are_mapped_without_signalling_foreign_processes() {
        // PID 1 may even belong to the caller in a PID namespace.
        for code in [Errno::PERM, Errno::ACCESS] {
            let error = map(1, code);
            assert_eq!(error, ControlError::PermissionDenied { pid: 1 });
            assert!(error.to_string().contains("permission denied"));
        }
    }

    #[test]
    fn own_child() -> std::io::Result<()> {
        let mut child = Command::new("sleep")
            .arg("30")
            .stdin(Stdio::null())
            .spawn()?;
        let pid = child.id();
        let result = (|| -> Result<(), ControlError> {
            let before = nice(pid)?;
            set_nice(pid, (before + 1).min(19))?;
            assert_eq!(nice(pid)?, (before + 1).min(19));
            if !rustix::process::geteuid().is_root() && before < 19 {
                assert_eq!(
                    set_nice(pid, -20),
                    Err(ControlError::PermissionDenied { pid })
                );
            }
            send_signal(pid, Signal::Stop)?;
            send_signal(pid, Signal::Continue)?;
            send_signal(pid, Signal::Terminate)
        })();
        let status = child.wait()?;
        assert_eq!(result, Ok(()));
        assert!(!status.success());
        Ok(())
    }
}
