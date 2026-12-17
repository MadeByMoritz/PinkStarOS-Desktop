// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Events the terminal reports to its frontend.

/// The clipboard an OSC 52 sequence addresses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardKind {
    /// The regular clipboard (`c`).
    Clipboard,
    /// The primary selection (`p`, `s`).
    Primary,
}

/// OSC 133 shell integration marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptMark {
    /// `A`: the prompt starts.
    PromptStart,
    /// `B`: the prompt ends, user input starts.
    CommandStart,
    /// `C`: the command was started.
    CommandExecuted,
    /// `D`: the command finished with this exit code, if reported.
    CommandFinished(Option<i32>),
}

/// How the child process ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitInfo {
    /// Normal exit with this code.
    Code(i32),
    /// Killed by this signal.
    Signal(i32),
}

/// Something the frontend should react to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The window title changed (OSC 0/2, or a pop from the title stack).
    Title(String),
    /// BEL was received.
    Bell,
    /// The program wants to store text in a clipboard (OSC 52).
    ClipboardStore(ClipboardKind, String),
    /// The program wants to read a clipboard (OSC 52 `?`). Only sent when
    /// reading is allowed in the config; answer with
    /// [`crate::Terminal::clipboard_reply`].
    ClipboardLoad(ClipboardKind),
    /// The working directory reported by the shell (OSC 7), as a local path.
    WorkingDirectory(String),
    /// The user activated a link ([`crate::Terminal::activate_link`]).
    OpenUrl(String),
    /// A shell integration mark was set (OSC 133).
    Prompt(PromptMark),
    /// Colours changed (OSC 4/10/11/12/104/110-112); the view is damaged.
    ColorsChanged,
    /// The child process has exited.
    ChildExited(ExitInfo),
}
