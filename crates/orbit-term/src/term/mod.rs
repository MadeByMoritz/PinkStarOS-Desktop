// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The terminal: screen state, modes and the public API for frontends.

mod handler;
mod osc;

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::cell::{Cell, CellExtra, Color, Flags, Hyperlink};
use crate::charset::CharsetState;
use crate::color::{Palette, Rgb, Scheme};
use crate::damage::{Damage, Tracker};
use crate::event::Event;
use crate::grid::{Grid, ReflowPoint};
use crate::keys::{encode_key, KeyEvent, KeyModes};
use crate::mouse::{encode_mouse, MouseAction, MouseButton, MouseEncoding, MouseEvent, MouseMode};
use crate::parser::Parser;
use crate::row::Row;
use crate::selection::{Selection, SelectionKind};

pub use crate::selection::Point;

/// Smallest supported screen width; wide characters need two columns.
pub const MIN_COLS: usize = 2;
/// Largest supported screen width.
pub const MAX_COLS: usize = 4096;
/// Largest supported screen height.
pub const MAX_ROWS: usize = 2048;
/// Longest accepted window title in bytes.
pub const MAX_TITLE_LEN: usize = 4096;
/// Pending replies beyond this size are dropped (a program that floods
/// queries without reading must not make us buffer without limit).
pub const MAX_PENDING_OUTPUT: usize = 1024 * 1024;
/// Synchronized output (mode 2026) ends by itself after this time.
pub const SYNC_TIMEOUT: Duration = Duration::from_millis(150);

/// Cursor shapes (DECSCUSR).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorShape {
    /// A filled block.
    #[default]
    Block,
    /// A line under the character.
    Underline,
    /// A vertical bar before the character.
    Bar,
}

/// Configuration of a terminal.
#[derive(Debug, Clone)]
pub struct Config {
    /// Lines kept in the scrollback.
    pub scrollback_lines: usize,
    /// Upper bound for the scrollback's memory in bytes.
    pub scrollback_bytes: usize,
    /// Colours.
    pub scheme: Scheme,
    /// Default cursor shape (DECSCUSR 0 returns to it).
    pub cursor_shape: CursorShape,
    /// Whether the default cursor blinks.
    pub cursor_blink: bool,
    /// Half period of cursor and text blinking.
    pub blink_interval: Duration,
    /// Programs may store text in the clipboard (OSC 52).
    pub allow_clipboard_write: bool,
    /// Programs may read the clipboard (OSC 52 `?`). Off by default: any
    /// program, including one on a remote host, could read secrets.
    pub allow_clipboard_read: bool,
    /// Characters that count as part of a word for double-click selection,
    /// besides letters and digits.
    pub word_chars: String,
    /// Wheel events on the alternate screen become arrow keys when the
    /// program does not track the mouse (mode 1007 default).
    pub alternate_scroll: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            scrollback_lines: 10_000,
            scrollback_bytes: 256 * 1024 * 1024,
            scheme: Scheme::default(),
            cursor_shape: CursorShape::Block,
            cursor_blink: true,
            blink_interval: Duration::from_millis(600),
            allow_clipboard_write: true,
            allow_clipboard_read: false,
            word_chars: "@-./_~?&=%+#".into(),
            alternate_scroll: true,
        }
    }
}

/// Size of the terminal in cells and pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    /// Columns.
    pub cols: usize,
    /// Rows.
    pub rows: usize,
    /// Width of one cell in pixels (0 if unknown).
    pub cell_width: u32,
    /// Height of one cell in pixels (0 if unknown).
    pub cell_height: u32,
}

impl Size {
    /// A size without pixel information.
    pub fn new(cols: usize, rows: usize) -> Size {
        Size {
            cols,
            rows,
            cell_width: 0,
            cell_height: 0,
        }
    }

    fn clamped(self) -> Size {
        Size {
            cols: self.cols.clamp(MIN_COLS, MAX_COLS),
            rows: self.rows.clamp(1, MAX_ROWS),
            ..self
        }
    }
}

/// The cursor as the frontend should draw it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorInfo {
    /// View row.
    pub row: usize,
    /// Column.
    pub col: usize,
    /// Shape.
    pub shape: CursorShape,
    /// Whether the shape blinks.
    pub blinking: bool,
    /// Whether the cell under the cursor is a wide character.
    pub wide: bool,
}

