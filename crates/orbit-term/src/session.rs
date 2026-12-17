// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! A terminal connected to a child process: the glue a frontend needs
//! between its event loop, the [`Pty`] and the [`Terminal`].

use std::io;
use std::os::fd::BorrowedFd;

use crate::event::ExitInfo;
use crate::keys::KeyEvent;
use crate::mouse::MouseEvent;
use crate::pty::{Backpressure, Pty, PtyCommand, ReadStatus};
use crate::term::{Config, Size, Terminal};

/// Most bytes processed per [`Session::on_readable`] call, so a program
/// that floods output cannot starve drawing and input handling.
pub const READ_BUDGET: usize = 1024 * 1024;

/// A terminal with its child process.
///
/// Event loop wiring (calloop or similar):
/// - [`Session::pty_fd`] readable: call [`Session::on_readable`].
/// - [`Session::pty_fd`] writable while [`Session::wants_write`]: call
///   [`Session::on_writable`].
/// - [`Session::child_fd`] readable: call [`Session::check_child`].
/// - After any of these, redraw what [`Terminal::take_damage`] reports and
///   handle [`Terminal::take_events`].
pub struct Session {
    term: Terminal,
    pty: Pty,
    buf: Vec<u8>,
    closed: bool,
    exit_reported: bool,
}

impl Session {
    /// Starts `cmd` in a new terminal.
    pub fn spawn(cfg: Config, cmd: &PtyCommand, size: Size) -> io::Result<Session> {
        let term = Terminal::new(cfg, size);
        let pty = Pty::spawn(cmd, term.size())?;
        Ok(Session {
            term,
            pty,
            buf: vec![0; 64 * 1024],
            closed: false,
            exit_reported: false,
        })
    }

    /// The terminal state.
    pub fn terminal(&self) -> &Terminal {
        &self.term
    }

    /// Mutable terminal state (selection, scrolling, reading damage).
    pub fn terminal_mut(&mut self) -> &mut Terminal {
        &mut self.term
    }

    /// The PTY.
    pub fn pty(&self) -> &Pty {
        &self.pty
    }

    /// File descriptor to watch for reading and writing.
    pub fn pty_fd(&self) -> BorrowedFd<'_> {
        self.pty.fd()
    }

    /// File descriptor that becomes readable when the child exits.
    pub fn child_fd(&self) -> Option<BorrowedFd<'_>> {
        self.pty.child_fd()
    }

    /// Whether the PTY is closed (no more output will come).
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// Reads and processes output until the PTY would block or the budget
    /// is used up. Returns true if more data may be pending.
    pub fn on_readable(&mut self) -> io::Result<bool> {
        let mut total = 0;
        while total < READ_BUDGET {
            match self.pty.read(&mut self.buf)? {
                ReadStatus::Data(n) => {
                    total += n;
                    self.term.feed(&self.buf[..n]);
                }
                ReadStatus::WouldBlock => break,
                ReadStatus::Closed => {
                    self.closed = true;
                    self.check_child();
                    break;
                }
            }
        }
        self.pump_output();
        Ok(total >= READ_BUDGET)
    }

    /// Writes queued input.
    pub fn on_writable(&mut self) -> io::Result<()> {
        self.pty.flush()?;
        Ok(())
    }

    /// Whether input waits for the PTY to become writable.
    pub fn wants_write(&self) -> bool {
        self.pty.wants_write()
    }

    /// Reaps the child if it exited and emits
    /// [`crate::Event::ChildExited`] once.
    pub fn check_child(&mut self) -> Option<ExitInfo> {
        match self.pty.try_wait() {
            Ok(Some(info)) => {
                if !self.exit_reported {
                    self.exit_reported = true;
                    self.term.child_exited(info);
                }
                Some(info)
            }
            Ok(None) => None,
            Err(e) => {
                tracing::debug!("waitpid failed: {e}");
                None
            }
        }
    }

    /// Moves replies and encoded input from the terminal to the PTY.
    fn pump_output(&mut self) {
        if !self.term.has_output() {
            return;
        }
        let out = self.term.take_output();
        if self.pty.write(&out).is_err() {
            tracing::warn!("input queue full, dropping {} bytes", out.len());
        }
    }

    /// Sends a key event to the program.
    pub fn key_input(&mut self, ev: &KeyEvent) -> Result<bool, Backpressure> {
        if self.pty.room() < 64 {
            return Err(Backpressure);
        }
        let sent = self.term.key_input(ev);
        self.pump_output();
        Ok(sent)
    }

    /// Sends a mouse event to the program; false means the frontend should
    /// handle it (selection).
    pub fn mouse_input(&mut self, ev: &MouseEvent) -> bool {
        let used = self.term.mouse_input(ev);
        self.pump_output();
        used
    }

    /// Pastes text; refused while the program does not read its input.
    pub fn paste(&mut self, text: &str) -> Result<(), Backpressure> {
        if text.len() + 16 > self.pty.room() {
            return Err(Backpressure);
        }
        self.term.paste(text);
        self.pump_output();
        Ok(())
    }

    /// Reports focus changes (mode 1004).
    pub fn focus(&mut self, focused: bool) {
        self.term.focus(focused);
        self.pump_output();
    }

    /// Sends raw bytes to the program.
    pub fn write(&mut self, bytes: &[u8]) -> Result<(), Backpressure> {
        self.pty.write(bytes)
    }

    /// Answers a clipboard read request.
    pub fn clipboard_reply(&mut self, kind: crate::event::ClipboardKind, text: &str) {
        self.term.clipboard_reply(kind, text);
        self.pump_output();
    }

    /// Resizes terminal and PTY.
    pub fn resize(&mut self, size: Size) -> io::Result<()> {
        self.term.resize(size);
        self.pty.resize(self.term.size())
    }
}
