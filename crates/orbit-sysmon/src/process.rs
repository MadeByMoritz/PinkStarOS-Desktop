// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Per-process data from `/proc/<pid>/{stat,status,cmdline,io,cgroup}`.
//!
//! `stat` is read on every sample. `status` (for the user), `cmdline` and
//! `cgroup` change only on `exec`, which also changes the name in `stat`, so
//! they are read once per process and again only when the name changes.
//! `io` is read while it is readable; once it answers "permission denied"
//! (another user's process) it is not tried again for that process.

use std::{
    io,
    os::fd::{AsFd, OwnedFd},
    time::Duration,
};

use crate::{
    cgroup::{self, Group},
    parse::{fields, i64_of, lines, set_string, u64_of},
    read::{open_at, read_at, read_from, PidPath},
};

/// Scheduling state from the third field of `stat`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ProcessState {
    /// `R`
    Running,
    /// `S`
    #[default]
    Sleeping,
    /// `D`: uninterruptible, usually waiting for I/O.
    DiskSleep,
    /// `T`: stopped by a signal.
    Stopped,
    /// `t`: stopped by a debugger.
    Traced,
    /// `Z`: exited, waiting for its parent.
    Zombie,
    /// `X`/`x`
    Dead,
    /// `I`: idle kernel thread.
    Idle,
    /// Any other letter.
    Other,
}

impl ProcessState {
    fn from_byte(b: u8) -> Self {
        match b {
            b'R' => Self::Running,
            b'S' => Self::Sleeping,
            b'D' => Self::DiskSleep,
            b'T' => Self::Stopped,
            b't' => Self::Traced,
            b'Z' => Self::Zombie,
            b'X' | b'x' => Self::Dead,
            b'I' => Self::Idle,
            _ => Self::Other,
        }
    }
}

/// Disk I/O of a process.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ProcessIo {
    /// Bytes per second fetched from storage.
    pub read_per_sec: f64,
    /// Bytes per second sent to storage.
    pub write_per_sec: f64,
    /// Bytes fetched from storage since the start.
    pub read_total: u64,
    /// Bytes sent to storage since the start.
    pub written_total: u64,
}

/// One process.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Process {
    /// Process ID.
    pub pid: u32,
    /// Parent process ID (0 for the roots).
    pub ppid: u32,
    /// Kernel name (`comm`, at most 15 bytes).
    pub name: String,
    /// Command line with arguments separated by spaces; empty for kernel
    /// threads and zombies.
    pub cmdline: String,
    pub(crate) argv0_len: usize,
    /// Scheduling state.
    pub state: ProcessState,
    /// Effective user ID.
    pub uid: u32,
    /// Number of threads.
    pub threads: u32,
    /// Nice value, -20 to 19.
    pub nice: i32,
    /// Kernel priority as shown by `top`.
    pub priority: i32,
    /// Start time in clock ticks after boot; together with the PID it
    /// identifies the process.
    pub start_ticks: u64,
    /// CPU usage since the previous sample. 100 means one full core, as in
    /// `top`; divide by the number of cores for a share of the machine.
    pub cpu_percent: f32,
    /// CPU time used so far (user plus system).
    pub cpu_time: Duration,
    /// Resident memory in bytes.
    pub rss: u64,
    /// Virtual memory size in bytes.
    pub virtual_size: u64,
    /// Disk I/O, `None` where `/proc/<pid>/io` is not readable (other
    /// users' processes without privileges).
    pub io: Option<ProcessIo>,
    /// Service, session or application the process belongs to.
    pub group: Group,
    /// Kernel thread (no user space).
    pub kernel_thread: bool,
    pub(crate) ticks: u64,
    pub(crate) io_denied: bool,
}

impl Process {
    /// Base name of the program from the command line, else the kernel name.
    pub fn program(&self) -> &str {
        let argv0 = &self.cmdline[..self.argv0_len.min(self.cmdline.len())];
        let base = argv0.rsplit('/').next().unwrap_or(argv0);
        if base.is_empty() {
            &self.name
        } else {
            base
        }
    }

    /// Start time as time after boot.
    pub fn started_after_boot(&self, ticks_per_second: u64) -> Duration {
        let tps = ticks_per_second.max(1);
        Duration::from_secs(self.start_ticks / tps)
            + Duration::from_nanos((self.start_ticks % tps) * 1_000_000_000 / tps)
    }
}

