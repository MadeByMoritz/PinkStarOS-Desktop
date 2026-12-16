// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Terminal emulation core of the PinkStarOS desktop, without user
//! interface.
//!
//! - [`Terminal`]: VT/xterm emulation, scrollback with reflow, selection,
//!   search, damage tracking, colour scheme, input encoding.
//! - [`Pty`] and [`Session`]: the child process on a pseudo terminal and
//!   the glue to an event loop.
//! - [`keys`] and [`mouse`]: keyboard (legacy xterm, modifyOtherKeys,
//!   kitty protocol) and mouse report encoding as pure functions.
//!
//! The frontend only draws what [`Terminal::render_line`] and
//! [`Terminal::cursor`] describe and forwards input.

pub mod base64;
pub mod cell;
pub mod charset;
pub mod color;
pub mod damage;
pub mod event;
pub mod grid;
pub mod hangup;
pub mod keys;
pub mod mouse;
pub mod parser;
pub mod pty;
pub mod row;
pub mod search;
pub mod selection;
pub mod session;
mod term;
pub mod unicode;

pub use cell::{Cell, CellExtra, Color, ColorKind, Flags, Hyperlink, Underline};
pub use color::{Palette, Rgb, Scheme};
pub use damage::{Damage, LineDamage};
pub use event::{ClipboardKind, Event, ExitInfo, PromptMark};
pub use keys::{Key, KeyAction, KeyEvent, KeyModes, KpKey, ModKey, Modifiers};
pub use mouse::{MouseAction, MouseButton, MouseEncoding, MouseEvent, MouseMode};
pub use pty::{Backpressure, Pty, PtyCommand, ReadStatus};
pub use row::Row;
pub use selection::{Point, SelectionKind};
pub use session::Session;
pub use term::{
    Config, CursorInfo, CursorShape, RenderCell, Size, Terminal, MAX_COLS, MAX_PENDING_OUTPUT,
    MAX_ROWS, MAX_TITLE_LEN, MIN_COLS, SYNC_TIMEOUT,
};
