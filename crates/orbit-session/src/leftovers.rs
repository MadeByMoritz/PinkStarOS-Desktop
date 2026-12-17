// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Helpers of the accessibility bus that stay behind when their session
//! ends. They detach themselves, so nothing else ends them, and logind
//! keeps the session open for as long as one of them runs. Programs the
//! user left running on purpose (tmux, nohup) are not touched.

use std::path::{Path, PathBuf};

use tracing::debug;

/// Names as the kernel tells them, cut to 15 letters.
const HELPERS: [&str; 2] = ["at-spi2-registr", "at-spi-bus-laun"];

/// The control group of this login session, if it has one of its own.
fn session_scope(cgroup: &str) -> Option<&str> {
    let path = cgroup.lines().find_map(|l| l.strip_prefix("0::"))?;
    let name = path.rsplit('/').next()?;
    (name.starts_with("session-") && name.ends_with(".scope")).then_some(path)
}

fn helpers(scope: &Path) -> Vec<libc::pid_t> {
    std::fs::read_to_string(scope.join("cgroup.procs"))
        .unwrap_or_default()
        .lines()
        .filter(|pid| {
            std::fs::read_to_string(format!("/proc/{pid}/comm"))
                .is_ok_and(|name| HELPERS.contains(&name.trim()))
        })
        .filter_map(|pid| pid.parse().ok())
        .collect()
}

/// Ends the helpers of this session.
pub fn end() {
    let own = std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
    let Some(scope) = session_scope(&own) else {
        return;
    };
    let scope = PathBuf::from(format!("/sys/fs/cgroup{scope}"));
    for pid in helpers(&scope) {
        debug!(pid, "ending a helper of the session");
        // SAFETY: kill has no memory effects; the process is in this
        // session and was told by its name a moment ago.
        unsafe { libc::kill(pid, libc::SIGTERM) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_login_session_is_cleaned() {
        let scope = "/user.slice/user-1000.slice/session-13.scope";
        assert_eq!(session_scope(&format!("0::{scope}\n")), Some(scope));
        assert_eq!(
            session_scope("0::/user.slice/user-1000.slice/user@1000.service/app.slice/x.scope\n"),
            None
        );
        assert_eq!(session_scope(""), None);
    }

    #[test]
    fn other_programs_are_left_alone() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let procs = dir.path().join("cgroup.procs");
        std::fs::write(procs, format!("{}\n", std::process::id()))
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(helpers(dir.path()).is_empty());
    }
}