/// A cell prepared for drawing: colours resolved (inverse, selection,
/// bold-as-bright and dim applied), the text as a string slice.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderCell<'a> {
    /// Column.
    pub col: usize,
    /// Text of the grapheme cluster: base character plus the rest.
    pub ch: char,
    /// Code points after the base character, if any.
    pub cluster: Option<&'a str>,
    /// Text colour.
    pub fg: Rgb,
    /// Background colour.
    pub bg: Rgb,
    /// Underline colour.
    pub underline_color: Rgb,
    /// Attributes (bold, italic, underline style, strike, wide ...).
    pub flags: Flags,
    /// Whether the cell is selected.
    pub selected: bool,
    /// Whether the cell is part of a hyperlink.
    pub link: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Modes {
    pub app_cursor: bool,
    pub app_keypad: bool,
    pub autowrap: bool,
    pub origin: bool,
    pub insert: bool,
    pub newline: bool,
    pub show_cursor: bool,
    pub reverse_video: bool,
    pub bracketed_paste: bool,
    pub focus_events: bool,
    pub alternate_scroll: bool,
    pub lr_margins: bool,
    pub reverse_wrap: bool,
    pub backspace_sends_bs: bool,
    pub cursor_blink: bool,
    pub alt_sends_escape: bool,
    pub mouse: MouseMode,
    pub mouse_encoding: MouseEncoding,
}

impl Modes {
    fn new(cfg: &Config) -> Modes {
        Modes {
            app_cursor: false,
            app_keypad: false,
            autowrap: true,
            origin: false,
            insert: false,
            newline: false,
            show_cursor: true,
            reverse_video: false,
            bracketed_paste: false,
            focus_events: false,
            alternate_scroll: cfg.alternate_scroll,
            lr_margins: false,
            reverse_wrap: false,
            backspace_sends_bs: false,
            cursor_blink: cfg.cursor_blink,
            alt_sends_escape: true,
            mouse: MouseMode::Off,
            mouse_encoding: MouseEncoding::Default,
        }
    }
}

/// The pen: attributes applied to printed characters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pen {
    pub template: Cell,
    pub extra: CellExtra,
}

