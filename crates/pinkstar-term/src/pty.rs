// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Pseudo terminal and child process.
//!
//! The master side is non-blocking. A frontend registers [`Pty::fd`] in its
//! event loop (for calloop: a `Generic` source with read interest, plus
//! write interest while [`Pty::wants_write`] is true) and the pidfd from
//! [`Pty::child_fd`] to learn when the child exits, without a SIGCHLD
//! handler that would interfere with other parts of the process.

use std::ffi::{CStr, OsStr, OsString};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rustix::fs::{fcntl_setfl, Mode, OFlags};
use rustix::process::{Pid, PidfdFlags, Signal, WaitOptions};
use rustix::pty::OpenptFlags;
use rustix::termios::{InputModes, OptionalActions, Winsize};

use crate::event::ExitInfo;
use crate::term::Size;

/// Most bytes queued for the child before writes are refused.
pub const MAX_WRITE_QUEUE: usize = 8 * 1024 * 1024;

/// Description of the child process.
#[derive(Debug, Clone, Default)]
pub struct PtyCommand {
    /// Program to run; `None` runs the user's login shell.
    pub program: Option<PathBuf>,
    /// Arguments (without `argv[0]`).
    pub args: Vec<OsString>,
    /// Working directory; `None` keeps the current one.
    pub cwd: Option<PathBuf>,
    /// Extra environment variables.
    pub env: Vec<(OsString, OsString)>,
}

impl PtyCommand {
    /// The user's login shell.
    pub fn login_shell() -> PtyCommand {
        PtyCommand::default()
    }

    /// A program with arguments.
    pub fn program(program: impl Into<PathBuf>, args: &[&str]) -> PtyCommand {
        PtyCommand {
            program: Some(program.into()),
            args: args.iter().map(OsString::from).collect(),
            ..PtyCommand::default()
        }
    }
}

/// The login shell of the current user: the passwd entry, then `$SHELL`,
/// then `/bin/sh`.
pub fn user_shell() -> PathBuf {
    if let Some(s) = passwd_shell() {
        if Path::new(&s).is_absolute() && Path::new(&s).exists() {
            return s;
        }
    }
    match std::env::var_os("SHELL") {
        Some(s) if !s.is_empty() => PathBuf::from(s),
        _ => PathBuf::from("/bin/sh"),
    }
}

fn passwd_shell() -> Option<PathBuf> {
    let uid = rustix::process::getuid().as_raw();
    let mut buf = vec![0u8; 4096];
    loop {
        // SAFETY: passwd is a plain C struct of integers and pointers, for
        // which all-zero bytes are a valid value.
        let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
        let mut result: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: getpwuid_r writes only into `pwd` and `buf`, both valid for
        // the given sizes; `result` points into `pwd` or is null afterwards.
        let rc = unsafe {
            libc::getpwuid_r(
                uid,
                &mut pwd,
                buf.as_mut_ptr().cast(),
                buf.len(),
                &mut result,
            )
        };
        if rc == libc::ERANGE && buf.len() < 1 << 20 {
            buf.resize(buf.len() * 2, 0);
            continue;
        }
        if rc != 0 || result.is_null() || pwd.pw_shell.is_null() {
            return None;
        }
        // SAFETY: pw_shell is a NUL-terminated string inside `buf`, which
        // is still alive here.
        let shell = unsafe { CStr::from_ptr(pwd.pw_shell) };
        if shell.is_empty() {
            return None;
        }
        return Some(PathBuf::from(OsStr::from_bytes(shell.to_bytes())));
    }
}

/// Result of a read from the PTY.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadStatus {
    /// Bytes were read.
    Data(usize),
    /// Nothing available right now.
    WouldBlock,
    /// The child side is closed (the child and all its descendants that
    /// held the terminal have exited).
    Closed,
}

/// Writes were refused because the queue is full.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Backpressure;

impl std::fmt::Display for Backpressure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the program does not read its input fast enough")
    }
}

impl std::error::Error for Backpressure {}

/// A pseudo terminal with a child process on its other side.
pub struct Pty {
    master: OwnedFd,
    pid: Pid,
    pidfd: Option<OwnedFd>,
    queue: Vec<u8>,
    queue_pos: usize,
    exit: Option<ExitInfo>,
}

fn winsize(size: Size) -> Winsize {
    let clamp = |v: usize| u16::try_from(v).unwrap_or(u16::MAX);
    Winsize {
        ws_row: clamp(size.rows),
        ws_col: clamp(size.cols),
        ws_xpixel: clamp(size.cols.saturating_mul(size.cell_width as usize)),
        ws_ypixel: clamp(size.rows.saturating_mul(size.cell_height as usize)),
    }
}