/// Flag of kernel threads in the ninth `stat` field (`PF_KTHREAD`).
const PF_KTHREAD: u64 = 0x0020_0000;

/// Fields of `stat` used per sample.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct StatLine<'a> {
    pub(crate) pid: u32,
    pub(crate) comm: &'a [u8],
    pub(crate) state: u8,
    pub(crate) ppid: u32,
    pub(crate) flags: u64,
    pub(crate) ticks: u64,
    pub(crate) priority: i32,
    pub(crate) nice: i32,
    pub(crate) threads: u32,
    pub(crate) start_ticks: u64,
    pub(crate) vsize: u64,
    pub(crate) rss_pages: u64,
}

/// Parses `/proc/<pid>/stat`. The name sits in parentheses and may contain
/// spaces and parentheses itself, so the fields start after the *last* `)`.
pub(crate) fn parse_stat(buf: &[u8]) -> Option<StatLine<'_>> {
    let open = buf.iter().position(|&b| b == b'(')?;
    let close = buf.iter().rposition(|&b| b == b')')?;
    if close < open {
        return None;
    }
    let pid = u32::try_from(u64_of(&buf[..open])?).ok()?;
    let comm = &buf[open + 1..close];
    let mut f = fields(&buf[close + 1..]);
    // Field numbers below follow proc(5), starting at 3 for the state.
    let state = *f.next()?.first()?;
    let ppid = u32::try_from(u64_of(f.next()?)?).ok()?; // 4
    let mut f = f.skip(4); // 5..8
    let flags = u64_of(f.next()?)?; // 9
    let mut f = f.skip(4); // 10..13
    let utime = u64_of(f.next()?)?; // 14
    let stime = u64_of(f.next()?)?; // 15
    let mut f = f.skip(2); // 16, 17
    let priority = i32::try_from(i64_of(f.next()?)?).ok()?; // 18
    let nice = i32::try_from(i64_of(f.next()?)?).ok()?; // 19
    let threads = u32::try_from(u64_of(f.next()?)?).ok()?; // 20
    let mut f = f.skip(1); // 21
    let start_ticks = u64_of(f.next()?)?; // 22
    let vsize = u64_of(f.next()?)?; // 23
    let rss_pages = i64_of(f.next()?)?.max(0) as u64; // 24
    Some(StatLine {
        pid,
        comm,
        state,
        ppid,
        flags,
        ticks: utime + stime,
        priority,
        nice,
        threads,
        start_ticks,
        vsize,
        rss_pages,
    })
}

/// Effective UID from `/proc/<pid>/status` (second column of `Uid:`).
pub(crate) fn parse_status_uid(buf: &[u8]) -> Option<u32> {
    lines(buf).find_map(|l| {
        let rest = l.strip_prefix(b"Uid:")?;
        u32::try_from(u64_of(fields(rest).nth(1)?)?).ok()
    })
}

/// `read_bytes` and `write_bytes` from `/proc/<pid>/io`.
pub(crate) fn parse_io(buf: &[u8]) -> Option<(u64, u64)> {
    let mut read = None;
    let mut write = None;
    for l in lines(buf) {
        if let Some(v) = l.strip_prefix(b"read_bytes:") {
            read = u64_of(v);
        } else if let Some(v) = l.strip_prefix(b"write_bytes:") {
            write = u64_of(v);
        }
    }
    Some((read?, write?))
}

/// Descriptors of `stat` and `io` kept open between samples.
///
/// A kept descriptor turns three syscalls per file (open, read, close)
/// into one `pread`. It is also bound to the process, not the PID: once the
/// process exits, reads fail instead of showing a newcomer with the same
/// PID.
#[derive(Debug, Default)]
pub(crate) struct ProcFds {
    stat: Option<OwnedFd>,
    io: Option<OwnedFd>,
}

/// Shared state for reading processes during one sample.
pub(crate) struct Reader<'a, F: AsFd> {
    pub(crate) proc_dir: F,
    pub(crate) buf: &'a mut Vec<u8>,
    pub(crate) path: PidPath,
    pub(crate) page_size: u64,
    pub(crate) ticks_per_second: u64,
    pub(crate) read_io: bool,
    /// How many more descriptors this sample may keep open.
    pub(crate) fd_budget: usize,
}