impl Default for Pen {
    fn default() -> Self {
        Pen {
            template: Cell::BLANK,
            extra: CellExtra::default(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Cursor {
    pub row: usize,
    pub col: usize,
    pub pending_wrap: bool,
    pub pen: Pen,
    pub charsets: CharsetState,
}

#[derive(Debug, Clone)]
pub(crate) struct SavedCursor {
    pub cursor: Cursor,
    pub origin: bool,
    pub autowrap: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DcsKind {
    None,
    RequestStatus,
    GetTermcap,
}

/// Everything except the parser, so the parser can borrow it mutably.
pub(crate) struct State {
    pub cfg: Config,
    pub main: Grid,
    pub alt: Grid,
    pub alt_active: bool,
    pub cursor: Cursor,
    pub saved_main: Option<SavedCursor>,
    pub saved_alt: Option<SavedCursor>,
    pub top: usize,
    pub bottom: usize,
    pub left: usize,
    pub right: usize,
    pub modes: Modes,
    pub tabs: Vec<bool>,
    pub palette: Palette,
    pub title: String,
    pub title_stack: Vec<String>,
    pub events: Vec<Event>,
    pub output: Vec<u8>,
    pub damage: Tracker,
    pub display_offset: usize,
    pub selection: Option<Selection>,
    pub cursor_shape: CursorShape,
    pub cursor_shape_set: bool,
    pub modify_other_keys: u8,
    pub kitty_main: Vec<u8>,
    pub kitty_alt: Vec<u8>,
    pub dcs: DcsKind,
    pub dcs_buf: Vec<u8>,
    pub last_char: Option<char>,
    pub size: Size,
    pub sync_since: Option<Instant>,
    pub blink_epoch: Instant,
    pub focused: bool,
    pub cwd: Option<String>,
    pub link: Option<Arc<Hyperlink>>,
    pub last_mouse_cell: Option<(usize, usize, u32, u32)>,
    /// A program has switched character protection on at some time
    /// (DECSCA, SPA). Until then no cell can be protected and erasing
    /// need not look for protected cells.
    pub protection_used: bool,
    pub mouse_buttons: u8,
}

/// A terminal emulator without user interface.
///
/// Feed it the program's output with [`Terminal::feed`], read what to draw
/// with [`Terminal::render_line`] and [`Terminal::cursor`], redraw what
/// [`Terminal::take_damage`] reports and send [`Terminal::take_output`] to
/// the program (replies and encoded input).
pub struct Terminal {
    parser: Parser,
    st: State,
}

impl Terminal {
    /// A terminal of `size` with `cfg`.
    pub fn new(cfg: Config, size: Size) -> Terminal {
        let size = size.clamped();
        let main = Grid::new(
            size.cols,
            size.rows,
            cfg.scrollback_lines,
            cfg.scrollback_bytes,
        );
        let alt = Grid::new(size.cols, size.rows, 0, 0);
        let st = State {
            modes: Modes::new(&cfg),
            palette: Palette::new(cfg.scheme.clone()),
            cursor_shape: cfg.cursor_shape,
            cfg,
            main,
            alt,
            alt_active: false,
            cursor: Cursor::default(),
            saved_main: None,
            saved_alt: None,
            top: 0,
            bottom: size.rows - 1,
            left: 0,
            right: size.cols - 1,
            tabs: default_tabs(size.cols),
            title: String::new(),
            title_stack: Vec::new(),
            events: Vec::new(),
            output: Vec::new(),
            damage: Tracker::new(size.rows, size.cols),
            display_offset: 0,
            selection: None,
            cursor_shape_set: false,
            modify_other_keys: 0,
            kitty_main: Vec::new(),
            kitty_alt: Vec::new(),
            dcs: DcsKind::None,
            dcs_buf: Vec::new(),
            last_char: None,
            size,
            sync_since: None,
            blink_epoch: Instant::now(),
            focused: true,
            cwd: None,
            link: None,
            last_mouse_cell: None,
            protection_used: false,
            mouse_buttons: 0,
        };
        Terminal {
            parser: Parser::new(),
            st,
        }
    }

    /// Processes output of the program.
    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.advance(&mut self.st, bytes);
    }

    /// Damage since the last call. While a program holds synchronized
    /// output (mode 2026), nothing is reported until it ends or
    /// [`SYNC_TIMEOUT`] passes.
    pub fn take_damage(&mut self) -> Damage {
        if let Some(since) = self.st.sync_since {
            if since.elapsed() < SYNC_TIMEOUT {
                return Damage::None;
            }
            self.st.sync_since = None;
        }
        self.st.damage.take()
    }

    /// When synchronized output will time out, if it is active. The
    /// frontend should check [`Terminal::take_damage`] again at that time.
    pub fn sync_deadline(&self) -> Option<Instant> {
        self.st.sync_since.map(|s| s + SYNC_TIMEOUT)
    }

    /// Takes the events collected so far.
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.st.events)
    }

    /// Takes the bytes to send to the program (replies to queries and
    /// encoded keyboard, mouse and paste input).
    pub fn take_output(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.st.output)
    }

    /// Whether output for the program is pending.
    pub fn has_output(&self) -> bool {
        !self.st.output.is_empty()
    }

    /// Current size.
    pub fn size(&self) -> Size {
        self.st.size
    }

    /// Current window title.
    pub fn title(&self) -> &str {
        &self.st.title
    }

    /// Working directory reported by the shell (OSC 7).
    pub fn working_directory(&self) -> Option<&str> {
        self.st.cwd.as_deref()
    }

    /// Whether the alternate screen is shown.
    pub fn is_alt_screen(&self) -> bool {
        self.st.alt_active
    }

    /// Whether a program tracks the mouse (then the frontend forwards mouse
    /// events instead of selecting, unless Shift is held).
    pub fn mouse_tracking(&self) -> bool {
        self.st.modes.mouse != MouseMode::Off
    }

    /// Whether reverse video (DECSCNM) is on; [`Terminal::render_line`]
    /// already applies it.
    pub fn reverse_video(&self) -> bool {
        self.st.modes.reverse_video
    }

    /// The colour palette in effect.
    pub fn palette(&self) -> &Palette {
        &self.st.palette
    }

    /// Default background in effect (honours reverse video), for clearing
    /// the area around the cell grid.
    pub fn background(&self) -> Rgb {
        if self.st.modes.reverse_video {
            self.st.palette.foreground()
        } else {
            self.st.palette.background()
        }
    }

    /// Approximate memory used by the screens and the scrollback.
    pub fn memory_bytes(&self) -> usize {
        self.st.main.memory_bytes() + self.st.alt.memory_bytes()
    }

    /// Number of lines in the scrollback.
    pub fn history_len(&self) -> usize {
        self.st.grid().history_len()
    }

    /// Changes the scrollback limits.
    pub fn set_scrollback(&mut self, lines: usize, bytes: usize) {
        self.st.cfg.scrollback_lines = lines;
        self.st.cfg.scrollback_bytes = bytes;
        let evicted = self.st.main.set_history_limits(lines, bytes);
        self.st.after_evict(evicted);
        self.st.damage.full();
    }

    /// Applies a changed configuration to a running terminal (live reload
    /// of the settings file). Colours restart from the new scheme, which
    /// drops changes a program made with OSC 4/10/11/12. The cursor takes
    /// the new default shape and blinking unless the program chose its own
    /// with DECSCUSR.
    pub fn set_config(&mut self, cfg: &Config) {
        let st = &mut self.st;
        if st.cfg.scheme != cfg.scheme {
            st.palette = Palette::new(cfg.scheme.clone());
            st.events.push(Event::ColorsChanged);
        }
        if !st.cursor_shape_set {
            st.cursor_shape = cfg.cursor_shape;
            st.modes.cursor_blink = cfg.cursor_blink;
        }
        let limits_changed = st.cfg.scrollback_lines != cfg.scrollback_lines
            || st.cfg.scrollback_bytes != cfg.scrollback_bytes;
        st.cfg = cfg.clone();
        if limits_changed {
            self.set_scrollback(cfg.scrollback_lines, cfg.scrollback_bytes);
        }
        self.st.damage.full();
    }

    /// Resizes the screen. The main screen rewraps its lines; cursor,
    /// saved cursor and selection follow the text.
    pub fn resize(&mut self, size: Size) {
        let size = size.clamped();
        let old = self.st.size;
        self.st.size = size;
        if old.cols == size.cols && old.rows == size.rows {
            return;
        }
        self.st.resize(size);
    }

    /// The cursor, if it is visible in the current view.
    pub fn cursor(&self) -> Option<CursorInfo> {
        let st = &self.st;
        if !st.modes.show_cursor {
            return None;
        }
        let row = st.cursor.row + st.display_offset;
        if row >= st.size.rows {
            return None;
        }
        let col = st.cursor.col.min(st.size.cols - 1);
        let cell = st.grid().row(st.cursor.row).cell(col);
        Some(CursorInfo {
            row,
            col,
            shape: st.cursor_shape,
            blinking: st.modes.cursor_blink,
            wide: cell.flags.contains(Flags::WIDE),
        })
    }

    /// Whether blinking things (cursor, SGR 5 text) are in their visible
    /// phase at `now`. The phase restarts with every key press so the cursor
    /// is visible while typing; there is no timer inside the library.
    pub fn blink_visible(&self, now: Instant) -> bool {
        let iv = self.st.cfg.blink_interval.as_millis().max(1);
        let t = now
            .saturating_duration_since(self.st.blink_epoch)
            .as_millis();
        (t / iv).is_multiple_of(2)
    }

    /// When the blink phase changes next after `now`.
    pub fn next_blink_change(&self, now: Instant) -> Instant {
        let iv = self.st.cfg.blink_interval.as_millis().max(1);
        let t = now
            .saturating_duration_since(self.st.blink_epoch)
            .as_millis();
        let next = (t / iv + 1) * iv;
        self.st.blink_epoch + Duration::from_millis(u64::try_from(next).unwrap_or(u64::MAX))
    }

    /// Restarts the blink phase (visible).
    pub fn reset_blink(&mut self) {
        self.st.blink_epoch = Instant::now();
    }

    /// The row at view row `row` (0 = top of the visible area). Rows from
    /// the scrollback may store fewer cells than the width; missing cells
    /// are blank ([`Row::cell`] handles that).
    pub fn view_row(&self, row: usize) -> &Row {
        let st = &self.st;
        let g = st.grid();
        let idx = (g.history_len() + row.min(st.size.rows - 1)).saturating_sub(st.display_offset);
        g.line(idx).unwrap_or_else(|| g.row(0))
    }

    /// Plain text of a view row.
    pub fn view_text(&self, row: usize) -> String {
        self.view_row(row).text()
    }

    /// Plain text of the whole visible screen, one line per row.
    pub fn screen_text(&self) -> String {
        let mut s = String::new();
        for r in 0..self.st.size.rows {
            s.push_str(&self.view_text(r));
            s.push('\n');
        }
        s
    }

    /// Fills `out` with the cells of view row `row`, ready to draw.
    pub fn render_line<'a>(&'a self, row: usize, out: &mut Vec<RenderCell<'a>>) {
        out.clear();
        let st = &self.st;
        let r = self.view_row(row);
        let abs = st.view_abs(row);
        let sel = st
            .selection
            .as_ref()
            .and_then(|s| s.range(st.grid(), &st.cfg.word_chars));
        let pal = &st.palette;
        let reverse = st.modes.reverse_video;
        for col in 0..st.size.cols {
            let c = r.cell(col);
            let extra = r.extra(c);
            let mut fg_c = c.fg;
            if st.palette.scheme().bold_is_bright && c.flags.contains(Flags::BOLD) {
                if let crate::cell::ColorKind::Indexed(i @ 0..=7) = fg_c.kind() {
                    fg_c = Color::indexed(i + 8);
                }
            }
            let mut fg = pal.resolve(fg_c, true);
            let mut bg = pal.resolve(c.bg, false);
            if c.flags.contains(Flags::DIM) {
                fg = fg.mix(bg, 100);
            }
            if c.flags.contains(Flags::INVERSE) != reverse {
                std::mem::swap(&mut fg, &mut bg);
            }
            if c.flags.contains(Flags::HIDDEN) {
                fg = bg;
            }
            let selected =
                sel.is_some_and(|(s, e, block)| crate::selection::contains(s, e, block, abs, col));
            if selected {
                bg = pal.scheme().selection_background;
                if let Some(f) = pal.scheme().selection_foreground {
                    fg = f;
                }
            }
            let ul = extra.map_or(Color::DEFAULT, |e| e.underline_color);
            let underline_color = if ul.is_default() {
                fg
            } else {
                pal.resolve(ul, true)
            };
            out.push(RenderCell {
                col,
                ch: c.ch,
                cluster: extra.and_then(|e| e.cluster.as_deref()),
                fg,
                bg,
                underline_color,
                flags: c.flags,
                selected,
                link: extra.is_some_and(|e| e.link.is_some()),
            });
        }
    }