impl Pty {
    /// Opens a PTY of `size` and starts `cmd` in it, in its own session
    /// with the PTY as controlling terminal, `TERM=xterm-256color` and
    /// `COLORTERM=truecolor`.
    pub fn spawn(cmd: &PtyCommand, size: Size) -> io::Result<Pty> {
        let flags = OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC;
        let master = rustix::pty::openpt(flags)?;
        rustix::pty::grantpt(&master)?;
        rustix::pty::unlockpt(&master)?;
        let slave = match rustix::pty::ioctl_tiocgptpeer(&master, flags) {
            Ok(fd) => fd,
            Err(_) => {
                let name = rustix::pty::ptsname(&master, Vec::new())?;
                rustix::fs::open(
                    name.as_c_str(),
                    OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
                    Mode::empty(),
                )?
            }
        };
        let mut t = rustix::termios::tcgetattr(&slave)?;
        t.input_modes |= InputModes::IUTF8;
        rustix::termios::tcsetattr(&slave, OptionalActions::Now, &t)?;
        rustix::termios::tcsetwinsize(&master, winsize(size))?;

        let (program, login) = match &cmd.program {
            Some(p) => (p.clone(), false),
            None => (user_shell(), true),
        };
        let mut c = Command::new(&program);
        if login {
            // A leading dash in argv[0] makes the shell a login shell.
            let name = program.file_name().map(OsStr::as_bytes).unwrap_or(b"sh");
            let mut arg0 = b"-".to_vec();
            arg0.extend_from_slice(name);
            c.arg0(OsStr::from_bytes(&arg0));
        }
        c.args(&cmd.args);
        if let Some(dir) = &cmd.cwd {
            c.current_dir(dir);
        }
        c.env("TERM", "xterm-256color")
            .env("COLORTERM", "truecolor")
            .env("TERM_PROGRAM", "pinkstar-term")
            .env("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"))
            .env_remove("LINES")
            .env_remove("COLUMNS");
        for (k, v) in &cmd.env {
            c.env(k, v);
        }
        c.stdin(Stdio::from(slave.try_clone()?));
        c.stdout(Stdio::from(slave.try_clone()?));
        c.stderr(Stdio::from(slave));
        // SAFETY: the closure runs in the forked child before exec and only
        // performs the async-signal-safe system calls signal, setsid and
        // ioctl; it does not allocate or take locks.
        unsafe {
            c.pre_exec(|| {
                // Ignored signals survive exec. A terminal started from a
                // script or a service may have inherited ignored job
                // control signals; in the shell Ctrl+C would then do
                // nothing to the programs it starts.
                for sig in [
                    libc::SIGINT,
                    libc::SIGQUIT,
                    libc::SIGTSTP,
                    libc::SIGTTIN,
                    libc::SIGTTOU,
                    libc::SIGHUP,
                    libc::SIGTERM,
                    libc::SIGCHLD,
                    libc::SIGALRM,
                    libc::SIGUSR1,
                    libc::SIGUSR2,
                    libc::SIGWINCH,
                    libc::SIGCONT,
                ] {
                    // SAFETY: signal with SIG_DFL is async-signal-safe.
                    libc::signal(sig, libc::SIG_DFL);
                }
                rustix::process::setsid()?;
                // SAFETY: fd 0 is the PTY slave, set up by Command above.
                let stdin = BorrowedFd::borrow_raw(0);
                rustix::process::ioctl_tiocsctty(stdin)?;
                Ok(())
            });
        }
        let child = c.spawn()?;
        let raw = i32::try_from(child.id()).map_err(|_| io::Error::other("pid out of range"))?;
        let pid = Pid::from_raw(raw).ok_or_else(|| io::Error::other("invalid pid"))?;
        // The std handle is not needed: the child is reaped through waitpid.
        drop(child);
        let pidfd = match rustix::process::pidfd_open(pid, PidfdFlags::empty()) {
            Ok(fd) => Some(fd),
            Err(e) => {
                tracing::debug!("pidfd_open not available: {e}");
                None
            }
        };
        fcntl_setfl(&master, OFlags::NONBLOCK | OFlags::RDWR)?;
        tracing::debug!("spawned {} as pid {}", program.display(), raw);
        Ok(Pty {
            master,
            pid,
            pidfd,
            queue: Vec::new(),
            queue_pos: 0,
            exit: None,
        })
    }

    /// The master file descriptor to poll.
    pub fn fd(&self) -> BorrowedFd<'_> {
        self.master.as_fd()
    }

    /// A pidfd that becomes readable when the child exits (Linux 5.3+).
    pub fn child_fd(&self) -> Option<BorrowedFd<'_>> {
        self.pidfd.as_ref().map(AsFd::as_fd)
    }

    /// Process id of the child.
    pub fn pid(&self) -> u32 {
        self.pid.as_raw_nonzero().get().unsigned_abs()
    }

    /// Reads available output without blocking.
    pub fn read(&mut self, buf: &mut [u8]) -> io::Result<ReadStatus> {
        loop {
            match rustix::io::read(&self.master, &mut *buf) {
                Ok(0) => return Ok(ReadStatus::Closed),
                Ok(n) => return Ok(ReadStatus::Data(n)),
                Err(rustix::io::Errno::AGAIN) => return Ok(ReadStatus::WouldBlock),
                Err(rustix::io::Errno::INTR) => continue,
                // Linux reports EIO once the slave side is closed.
                Err(rustix::io::Errno::IO) => return Ok(ReadStatus::Closed),
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// Bytes waiting to be written.
    pub fn queued(&self) -> usize {
        self.queue.len() - self.queue_pos
    }

    /// Room left in the write queue.
    pub fn room(&self) -> usize {
        MAX_WRITE_QUEUE.saturating_sub(self.queued())
    }

    /// Queues bytes for the child and writes as much as possible now.
    pub fn write(&mut self, data: &[u8]) -> Result<(), Backpressure> {
        if data.is_empty() {
            return Ok(());
        }
        if data.len() > self.room() {
            return Err(Backpressure);
        }
        self.queue.extend_from_slice(data);
        if let Err(e) = self.flush() {
            tracing::debug!("pty write failed: {e}");
        }
        Ok(())
    }

    /// Whether queued bytes wait for the PTY to become writable.
    pub fn wants_write(&self) -> bool {
        self.queued() > 0
    }

    /// Writes queued bytes until the PTY would block. Returns whether the
    /// queue is empty.
    pub fn flush(&mut self) -> io::Result<bool> {
        while self.queue_pos < self.queue.len() {
            match rustix::io::write(&self.master, &self.queue[self.queue_pos..]) {
                Ok(n) => self.queue_pos += n,
                Err(rustix::io::Errno::AGAIN) => break,
                Err(rustix::io::Errno::INTR) => continue,
                Err(rustix::io::Errno::IO) => {
                    // The child is gone; nobody will read this any more.
                    self.queue.clear();
                    self.queue_pos = 0;
                    return Ok(true);
                }
                Err(e) => return Err(e.into()),
            }
        }
        if self.queue_pos == self.queue.len() {
            self.queue.clear();
            self.queue_pos = 0;
            if self.queue.capacity() > 64 * 1024 {
                self.queue.shrink_to(4096);
            }
            return Ok(true);
        }
        if self.queue_pos > 64 * 1024 {
            self.queue.drain(..self.queue_pos);
            self.queue_pos = 0;
        }
        Ok(false)
    }

    /// Tells the child about a new size (TIOCSWINSZ; the kernel sends
    /// SIGWINCH to the foreground process group).
    pub fn resize(&self, size: Size) -> io::Result<()> {
        rustix::termios::tcsetwinsize(&self.master, winsize(size))?;
        Ok(())
    }

    /// Reaps the child if it has exited.
    pub fn try_wait(&mut self) -> io::Result<Option<ExitInfo>> {
        if self.exit.is_some() {
            return Ok(self.exit);
        }
        match rustix::process::waitpid(Some(self.pid), WaitOptions::NOHANG) {
            Ok(Some((_, status))) => {
                let info = if let Some(code) = status.exit_status() {
                    ExitInfo::Code(code)
                } else if let Some(sig) = status.terminating_signal() {
                    ExitInfo::Signal(sig)
                } else {
                    return Ok(None);
                };
                self.exit = Some(info);
                self.pidfd = None;
                Ok(Some(info))
            }
            Ok(None) => Ok(None),
            Err(rustix::io::Errno::CHILD) => {
                // Someone else reaped it; report an unknown exit.
                self.exit = Some(ExitInfo::Code(-1));
                Ok(self.exit)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// How the child exited, once known.
    pub fn exit_info(&self) -> Option<ExitInfo> {
        self.exit
    }

    /// Sends a signal to the child's process group (e.g. SIGHUP when a tab
    /// is closed).
    pub fn signal(&self, sig: Signal) -> io::Result<()> {
        if self.exit.is_some() {
            return Ok(());
        }
        rustix::process::kill_process_group(self.pid, sig)?;
        Ok(())
    }

    /// The file descriptor number (for logging).
    pub fn raw_fd(&self) -> i32 {
        self.master.as_raw_fd()
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        // Closing the master hangs up the terminal and the kernel sends
        // SIGHUP to the session; we send it as well in case the child left
        // the session. The child is reaped by a small thread so it never
        // lingers as a zombie and the caller never blocks.
        if self.exit.is_none() && !matches!(self.try_wait(), Ok(Some(_))) {
            let _ = self.signal(Signal::HUP);
            let pid = self.pid;
            let spawned = std::thread::Builder::new()
                .name("pty-reaper".into())
                .spawn(move || {
                    let _ = rustix::process::waitpid(Some(pid), WaitOptions::empty());
                });
            if let Err(e) = spawned {
                tracing::debug!("cannot start reaper thread: {e}");
            }
        }
    }
}