/// Outcome of refreshing one process.
pub(crate) enum Refresh {
    /// The entry was updated.
    Updated,
    /// The process is gone or unreadable; drop the entry.
    Gone,
    /// The PID now belongs to a different process; start a fresh entry.
    Replaced,
}

impl<F: AsFd> Reader<'_, F> {
    /// Reads `file` of `pid` through the kept descriptor in `slot`, or
    /// opens it (keeping the descriptor while the budget allows).
    fn read_kept(&mut self, pid: u32, file: &str, slot: &mut Option<OwnedFd>) -> io::Result<()> {
        if let Some(fd) = slot.as_ref() {
            if read_from(fd, self.buf).is_ok() {
                self.fd_budget = self.fd_budget.saturating_sub(1);
                return Ok(());
            }
            // The process behind the descriptor has exited; the PID may
            // already belong to a new one, which the path finds.
            *slot = None;
        }
        let fd = open_at(&self.proc_dir, self.path.get(pid, file))?;
        read_from(&fd, self.buf)?;
        if self.fd_budget > 0 {
            self.fd_budget -= 1;
            *slot = Some(fd);
        }
        Ok(())
    }

    /// Updates `p` (which may be a fresh default entry) for `pid`.
    ///
    /// `elapsed_ticks` is the CPU time one core could have used since the
    /// previous sample, `elapsed` the wall time; both `None` on the first
    /// sample of this entry.
    pub(crate) fn refresh(
        &mut self,
        pid: u32,
        p: &mut Process,
        fds: &mut ProcFds,
        elapsed_ticks: Option<f64>,
        elapsed: Option<Duration>,
    ) -> Refresh {
        if self.fd_budget == 0 {
            // Over budget: close what this entry holds so the count of
            // open descriptors really stays bounded.
            *fds = ProcFds::default();
        }
        if self.read_kept(pid, "stat", &mut fds.stat).is_err() {
            return Refresh::Gone;
        }
        let Some(st) = parse_stat(self.buf) else {
            return Refresh::Gone;
        };
        let fresh = p.pid == 0;
        if !fresh && st.start_ticks != p.start_ticks {
            *fds = ProcFds::default();
            return Refresh::Replaced;
        }
        let exec_changed = fresh || p.name.as_bytes() != st.comm;
        let prev_ticks = p.ticks;
        p.pid = pid;
        p.ppid = st.ppid;
        if exec_changed {
            set_string(&mut p.name, st.comm);
        }
        p.state = ProcessState::from_byte(st.state);
        p.kernel_thread = st.flags & PF_KTHREAD != 0;
        p.threads = st.threads;
        p.nice = st.nice;
        p.priority = st.priority;
        p.start_ticks = st.start_ticks;
        p.ticks = st.ticks;
        p.cpu_time = ticks_to_duration(st.ticks, self.ticks_per_second);
        p.virtual_size = st.vsize;
        p.rss = st.rss_pages.saturating_mul(self.page_size);
        p.cpu_percent = match elapsed_ticks {
            Some(t) if !fresh && t > 0.0 => {
                (st.ticks.saturating_sub(prev_ticks) as f64 * 100.0 / t) as f32
            }
            _ => 0.0,
        };
        if exec_changed {
            self.read_identity(pid, p);
        }
        if self.read_io && !p.io_denied && !p.kernel_thread {
            self.read_io(pid, p, &mut fds.io, if fresh { None } else { elapsed });
        } else {
            fds.io = None;
        }
        Refresh::Updated
    }

    fn read_identity(&mut self, pid: u32, p: &mut Process) {
        if read_at(&self.proc_dir, self.path.get(pid, "status"), self.buf).is_ok() {
            if let Some(uid) = parse_status_uid(self.buf) {
                p.uid = uid;
            }
        }
        p.cmdline.clear();
        p.argv0_len = 0;
        if !p.kernel_thread
            && read_at(&self.proc_dir, self.path.get(pid, "cmdline"), self.buf).is_ok()
        {
            let raw = trim_nuls(self.buf);
            let argv0 = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
            p.argv0_len = String::from_utf8_lossy(&raw[..argv0]).len();
            p.cmdline
                .push_str(&String::from_utf8_lossy(raw).replace('\0', " "));
        }
        p.group = if p.kernel_thread {
            Group::Kernel
        } else if read_at(&self.proc_dir, self.path.get(pid, "cgroup"), self.buf).is_ok() {
            cgroup::classify(&String::from_utf8_lossy(self.buf))
        } else {
            Group::Unknown
        };
    }

    fn read_io(
        &mut self,
        pid: u32,
        p: &mut Process,
        slot: &mut Option<OwnedFd>,
        elapsed: Option<Duration>,
    ) {
        match self.read_kept(pid, "io", slot) {
            Ok(()) => {
                let Some((read, written)) = parse_io(self.buf) else {
                    p.io = None;
                    return;
                };
                let rate = |new: u64, old: u64| match elapsed {
                    Some(dt) if dt > Duration::ZERO => {
                        new.saturating_sub(old) as f64 / dt.as_secs_f64()
                    }
                    _ => 0.0,
                };
                let (read_per_sec, write_per_sec) = match p.io {
                    Some(old) => (rate(read, old.read_total), rate(written, old.written_total)),
                    None => (0.0, 0.0),
                };
                p.io = Some(ProcessIo {
                    read_per_sec,
                    write_per_sec,
                    read_total: read,
                    written_total: written,
                });
            }
            Err(e) => {
                if e.kind() == io::ErrorKind::PermissionDenied {
                    p.io_denied = true;
                }
                p.io = None;
            }
        }
    }
}