    /// Encodes a key event and queues it for the program. Returns whether
    /// anything was produced. Scrolls the view to the bottom.
    pub fn key_input(&mut self, ev: &KeyEvent) -> bool {
        let modes = self.key_modes();
        let bytes = encode_key(ev, &modes);
        if bytes.is_empty() {
            return false;
        }
        self.reset_blink();
        self.scroll_to_bottom();
        self.st.write_output(&bytes);
        true
    }

    /// The key modes in effect (for frontends that encode keys themselves).
    pub fn key_modes(&self) -> KeyModes {
        let m = &self.st.modes;
        KeyModes {
            app_cursor: m.app_cursor,
            app_keypad: m.app_keypad,
            newline: m.newline,
            backspace_sends_bs: m.backspace_sends_bs,
            alt_sends_escape: m.alt_sends_escape,
            modify_other_keys: self.st.modify_other_keys,
            kitty_flags: self.st.kitty_flags(),
        }
    }

    /// Handles a mouse event. Returns true when it was reported to the
    /// program (or turned into arrow keys by alternate scroll); false means
    /// the frontend should use it itself (selection, scrolling).
    pub fn mouse_input(&mut self, ev: &MouseEvent) -> bool {
        let st = &mut self.st;
        let mode = st.modes.mouse;
        if mode == MouseMode::Off {
            if st.alt_active && st.modes.alternate_scroll && ev.action == MouseAction::Press {
                let key: &[u8] = match (ev.button, st.modes.app_cursor) {
                    (MouseButton::WheelUp, false) => b"\x1b[A",
                    (MouseButton::WheelUp, true) => b"\x1bOA",
                    (MouseButton::WheelDown, false) => b"\x1b[B",
                    (MouseButton::WheelDown, true) => b"\x1bOB",
                    _ => return false,
                };
                st.write_output(key);
                return true;
            }
            return false;
        }
        let mut ev = *ev;
        ev.col = ev.col.min(st.size.cols - 1);
        ev.row = ev.row.min(st.size.rows - 1);
        match ev.action {
            MouseAction::Press if !ev.button.is_wheel() => {
                st.mouse_buttons = st.mouse_buttons.saturating_add(1)
            }
            MouseAction::Release => st.mouse_buttons = st.mouse_buttons.saturating_sub(1),
            _ => {}
        }
        if ev.action == MouseAction::Motion {
            let key = if st.modes.mouse_encoding == MouseEncoding::SgrPixels {
                (ev.col, ev.row, ev.x, ev.y)
            } else {
                (ev.col, ev.row, 0, 0)
            };
            if st.last_mouse_cell == Some(key) {
                return true;
            }
            st.last_mouse_cell = Some(key);
        }
        match encode_mouse(&ev, mode, st.modes.mouse_encoding) {
            Some(b) => {
                st.write_output(&b);
                true
            }
            None => true,
        }
    }

