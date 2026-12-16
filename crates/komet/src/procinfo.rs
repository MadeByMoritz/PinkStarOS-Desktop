// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! What runs in a terminal: the foreground program and its directory,
//! read from the kernel (`TIOCGPGRP`, `/proc`).

use std::os::fd::BorrowedFd;
use std::path::PathBuf;

/// Process group in the foreground of the terminal behind `pty`.
pub fn foreground(pty: BorrowedFd<'_>) -> Option<u32> {
    let pid = rustix::termios::tcgetpgrp(pty).ok()?;
    u32::try_from(pid.as_raw_nonzero().get()).ok()
}

/// Name of a process as the kernel knows it (at most 15 bytes).
pub fn name(pid: u32) -> Option<String> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    let name = text.trim_end_matches('\n');
    (!name.is_empty()).then(|| name.to_owned())
}

/// Working directory of a process.
pub fn cwd(pid: u32) -> Option<PathBuf> {
    let path = std::fs::read_link(format!("/proc/{pid}/cwd")).ok()?;
    path.is_dir().then_some(path)
}

/// The program a user would say is running: the foreground process
/// group's leader, unless that is the shell itself.
pub fn running_program(pty: BorrowedFd<'_>, shell: u32) -> Option<String> {
    let fg = foreground(pty)?;
    if fg == shell {
        return None;
    }
    name(fg)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn own_process_has_a_name_and_a_directory() {
        let pid = std::process::id();
        assert!(name(pid).is_some());
        assert_eq!(cwd(pid).unwrap(), std::env::current_dir().unwrap());
        assert!(name(u32::MAX - 1).is_none());
        assert!(cwd(u32::MAX - 1).is_none());
    }
}