fn trim_nuls(b: &[u8]) -> &[u8] {
    let end = b.iter().rposition(|&c| c != 0).map_or(0, |i| i + 1);
    &b[..end]
}

fn ticks_to_duration(ticks: u64, tps: u64) -> Duration {
    let tps = tps.max(1);
    Duration::from_secs(ticks / tps) + Duration::from_nanos((ticks % tps) * 1_000_000_000 / tps)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_with_odd_name() {
        let line = b"1234 (we(i)rd) name) S 1 1234 1234 0 -1 4194304 100 0 0 0 250 50 0 0 20 0 3 0 5000 104857600 2560 18446744073709551615 1 1 0 0 0 0 0 0 0 0 0 0 17 2 0 0 0 0 0\n";
        let st = parse_stat(line);
        let Some(st) = st else {
            panic!("no parse");
        };
        assert_eq!(st.pid, 1234);
        assert_eq!(st.comm, b"we(i)rd) name");
        assert_eq!(st.state, b'S');
        assert_eq!(st.ppid, 1);
        assert_eq!(st.ticks, 300);
        assert_eq!(st.priority, 20);
        assert_eq!(st.nice, 0);
        assert_eq!(st.threads, 3);
        assert_eq!(st.start_ticks, 5000);
        assert_eq!(st.vsize, 104_857_600);
        assert_eq!(st.rss_pages, 2560);
        assert_eq!(st.flags & PF_KTHREAD, 0);
    }

    #[test]
    fn stat_truncated() {
        assert!(parse_stat(b"12 (x) S 1 2 3").is_none());
        assert!(parse_stat(b"garbage").is_none());
    }

    #[test]
    fn status_and_io() {
        assert_eq!(
            parse_status_uid(b"Name:\tbash\nUid:\t1000\t1001\t1000\t1000\nGid:\t1\n"),
            Some(1001)
        );
        assert_eq!(parse_status_uid(b"Name:\tx\n"), None);
        assert_eq!(
            parse_io(b"rchar: 1\nwchar: 2\nsyscr: 3\nsyscw: 4\nread_bytes: 4096\nwrite_bytes: 8192\ncancelled_write_bytes: 0\n"),
            Some((4096, 8192))
        );
        assert_eq!(parse_io(b"rchar: 1\n"), None);
    }

    #[test]
    fn program_name() {
        let mut p = Process {
            name: "Web Content".into(),
            cmdline: "/usr/lib/firefox/firefox -contentproc".into(),
            ..Default::default()
        };
        p.argv0_len = "/usr/lib/firefox/firefox".len();
        assert_eq!(p.program(), "firefox");
        p.cmdline.clear();
        p.argv0_len = 0;
        assert_eq!(p.program(), "Web Content");
        assert_eq!(
            Process {
                start_ticks: 250,
                ..Default::default()
            }
            .started_after_boot(100),
            Duration::from_millis(2500)
        );
    }
}