    /// Pastes text: bracketed when the program asked for it, with control
    /// characters that could end the bracket or inject commands removed.
    pub fn paste(&mut self, text: &str) {
        let mut out = Vec::with_capacity(text.len() + 12);
        if self.st.modes.bracketed_paste {
            out.extend_from_slice(b"\x1b[200~");
            for c in text.chars() {
                if c == '\x1b' || (c.is_control() && !matches!(c, '\n' | '\r' | '\t')) {
                    continue;
                }
                let mut b = [0; 4];
                out.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
            }
            out.extend_from_slice(b"\x1b[201~");
        } else {
            let mut prev_cr = false;
            for c in text.chars() {
                match c {
                    '\n' if prev_cr => {}
                    '\n' => out.push(b'\r'),
                    '\x1b' => {}
                    c if c.is_control() && !matches!(c, '\r' | '\t' | '\x08' | '\x7f') => {}
                    c => {
                        let mut b = [0; 4];
                        out.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
                    }
                }
                prev_cr = c == '\r';
            }
        }
        self.scroll_to_bottom();
        self.st.write_output(&out);
    }

    /// Reports a focus change (mode 1004) and remembers it for drawing an
    /// unfocused cursor.
    pub fn focus(&mut self, focused: bool) {
        if self.st.focused == focused {
            return;
        }
        self.st.focused = focused;
        if self.st.modes.focus_events {
            self.st
                .write_output(if focused { b"\x1b[I" } else { b"\x1b[O" });
        }
        let r = self.st.cursor.row + self.st.display_offset;
        self.st.damage.mark_row(r);
    }

    /// Whether the terminal has keyboard focus.
    pub fn is_focused(&self) -> bool {
        self.st.focused
    }

    /// Answers an OSC 52 read request ([`Event::ClipboardLoad`]).
    pub fn clipboard_reply(&mut self, kind: crate::event::ClipboardKind, text: &str) {
        if !self.st.cfg.allow_clipboard_read {
            return;
        }
        let sel = match kind {
            crate::event::ClipboardKind::Clipboard => 'c',
            crate::event::ClipboardKind::Primary => 'p',
        };
        let reply = format!(
            "\x1b]52;{sel};{}\x1b\\",
            crate::base64::encode(text.as_bytes())
        );
        self.st.write_output(reply.as_bytes());
    }

    /// Records that the child process exited; emits [`Event::ChildExited`].
    pub fn child_exited(&mut self, info: crate::event::ExitInfo) {
        self.st.events.push(Event::ChildExited(info));
    }

    // ---- scrolling the view ----

    /// Lines the view is scrolled back.
    pub fn display_offset(&self) -> usize {
        self.st.display_offset
    }

    /// Scrolls the view; positive values go back in history.
    pub fn scroll_lines(&mut self, delta: isize) {
        let max = self.st.grid().history_len();
        let new = if delta >= 0 {
            self.st
                .display_offset
                .saturating_add(delta.unsigned_abs())
                .min(max)
        } else {
            self.st.display_offset.saturating_sub(delta.unsigned_abs())
        };
        if new != self.st.display_offset {
            self.st.display_offset = new;
            self.st.damage.full();
        }
    }

    /// Scrolls by pages (screen height minus one line).
    pub fn scroll_pages(&mut self, pages: isize) {
        let page = (self.st.size.rows.max(2) - 1) as isize;
        self.scroll_lines(pages.saturating_mul(page));
    }

    /// Shows the newest lines.
    pub fn scroll_to_bottom(&mut self) {
        if self.st.display_offset != 0 {
            self.st.display_offset = 0;
            self.st.damage.full();
        }
    }

    /// Shows the oldest lines.
    pub fn scroll_to_top(&mut self) {
        let max = self.st.grid().history_len();
        self.scroll_lines(max as isize);
    }

    /// Jumps to the previous (`up`) or next shell prompt marked with
    /// OSC 133. Returns false when there is none.
    pub fn scroll_to_prompt(&mut self, up: bool) -> bool {
        let g = self.st.grid();
        let top = g.history_len().saturating_sub(self.st.display_offset);
        let found = if up {
            (0..top)
                .rev()
                .find(|&i| g.line(i).is_some_and(Row::is_prompt))
        } else {
            (top + 1..g.history_len() + 1).find(|&i| g.line(i).is_some_and(Row::is_prompt))
        };
        match found {
            Some(i) => {
                let off = g.history_len().saturating_sub(i);
                self.st.display_offset = off;
                self.st.damage.full();
                true
            }
            None => false,
        }
    }

    /// Scrolls so that absolute line `line` is visible.
    pub fn scroll_to_line(&mut self, line: u64) {
        let g = self.st.grid();
        let Some(idx) = g.index_of_abs(line) else {
            return;
        };
        let h = g.history_len();
        let rows = self.st.size.rows;
        let top = h.saturating_sub(self.st.display_offset);
        if idx >= top && idx < top + rows {
            return;
        }
        let new_top = idx.saturating_sub(rows / 2).min(h);
        self.st.display_offset = h - new_top;
        self.st.damage.full();
    }

    // ---- points, selection, search ----

    /// The absolute position of a view cell.
    pub fn view_point(&self, row: usize, col: usize) -> Point {
        Point {
            line: self.st.view_abs(row.min(self.st.size.rows - 1)),
            col: col.min(self.st.size.cols - 1),
        }
    }

    /// The view row of an absolute line, if visible.
    pub fn view_row_of(&self, line: u64) -> Option<usize> {
        let first = self.st.view_abs(0);
        let r = usize::try_from(line.checked_sub(first)?).ok()?;
        (r < self.st.size.rows).then_some(r)
    }

    /// Starts a selection at a view cell.
    pub fn selection_start(&mut self, row: usize, col: usize, kind: SelectionKind) {
        let p = self.view_point(row, col);
        self.st.selection = Some(Selection::new(kind, p));
        self.st.damage.full();
    }

    /// Extends the selection to a view cell.
    pub fn selection_update(&mut self, row: usize, col: usize) {
        let p = self.view_point(row, col);
        if let Some(s) = &mut self.st.selection {
            s.update(p);
            self.st.damage.full();
        }
    }

    /// Selects the range between two absolute points (e.g. a search match).
    pub fn select_range(&mut self, start: Point, end: Point) {
        let mut s = Selection::new(SelectionKind::Simple, start);
        s.update(end);
        s.force_nonempty();
        self.st.selection = Some(s);
        self.st.damage.full();
    }

    /// Removes the selection.
    pub fn selection_clear(&mut self) {
        if self.st.selection.take().is_some() {
            self.st.damage.full();
        }
    }

    /// The selected range as (start, end, block), inclusive.
    pub fn selection_range(&self) -> Option<(Point, Point, bool)> {
        self.st
            .selection
            .as_ref()
            .and_then(|s| s.range(self.st.grid(), &self.st.cfg.word_chars))
    }

    /// Whether the cell at a view position is selected.
    pub fn is_selected(&self, row: usize, col: usize) -> bool {
        let abs = self.st.view_abs(row);
        self.selection_range()
            .is_some_and(|(s, e, b)| crate::selection::contains(s, e, b, abs, col))
    }

    /// Text of the selection with line breaks where lines really end.
    pub fn selection_text(&self) -> Option<String> {
        let (s, e, block) = self.selection_range()?;
        Some(crate::selection::text(self.st.grid(), s, e, block))
    }

    /// Searches for `needle` starting after (or, backwards, before) `from`.
    /// Without `from` the search starts at the bottom (backwards) or top.
    pub fn search(
        &self,
        needle: &str,
        from: Option<Point>,
        backwards: bool,
        case_sensitive: bool,
    ) -> Option<(Point, Point)> {
        crate::search::find(self.st.grid(), needle, from, backwards, case_sensitive)
    }

    /// The URL (OSC 8 link or detected URL) at a view cell with its range.
    pub fn url_at(&self, row: usize, col: usize) -> Option<(String, Point, Point)> {
        let p = self.view_point(row, col);
        let r = self.view_row(row);
        if let Some(link) = r.extra(r.cell(p.col)).and_then(|e| e.link.clone()) {
            return Some((link.uri.clone(), p, p));
        }
        crate::search::url_at(self.st.grid(), p)
    }

    /// The OSC 8 hyperlink at a view cell.
    pub fn hyperlink_at(&self, row: usize, col: usize) -> Option<Arc<Hyperlink>> {
        let r = self.view_row(row);
        r.extra(r.cell(col)).and_then(|e| e.link.clone())
    }

    /// Emits [`Event::OpenUrl`] for the link at a view cell (Ctrl+click).
    pub fn activate_link(&mut self, row: usize, col: usize) -> bool {
        match self.url_at(row, col) {
            Some((url, _, _)) => {
                self.st.events.push(Event::OpenUrl(url));
                true
            }
            None => false,
        }
    }

    /// Text of absolute line `line` (for tests and tools).
    pub fn line_text(&self, line: u64) -> Option<String> {
        let g = self.st.grid();
        g.index_of_abs(line).and_then(|i| g.line(i)).map(Row::text)
    }

    /// The text of the whole scrollback and screen.
    pub fn all_text(&self) -> String {
        let g = self.st.grid();
        let mut s = String::new();
        for i in 0..g.total_len() {
            if let Some(r) = g.line(i) {
                s.push_str(&r.text());
                if !r.is_wrapped() {
                    s.push('\n');
                }
            }
        }
        s
    }
}

fn default_tabs(cols: usize) -> Vec<bool> {
    (0..cols).map(|c| c % 8 == 0 && c != 0).collect()
}

impl State {
    pub(crate) fn grid(&self) -> &Grid {
        if self.alt_active {
            &self.alt
        } else {
            &self.main
        }
    }

    pub(crate) fn grid_mut(&mut self) -> &mut Grid {
        if self.alt_active {
            &mut self.alt
        } else {
            &mut self.main
        }
    }

    pub(crate) fn kitty_flags(&self) -> u8 {
        let stack = if self.alt_active {
            &self.kitty_alt
        } else {
            &self.kitty_main
        };
        stack.last().copied().unwrap_or(0)
    }

    pub(crate) fn kitty_stack_mut(&mut self) -> &mut Vec<u8> {
        if self.alt_active {
            &mut self.kitty_alt
        } else {
            &mut self.kitty_main
        }
    }

    /// Absolute line of a view row.
    pub(crate) fn view_abs(&self, row: usize) -> u64 {
        let g = self.grid();
        (g.abs_of_screen(0) + row as u64).saturating_sub(self.display_offset as u64)
    }

    pub(crate) fn write_output(&mut self, bytes: &[u8]) {
        if self.output.len() + bytes.len() > MAX_PENDING_OUTPUT {
            tracing::warn!("terminal reply buffer full, dropping {} bytes", bytes.len());
            return;
        }
        self.output.extend_from_slice(bytes);
    }

    /// Bookkeeping after scrollback lines were evicted.
    pub(crate) fn after_evict(&mut self, evicted: usize) {
        if evicted == 0 {
            return;
        }
        let max = self.grid().history_len();
        if self.display_offset > max {
            self.display_offset = max;
            self.damage.full();
        }
        let first = self.grid().dropped();
        if let Some(sel) = &self.selection {
            if sel.min_line() < first {
                self.selection = None;
                self.damage.full();
            }
        }
    }

    fn resize(&mut self, size: Size) {
        let (cols, rows) = (size.cols, size.rows);
        self.selection_points_reflow(cols, rows);
        self.tabs = default_tabs(cols);
        self.top = 0;
        self.bottom = rows - 1;
        self.left = 0;
        self.right = cols - 1;
        self.display_offset = 0;
        self.damage.resize(rows, cols);
        self.last_mouse_cell = None;
    }

    /// Reflows the main screen and resizes the alternate one, keeping the
    /// cursor, the saved cursors and the selection on their text.
    fn selection_points_reflow(&mut self, cols: usize, rows: usize) {
        let sel_points = self
            .selection
            .as_ref()
            .filter(|_| !self.alt_active)
            .map(|s| s.points());
        // Main grid: cursor is the live cursor, or the saved one while the
        // alternate screen is active (1049 saved it on entry).
        let main_hist = self.main.history_len();
        let main_dropped = self.main.dropped();
        let (main_cursor, saved_cursor) = if self.alt_active {
            let c = self
                .saved_main
                .as_ref()
                .map(|s| (s.cursor.row, s.cursor.col))
                .unwrap_or((0, 0));
            (c, None)
        } else {
            (
                (self.cursor.row, self.cursor.col),
                self.saved_main
                    .as_ref()
                    .map(|s| (s.cursor.row, s.cursor.col)),
            )
        };
        let to_idx = |line: u64| usize::try_from(line.saturating_sub(main_dropped)).ok();
        let mut pts: Vec<ReflowPoint> = vec![Some((main_hist + main_cursor.0, main_cursor.1))];
        pts.push(saved_cursor.map(|(r, c)| (main_hist + r, c)));
        if let Some((a, b)) = sel_points {
            pts.push(to_idx(a.line).map(|i| (i, a.col)));
            pts.push(to_idx(b.line).map(|i| (i, b.col)));
        }
        self.main.reflow(cols, rows, &mut pts);
        let new_hist = self.main.history_len();
        let new_dropped = self.main.dropped();
        let to_screen =
            |p: ReflowPoint| p.map(|(i, c)| (i.saturating_sub(new_hist).min(rows - 1), c));
        if let Some((r, c)) = to_screen(pts[0]) {
            if self.alt_active {
                if let Some(s) = &mut self.saved_main {
                    s.cursor.row = r;
                    s.cursor.col = c;
                    s.cursor.pending_wrap = false;
                }
            } else {
                self.cursor.row = r;
                self.cursor.col = c;
                self.cursor.pending_wrap = false;
            }
        }
        if !self.alt_active {
            if let (Some(s), Some((r, c))) = (&mut self.saved_main, to_screen(pts[1])) {
                s.cursor.row = r;
                s.cursor.col = c;
            }
        }
        if sel_points.is_some() {
            match (pts.get(2).copied().flatten(), pts.get(3).copied().flatten()) {
                (Some((ai, ac)), Some((bi, bc))) => {
                    let a = Point {
                        line: new_dropped + ai as u64,
                        col: ac,
                    };
                    let b = Point {
                        line: new_dropped + bi as u64,
                        col: bc,
                    };
                    if let Some(s) = &mut self.selection {
                        s.set_points(a, b);
                    }
                }
                _ => self.selection = None,
            }
        }
        // The alternate screen is redrawn by its program; just cut or pad.
        let alt_cursor = if self.alt_active { self.cursor.row } else { 0 };
        let new_alt_row = self.alt.resize_simple(cols, rows, alt_cursor);
        if self.alt_active {
            self.cursor.row = new_alt_row;
            self.cursor.col = self.cursor.col.min(cols - 1);
            self.cursor.pending_wrap = false;
            self.selection = None;
        }
        if let Some(s) = &mut self.saved_alt {
            s.cursor.row = s.cursor.row.min(rows - 1);
            s.cursor.col = s.cursor.col.min(cols - 1);
        }
        if let Some(s) = &mut self.saved_main {
            s.cursor.row = s.cursor.row.min(rows - 1);
            s.cursor.col = s.cursor.col.min(cols - 1);
        }
    }
}
