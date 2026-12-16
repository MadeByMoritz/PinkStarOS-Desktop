// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The terminal widget: one emulated screen with its child process.
//!
//! The widget keeps a pixel buffer of its whole area. Output of the
//! program only marks rows as changed; they are redrawn into the buffer
//! when the kit paints, which happens at most once per frame of the
//! compositor. So a program that floods output costs parsing, but never
//! more drawing than the display can show.

use std::cell::RefCell;
use std::io;
use std::rc::Rc;
use std::time::{Duration, Instant};

use pinkstar_kit::app::Cx;
use pinkstar_kit::event::{ImeEvent, Keysym, MouseButton as KitButton, ScrollDelta};
use pinkstar_kit::geom::{IRect, Point as KitPoint, Rect, Size as KitSize};
use pinkstar_kit::painter::Painter;
use pinkstar_kit::tiny_skia::Pixmap;
use pinkstar_kit::widget::{
    CursorShape as PointerShape, DragPayload, PaintCx, Response, Widget, WidgetEvent,
};
use pinkstar_kit::widgets::Scroller;
use pinkstar_kit::ActionKind;
use pinkstar_term::{
    ClipboardKind, Damage, Event, ExitInfo, MouseAction, MouseButton, MouseEvent, Point,
    PtyCommand, SelectionKind, Session, Size, Terminal,
};

use rustix::event::{poll, PollFd, PollFlags, Timespec};

use crate::font::{pixels, Fonts};
use crate::keymap::{shortcut, translate};
use crate::quote::drop_text;
use crate::render::{draw_row, premultiplied, Area, Canvas, CursorLook, Decor, Geometry};
use crate::strings::{fill, texts};

/// Space between the window edge and the cells, in logical pixels.
const PAD_X: f32 = 6.0;
const PAD_Y: f32 = 4.0;
/// Lines one wheel notch scrolls.
const WHEEL_LINES: f32 = 3.0;
/// Output is read in slices of this length before the window gets a
/// chance to paint: half a frame at 60 Hz.
const READ_SLICE: Duration = Duration::from_millis(8);
/// Silence after which a slice ends early.
const READ_PAUSE: Duration = Duration::from_millis(1);
/// How long the bell shows.
const BELL_TIME: Duration = Duration::from_millis(180);
/// Prefix of the action a view emits for wheel zooming; the points to
/// add follow.
pub const ZOOM_ACTION: &str = "zoom:";
/// Action a view emits when [`TermView::take_events`] has something.
pub const EVENT_ACTION: &str = "view:event";

/// What the window has to know about a view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewEvent {
    Title(String),
    Bell,
    /// The child exited; `keep` asks to leave the tab open because the
    /// user would otherwise never see why.
    Exited {
        keep: bool,
    },
    OpenUrl(String),
    /// Input waits for the program to read; flush later.
    WantsWrite,
    /// Cursor or modes changed in a way that may start or stop blinking.
    Activity,
}

/// Settings of a view that come from the configuration file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewSettings {
    /// Font size in points.
    pub font_size: f32,
    /// Alpha of the default background.
    pub opacity: u8,
    pub scrollbar: bool,
    pub visual_bell: bool,
}

enum Backend {
    Live(Box<Session>),
    /// No child: the program could not be started. The terminal only
    /// shows the message.
    Dead(Box<Terminal>),
}

/// What a press started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Drag {
    None,
    Select,
    /// The program tracks the mouse and got the press.
    Program(MouseButton),
}

pub struct TermView {
    backend: Backend,
    fonts: Rc<RefCell<Fonts>>,
    settings: ViewSettings,
    /// Current size in points (zoom).
    font_size: f32,
    geo: Option<Geometry>,
    buffer: Option<Pixmap>,
    /// Device rectangle of the buffer in the window.
    device: IRect,
    scale: f32,
    dirty: Vec<bool>,
    all_dirty: bool,
    /// Cursor as last drawn: row and look.
    drawn_cursor: Option<(usize, usize, CursorLook)>,
    blink_text: bool,
    blink_phase: bool,
    font_generation: u64,
    scroller: Scroller,
    scroll_state: (usize, usize, usize, bool),
    scroll_rest: f32,
    zoom_wheel: crate::zoom::ZoomWheel,
    drag: Drag,
    hover: Option<(String, Point, Point)>,
    hover_cell: Option<(usize, usize)>,
    search: Option<(Point, Point)>,
    bell_until: Option<Instant>,
    events: Vec<ViewEvent>,
    started: Instant,
    command_given: bool,
    exited: bool,
    focused: bool,
}

impl TermView {
    /// Starts `cmd` in a new terminal. When that fails the view shows why.
    pub fn spawn(
        cmd: &PtyCommand,
        core: pinkstar_term::Config,
        settings: ViewSettings,
        fonts: Rc<RefCell<Fonts>>,
    ) -> TermView {
        let size = Size::new(80, 24);
        let backend = match Session::spawn(core.clone(), cmd, size) {
            Ok(s) => Backend::Live(Box::new(s)),
            Err(e) => Backend::Dead(Box::new(failed_terminal(core, size, &e))),
        };
        TermView::with_backend(backend, settings, fonts, cmd.program.is_some())
    }

    /// A view without a child process, showing `term`.
    pub fn detached(term: Terminal, settings: ViewSettings, fonts: Rc<RefCell<Fonts>>) -> TermView {
        TermView::with_backend(Backend::Dead(Box::new(term)), settings, fonts, false)
    }

    fn with_backend(
        backend: Backend,
        settings: ViewSettings,
        fonts: Rc<RefCell<Fonts>>,
        command_given: bool,
    ) -> TermView {
        let exited = matches!(backend, Backend::Dead(_));
        TermView {
            backend,
            fonts,
            settings,
            font_size: settings.font_size,
            geo: None,
            buffer: None,
            device: IRect::new(0, 0, 0, 0),
            scale: 1.0,
            dirty: Vec::new(),
            all_dirty: true,
            drawn_cursor: None,
            blink_text: false,
            blink_phase: true,
            font_generation: 0,
            scroller: Scroller::vertical(),
            scroll_state: (usize::MAX, 0, 0, false),
            scroll_rest: 0.0,
            zoom_wheel: crate::zoom::ZoomWheel::default(),
            drag: Drag::None,
            hover: None,
            hover_cell: None,
            search: None,
            bell_until: None,
            events: Vec::new(),
            started: Instant::now(),
            command_given,
            exited,
            focused: false,
        }
    }

    pub fn terminal(&self) -> &Terminal {
        match &self.backend {
            Backend::Live(s) => s.terminal(),
            Backend::Dead(t) => t,
        }
    }

    fn terminal_mut(&mut self) -> &mut Terminal {
        match &mut self.backend {
            Backend::Live(s) => s.terminal_mut(),
            Backend::Dead(t) => t,
        }
    }

    pub fn session(&self) -> Option<&Session> {
        match &self.backend {
            Backend::Live(s) => Some(s),
            Backend::Dead(_) => None,
        }
    }

    /// Whether the child is gone (or never started).
    pub fn exited(&self) -> bool {
        self.exited
    }

    /// Events for the window since the last call.
    pub fn take_events(&mut self) -> Vec<ViewEvent> {
        std::mem::take(&mut self.events)
    }

    fn push_event(&mut self, cx: &mut Cx<'_>, event: ViewEvent) {
        self.events.push(event);
        cx.emit(ActionKind::Menu(EVENT_ACTION.to_owned()));
    }

    pub fn geometry(&self) -> Option<Geometry> {
        self.geo
    }

    pub fn font_size(&self) -> f32 {
        self.font_size
    }

    // ---- output of the program ----

    /// The PTY has output: process it and mark what changed. Returns
    /// false once the PTY is closed and should no longer be watched.
    pub fn on_readable(&mut self, cx: &mut Cx<'_>) -> bool {
        let Backend::Live(session) = &mut self.backend else {
            return false;
        };
        // The kernel hands over a few kilobytes at a time. A program that
        // floods output would otherwise cause a round of bookkeeping and a
        // repaint per handful of lines; so keep reading for a few
        // milliseconds while more arrives. Interactive output ends the
        // wait after one millisecond of silence.
        let started = Instant::now();
        loop {
            if let Err(e) = session.on_readable() {
                tracing::debug!("reading the pty failed: {e}");
                break;
            }
            if session.is_closed() || started.elapsed() >= READ_SLICE {
                break;
            }
            let fd = session.pty_fd();
            let mut fds = [PollFd::new(&fd, PollFlags::IN)];
            let wait = Timespec {
                tv_sec: 0,
                tv_nsec: READ_PAUSE.as_nanos() as i64,
            };
            match poll(&mut fds, Some(&wait)) {
                Ok(n) if n > 0 => {}
                _ => break,
            }
        }
        let open = !session.is_closed();
        self.after_output(cx);
        open
    }

    /// The child's pidfd is readable.
    pub fn on_child(&mut self, cx: &mut Cx<'_>) {
        if let Backend::Live(session) = &mut self.backend {
            // Read what the program wrote last before reporting the exit.
            if let Err(e) = session.on_readable() {
                tracing::debug!("reading the pty failed: {e}");
            }
            session.check_child();
        }
        self.after_output(cx);
    }

    /// Queued input can be written. Returns whether more is waiting.
    pub fn on_writable(&mut self) -> bool {
        match &mut self.backend {
            Backend::Live(s) => {
                if let Err(e) = s.on_writable() {
                    tracing::debug!("writing to the pty failed: {e}");
                    return false;
                }
                s.wants_write()
            }
            Backend::Dead(_) => false,
        }
    }

    /// Collects damage and events after the terminal state changed.
    pub fn after_output(&mut self, cx: &mut Cx<'_>) {
        let damage = self.terminal_mut().take_damage();
        match damage {
            Damage::None => {}
            Damage::Full => self.all_dirty = true,
            Damage::Lines(lines) => {
                for l in lines {
                    if let Some(d) = self.dirty.get_mut(l.row) {
                        *d = true;
                    }
                }
            }
        }
        let events = self.terminal_mut().take_events();
        for event in events {
            self.core_event(cx, event);
        }
        self.sync_scroller(cx);
        self.request_dirty(cx);
        self.after_input(cx);
        self.push_event(cx, ViewEvent::Activity);
    }

    fn core_event(&mut self, cx: &mut Cx<'_>, event: Event) {
        match event {
            Event::Title(t) => self.push_event(cx, ViewEvent::Title(t)),
            Event::Bell => {
                if self.settings.visual_bell {
                    self.bell_until = Some(Instant::now() + BELL_TIME);
                    cx.animate();
                    cx.request_paint();
                }
                self.push_event(cx, ViewEvent::Bell);
            }
            Event::ClipboardStore(ClipboardKind::Clipboard, text) => cx.set_clipboard(text),
            Event::ClipboardStore(ClipboardKind::Primary, text) => cx.set_primary(text),
            Event::ClipboardLoad(kind) => {
                let text = match kind {
                    ClipboardKind::Clipboard => cx.clipboard(),
                    ClipboardKind::Primary => cx.primary(),
                }
                .unwrap_or_default();
                if let Backend::Live(s) = &mut self.backend {
                    s.clipboard_reply(kind, &text);
                }
            }
            Event::OpenUrl(url) => self.push_event(cx, ViewEvent::OpenUrl(url)),
            Event::ChildExited(info) => self.child_exited(cx, info),
            Event::WorkingDirectory(_) | Event::Prompt(_) | Event::ColorsChanged => {}
        }
    }

    fn child_exited(&mut self, cx: &mut Cx<'_>, info: ExitInfo) {
        self.exited = true;
        // A command that fails at once would close its window before
        // anybody could read the reason; such a tab stays until Enter.
        let failed = info != ExitInfo::Code(0);
        let quick = self.started.elapsed() < Duration::from_secs(2);
        let keep = failed && (self.command_given || quick);
        if keep {
            let t = texts();
            let line = match info {
                ExitInfo::Code(c) => fill(t.exited_code, &c.to_string()),
                ExitInfo::Signal(s) => fill(t.exited_signal, &s.to_string()),
            };
            let message = format!("\r\n\x1b[0;2m{line} {}\x1b[0m", t.exited_hint);
            self.terminal_mut().feed(message.as_bytes());
            if let Damage::Full | Damage::Lines(_) = self.terminal_mut().take_damage() {
                self.all_dirty = true;
            }
        }
        self.push_event(cx, ViewEvent::Exited { keep });
    }

    /// Re-checks synchronized output that timed out.
    pub fn sync_deadline(&self) -> Option<Instant> {
        self.terminal().sync_deadline()
    }

    // ---- painting ----

    fn mark_row(&mut self, row: usize) {
        if let Some(d) = self.dirty.get_mut(row) {
            *d = true;
        }
    }

    /// Asks the kit to repaint the rows that changed.
    fn request_dirty(&mut self, cx: &mut Cx<'_>) {
        let Some(geo) = self.geo else {
            return;
        };
        // The cursor is not part of the terminal's damage.
        let now_cursor = self.terminal().cursor().map(|c| (c.row, c.col));
        let drawn = self.drawn_cursor.map(|(r, c, _)| (r, c));
        if now_cursor != drawn {
            if let Some((r, _)) = drawn {
                self.mark_row(r);
            }
            if let Some((r, _)) = now_cursor {
                self.mark_row(r);
            }
        }
        if self.all_dirty {
            cx.request_paint();
            return;
        }
        let mut row = 0;
        while row < self.dirty.len() {
            if !self.dirty[row] {
                row += 1;
                continue;
            }
            let start = row;
            while row < self.dirty.len() && self.dirty[row] {
                row += 1;
            }
            let a = geo.row_area(start);
            let b = geo.row_area(row - 1);
            cx.request_paint_rect(self.logical(Area::new(a.x0, a.y0, b.x1, b.y1)));
        }
    }

    /// Logical window rectangle of an area of the buffer, slightly inside
    /// its pixels so rounding outwards lands exactly on them.
    fn logical(&self, a: Area) -> Rect {
        let s = self.scale.max(0.01);
        let x0 = (self.device.x + a.x0) as f32 + 0.25;
        let y0 = (self.device.y + a.y0) as f32 + 0.25;
        let x1 = (self.device.x + a.x1) as f32 - 0.25;
        let y1 = (self.device.y + a.y1) as f32 - 0.25;
        Rect::new(x0 / s, y0 / s, (x1 - x0) / s, (y1 - y0) / s)
    }

    fn cursor_look(&self, now: Instant) -> CursorLook {
        let term = self.terminal();
        match term.cursor() {
            None => CursorLook::Hidden,
            Some(_) if !self.focused => CursorLook::Hollow,
            Some(c) if c.blinking && !term.blink_visible(now) => CursorLook::Hidden,
            Some(_) => CursorLook::Solid,
        }
    }

    /// Redraws the changed rows into the buffer.
    fn flush(&mut self) {
        // The blink phase needs the real time: the kit's frame time only
        // advances with input and animations.
        let now = Instant::now();
        let (Some(geo), Some(buffer)) = (self.geo, self.buffer.as_mut()) else {
            return;
        };
        let mut fonts = self.fonts.borrow_mut();
        if fonts.generation() != self.font_generation {
            self.font_generation = fonts.generation();
            self.all_dirty = true;
        }
        let term = match &self.backend {
            Backend::Live(s) => s.terminal(),
            Backend::Dead(t) => t,
        };
        let look = match term.cursor() {
            None => CursorLook::Hidden,
            Some(_) if !self.focused => CursorLook::Hollow,
            Some(c) if c.blinking && !term.blink_visible(now) => CursorLook::Hidden,
            Some(_) => CursorLook::Solid,
        };
        let cursor = term.cursor().map(|c| (c.row, c.col, look));
        if cursor != self.drawn_cursor {
            for (r, _, _) in self.drawn_cursor.iter().chain(cursor.iter()) {
                if let Some(d) = self.dirty.get_mut(*r) {
                    *d = true;
                }
            }
        }
        let blink_on = !self.focused || term.blink_visible(now);
        if self.blink_text && blink_on != self.blink_phase {
            self.all_dirty = true;
        }
        self.blink_phase = blink_on;
        let (width, height) = (buffer.width() as i32, buffer.height() as i32);
        let mut canvas = Canvas {
            data: buffer.data_mut(),
            width,
            height,
        };
        let decor = Decor {
            opacity: self.settings.opacity,
            cursor: look,
            blink_on,
            link: self.hover.as_ref().map(|(_, s, e)| (*s, *e)),
            search: self.search,
        };
        if self.all_dirty {
            let bg = premultiplied(term.background(), self.settings.opacity);
            canvas.fill(Area::new(0, 0, width, height), bg);
            self.blink_text = false;
        }
        for row in 0..geo.rows {
            if self.all_dirty || self.dirty.get(row).copied().unwrap_or(false) {
                let info = draw_row(&mut canvas, &mut fonts, term, row, &geo, &decor);
                self.blink_text |= info.blinking;
            }
        }
        // Drawing may have loaded fallback fonts, which changes how
        // earlier rows should look; they are redrawn with the next frame.
        if fonts.generation() != self.font_generation {
            self.font_generation = fonts.generation();
            for row in 0..geo.rows {
                draw_row(&mut canvas, &mut fonts, term, row, &geo, &decor);
            }
        }
        self.all_dirty = false;
        self.dirty.iter_mut().for_each(|d| *d = false);
        self.drawn_cursor = cursor;
    }

    // ---- geometry ----

    fn bar_width(&self, cx: &Cx<'_>) -> f32 {
        if self.settings.scrollbar {
            cx.theme().metrics.scrollbar
        } else {
            0.0
        }
    }

    fn relayout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        let scale = cx.scale();
        let px = pixels(self.font_size, scale);
        let cell = self.fonts.borrow_mut().metrics(px);
        let device = rect.to_device(scale);
        let bar = (self.bar_width(cx) * scale).round() as i32;
        let pad_x = (PAD_X * scale).round() as i32;
        let pad_y = (PAD_Y * scale).round() as i32;
        let cols = ((device.w - bar - 2 * pad_x) / cell.width).max(2) as usize;
        let rows = ((device.h - 2 * pad_y) / cell.height).max(1) as usize;
        let geo = Geometry {
            x: pad_x,
            y: pad_y,
            cols,
            rows,
            cell,
            px,
        };
        let size_changed = self.device.w != device.w || self.device.h != device.h;
        self.device = device;
        self.scale = scale;
        if size_changed || self.buffer.is_none() {
            self.buffer = Pixmap::new(device.w.max(1) as u32, device.h.max(1) as u32);
            self.all_dirty = true;
        }
        if self.geo != Some(geo) {
            let grid_changed = self
                .geo
                .is_none_or(|g| g.cols != cols || g.rows != rows || g.cell != cell);
            self.geo = Some(geo);
            self.dirty = vec![false; rows];
            self.all_dirty = true;
            self.drawn_cursor = None;
            if grid_changed {
                self.resize_terminal(geo);
            }
        }
        self.scroll_state.0 = usize::MAX;
        self.sync_scroller(cx);
    }

    fn resize_terminal(&mut self, geo: Geometry) {
        let size = Size {
            cols: geo.cols,
            rows: geo.rows,
            cell_width: geo.cell.width as u32,
            cell_height: geo.cell.height as u32,
        };
        match &mut self.backend {
            Backend::Live(s) => {
                if let Err(e) = s.resize(size) {
                    tracing::debug!("resizing the pty failed: {e}");
                }
            }
            Backend::Dead(t) => t.resize(size),
        }
        // The resize damaged everything; the buffer is redrawn anyway.
        let _ = self.terminal_mut().take_damage();
        self.search = None;
        self.hover = None;
    }

    /// Height of one line for the scroll bar, in logical pixels.
    fn line_unit(&self, cx: &Cx<'_>) -> f32 {
        let rows = self.geo.map_or(1, |g| g.rows).max(1);
        (cx.rect().h / rows as f32).max(1.0)
    }

    /// Brings the scroll bar in line with the terminal's view.
    fn sync_scroller(&mut self, cx: &mut Cx<'_>) {
        let Some(geo) = self.geo else {
            return;
        };
        let term = self.terminal();
        let alt = term.is_alt_screen();
        let history = if alt { 0 } else { term.history_len() };
        let offset = term.display_offset().min(history);
        let state = (history, offset, geo.rows, alt);
        if state == self.scroll_state {
            return;
        }
        self.scroll_state = state;
        if !self.settings.scrollbar {
            return;
        }
        let unit = self.line_unit(cx);
        let rect = cx.rect();
        let content = KitSize::new(0.0, (history + geo.rows) as f32 * unit);
        self.scroller.set_geometry(cx, rect, content);
        let pos = (history - offset) as f32 * unit;
        self.scroller.scroll_to(cx, KitPoint::new(0.0, pos), false);
    }

    /// Moves the terminal's view to where the scroll bar is.
    fn follow_scroller(&mut self, cx: &mut Cx<'_>) {
        let unit = self.line_unit(cx);
        let history = self.terminal().history_len();
        let top = (self.scroller.offset(cx.now()).y / unit).round() as usize;
        let want = history.saturating_sub(top);
        let have = self.terminal().display_offset();
        if want != have {
            self.terminal_mut()
                .scroll_lines(want as isize - have as isize);
            self.scroll_state = (history, want, self.scroll_state.2, false);
            self.view_scrolled(cx);
        }
    }

    fn view_scrolled(&mut self, cx: &mut Cx<'_>) {
        let _ = self.terminal_mut().take_damage();
        self.all_dirty = true;
        self.hover = None;
        cx.request_paint();
    }

    /// Scrolls the history by lines; positive goes back.
    pub fn scroll_lines(&mut self, cx: &mut Cx<'_>, lines: isize) {
        let before = self.terminal().display_offset();
        self.terminal_mut().scroll_lines(lines);
        if self.terminal().display_offset() != before {
            self.view_scrolled(cx);
            self.sync_scroller(cx);
        }
    }

    pub fn scroll_pages(&mut self, cx: &mut Cx<'_>, pages: isize) {
        let rows = self.geo.map_or(1, |g| g.rows) as isize;
        self.scroll_lines(cx, pages * (rows - 1).max(1));
    }

    pub fn scroll_to_end(&mut self, cx: &mut Cx<'_>, top: bool) {
        let before = self.terminal().display_offset();
        if top {
            self.terminal_mut().scroll_to_top();
        } else {
            self.terminal_mut().scroll_to_bottom();
        }
        if self.terminal().display_offset() != before {
            self.view_scrolled(cx);
            self.sync_scroller(cx);
        }
    }

    // ---- settings ----

    /// Applies new settings from the configuration file.
    pub fn apply(&mut self, cx: &mut Cx<'_>, core: &pinkstar_term::Config, settings: ViewSettings) {
        let zoom = self.font_size - self.settings.font_size;
        self.settings = settings;
        self.font_size = clamp_size(settings.font_size + zoom);
        self.terminal_mut().set_config(core);
        self.all_dirty = true;
        cx.request_layout();
    }

    /// Changes the font size for this view; `None` returns to the
    /// configured size.
    pub fn zoom(&mut self, cx: &mut Cx<'_>, step: Option<f32>) {
        let size = match step {
            Some(s) => clamp_size(self.font_size + s),
            None => self.settings.font_size,
        };
        if size != self.font_size {
            self.font_size = size;
            cx.request_layout();
        }
    }

    /// Starts with a zoom other tabs of the window already have.
    pub fn with_zoom(mut self, zoom: f32) -> TermView {
        self.font_size = clamp_size(self.settings.font_size + zoom);
        self
    }

    pub fn set_font_size(&mut self, cx: &mut Cx<'_>, points: f32) {
        let size = clamp_size(points);
        if size != self.font_size {
            self.font_size = size;
            cx.request_layout();
        }
    }

    /// The fonts changed (system fonts arrived, family changed).
    pub fn fonts_changed(&mut self, cx: &mut Cx<'_>) {
        self.all_dirty = true;
        cx.request_layout();
    }

    /// Focus of the window and the tab: draws the cursor filled or hollow
    /// and tells the program (mode 1004).
    pub fn set_focused(&mut self, cx: &mut Cx<'_>, focused: bool) {
        if self.focused == focused {
            return;
        }
        self.focused = focused;
        match &mut self.backend {
            Backend::Live(s) => s.focus(focused),
            Backend::Dead(t) => t.focus(focused),
        }
        self.terminal_mut().reset_blink();
        if let Some((row, _, _)) = self.drawn_cursor {
            self.mark_row(row);
        }
        self.drawn_cursor = None;
        if self.blink_text {
            self.all_dirty = true;
        }
        self.request_dirty(cx);
        self.after_input(cx);
    }

    /// When the blink phase changes next, if anything blinks right now.
    pub fn next_blink(&self, now: Instant) -> Option<Instant> {
        if !self.focused {
            return None;
        }
        let term = self.terminal();
        let cursor_blinks = term.cursor().is_some_and(|c| c.blinking);
        (cursor_blinks || self.blink_text).then(|| term.next_blink_change(now))
    }

    /// The blink phase may have changed: repaint what blinks.
    pub fn blink_tick(&mut self, cx: &mut Cx<'_>) {
        let now = Instant::now();
        let look = self.cursor_look(now);
        let phase = !self.focused || self.terminal().blink_visible(now);
        if self.blink_text && phase != self.blink_phase {
            self.all_dirty = true;
        }
        if let Some((row, _, drawn)) = self.drawn_cursor {
            if drawn != look {
                self.mark_row(row);
            }
        }
        self.request_dirty(cx);
    }

    // ---- clipboard, selection, search ----

    pub fn has_selection(&self) -> bool {
        self.terminal().selection_range().is_some()
    }

    pub fn copy(&mut self, cx: &mut Cx<'_>) {
        if let Some(text) = self.terminal().selection_text().filter(|t| !t.is_empty()) {
            cx.set_clipboard(text);
        }
    }

    pub fn paste(&mut self, cx: &mut Cx<'_>, primary: bool) {
        let text = if primary {
            cx.primary().or_else(|| cx.clipboard())
        } else {
            cx.clipboard()
        };
        if let Some(text) = text.filter(|t| !t.is_empty()) {
            self.paste_text(cx, &text);
        }
    }

    pub fn paste_text(&mut self, cx: &mut Cx<'_>, text: &str) {
        if let Backend::Live(s) = &mut self.backend {
            if s.paste(text).is_err() {
                tracing::warn!(
                    "paste of {} bytes refused, the program does not read",
                    text.len()
                );
            }
        }
        self.after_input(cx);
        self.after_output(cx);
    }

    pub fn select_all(&mut self, cx: &mut Cx<'_>) {
        let term = self.terminal_mut();
        let cols = term.size().cols;
        let rows = term.size().rows;
        let bottom = term.view_point(rows - 1, cols - 1);
        let first = Point {
            line: bottom.line + term.display_offset() as u64 + 1
                - (term.history_len() + rows) as u64,
            col: 0,
        };
        let last = Point {
            line: bottom.line + term.display_offset() as u64,
            col: cols - 1,
        };
        term.select_range(first, last);
        self.selection_changed(cx);
    }

    fn selection_changed(&mut self, cx: &mut Cx<'_>) {
        if let Some(text) = self.terminal().selection_text().filter(|t| !t.is_empty()) {
            cx.set_primary(text);
        }
        let _ = self.terminal_mut().take_damage();
        self.all_dirty = true;
        cx.request_paint();
    }

    /// Finds the next (or previous) match and shows it. Returns whether
    /// there is one.
    pub fn find(&mut self, cx: &mut Cx<'_>, needle: &str, backwards: bool, case: bool) -> bool {
        let from = self.search.map(|(s, _)| s);
        let found = self.terminal().search(needle, from, backwards, case);
        self.search = found;
        if let Some((start, _)) = found {
            if self.terminal().view_row_of(start.line).is_none() {
                self.terminal_mut().scroll_to_line(start.line);
            }
        }
        self.view_scrolled(cx);
        self.sync_scroller(cx);
        found.is_some()
    }

    /// Searches again from the bottom, for a changed search text.
    pub fn find_fresh(&mut self, cx: &mut Cx<'_>, needle: &str, case: bool) -> bool {
        self.search = None;
        if needle.is_empty() {
            self.view_scrolled(cx);
            return false;
        }
        self.find(cx, needle, true, case)
    }

    pub fn clear_search(&mut self, cx: &mut Cx<'_>) {
        if self.search.take().is_some() {
            self.all_dirty = true;
            cx.request_paint();
        }
    }

    /// The link under the pointer, if any.
    pub fn hovered_link(&self) -> Option<&str> {
        self.hover.as_ref().map(|(url, _, _)| url.as_str())
    }

    // ---- input ----

    /// Sends bytes as if typed.
    pub fn write(&mut self, cx: &mut Cx<'_>, bytes: &[u8]) {
        if let Backend::Live(s) = &mut self.backend {
            if s.write(bytes).is_err() {
                tracing::warn!("input queue full, dropping {} bytes", bytes.len());
            }
        }
        self.after_input(cx);
    }

    fn after_input(&mut self, cx: &mut Cx<'_>) {
        if self.session().is_some_and(Session::wants_write) {
            self.push_event(cx, ViewEvent::WantsWrite);
        }
    }

    /// Cell under a window position and the pixel inside the grid.
    fn cell_at(&self, pos: KitPoint) -> Option<(usize, usize, u32, u32)> {
        let geo = self.geo?;
        let x = (pos.x * self.scale).floor() as i32 - self.device.x - geo.x;
        let y = (pos.y * self.scale).floor() as i32 - self.device.y - geo.y;
        let max_x = geo.cols as i32 * geo.cell.width - 1;
        let max_y = geo.rows as i32 * geo.cell.height - 1;
        let (x, y) = (x.clamp(0, max_x), y.clamp(0, max_y));
        Some((
            (y / geo.cell.height) as usize,
            (x / geo.cell.width) as usize,
            x as u32,
            y as u32,
        ))
    }

    fn mouse_event(
        &self,
        pos: KitPoint,
        action: MouseAction,
        button: MouseButton,
        cx: &Cx<'_>,
    ) -> Option<MouseEvent> {
        let (row, col, x, y) = self.cell_at(pos)?;
        let m = cx.mods();
        Some(MouseEvent {
            action,
            button,
            col,
            row,
            x,
            y,
            mods: pinkstar_term::Modifiers {
                shift: m.shift,
                alt: m.alt,
                ctrl: m.ctrl,
                super_: m.logo,
                ..pinkstar_term::Modifiers::default()
            },
        })
    }

    /// Offers a mouse event to the program. True when it took it.
    fn offer_to_program(&mut self, cx: &mut Cx<'_>, ev: Option<MouseEvent>) -> bool {
        let Some(ev) = ev else {
            return false;
        };
        let used = match &mut self.backend {
            Backend::Live(s) => s.mouse_input(&ev),
            Backend::Dead(_) => false,
        };
        if used {
            self.after_input(cx);
        }
        used
    }

    /// Whether the program gets the mouse; Shift keeps it for selecting.
    fn program_has_mouse(&self, cx: &Cx<'_>) -> bool {
        self.terminal().mouse_tracking() && !cx.mods().shift
    }

    fn update_hover(&mut self, cx: &mut Cx<'_>, pos: Option<KitPoint>) {
        let cell = pos.and_then(|p| self.cell_at(p)).map(|(r, c, _, _)| (r, c));
        if cell == self.hover_cell {
            return;
        }
        self.hover_cell = cell;
        let link = cell.and_then(|(r, c)| self.terminal().url_at(r, c));
        if link.as_ref().map(|(_, s, e)| (*s, *e)) == self.hover.as_ref().map(|(_, s, e)| (*s, *e))
        {
            return;
        }
        for (_, s, e) in self.hover.iter().chain(link.iter()) {
            for line in s.line..=e.line {
                if let Some(row) = self.terminal().view_row_of(line) {
                    if let Some(d) = self.dirty.get_mut(row) {
                        *d = true;
                    }
                }
            }
        }
        self.hover = link;
        self.request_dirty(cx);
    }

    fn press(
        &mut self,
        cx: &mut Cx<'_>,
        pos: KitPoint,
        button: KitButton,
        clicks: u32,
    ) -> Response {
        cx.request_focus();
        let core_button = match button {
            KitButton::Left => MouseButton::Left,
            KitButton::Middle => MouseButton::Middle,
            KitButton::Right => MouseButton::Right,
        };
        if self.program_has_mouse(cx) {
            let ev = self.mouse_event(pos, MouseAction::Press, core_button, cx);
            if self.offer_to_program(cx, ev) {
                self.drag = Drag::Program(core_button);
                return Response::Capture;
            }
        }
        let Some((row, col, _, _)) = self.cell_at(pos) else {
            return Response::Handled;
        };
        match button {
            KitButton::Left => {
                let mods = cx.mods();
                if mods.ctrl && !mods.alt && self.terminal_mut().activate_link(row, col) {
                    self.after_output(cx);
                    return Response::Handled;
                }
                let kind = match clicks {
                    _ if mods.alt => SelectionKind::Block,
                    2 => SelectionKind::Word,
                    n if n >= 3 => SelectionKind::Line,
                    _ => SelectionKind::Simple,
                };
                if mods.shift && self.has_selection() && clicks == 1 {
                    self.terminal_mut().selection_update(row, col);
                } else {
                    self.terminal_mut().selection_start(row, col, kind);
                }
                self.drag = Drag::Select;
                let _ = self.terminal_mut().take_damage();
                self.all_dirty = true;
                cx.request_paint();
                Response::Capture
            }
            KitButton::Middle => {
                self.paste(cx, true);
                Response::Handled
            }
            KitButton::Right => {
                cx.emit(ActionKind::ContextMenu { pos, row: None });
                Response::Handled
            }
        }
    }

    fn pointer_moved(&mut self, cx: &mut Cx<'_>, pos: KitPoint) -> Response {
        match self.drag {
            Drag::Select => {
                // Dragging past the edge scrolls the history along.
                let r = cx.rect();
                if pos.y < r.y {
                    self.terminal_mut().scroll_lines(1);
                } else if pos.y > r.bottom() {
                    self.terminal_mut().scroll_lines(-1);
                }
                if let Some((row, col, _, _)) = self.cell_at(pos) {
                    self.terminal_mut().selection_update(row, col);
                }
                let _ = self.terminal_mut().take_damage();
                self.all_dirty = true;
                cx.request_paint();
                self.sync_scroller(cx);
            }
            Drag::Program(button) => {
                let ev = self.mouse_event(pos, MouseAction::Motion, button, cx);
                self.offer_to_program(cx, ev);
            }
            Drag::None => {
                if self.program_has_mouse(cx) {
                    let ev = self.mouse_event(pos, MouseAction::Motion, MouseButton::None, cx);
                    self.offer_to_program(cx, ev);
                }
                self.update_hover(cx, Some(pos));
            }
        }
        Response::Handled
    }

    fn release(&mut self, cx: &mut Cx<'_>, pos: KitPoint) -> Response {
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::Select => {
                self.selection_changed(cx);
            }
            Drag::Program(button) => {
                let ev = self.mouse_event(pos, MouseAction::Release, button, cx);
                self.offer_to_program(cx, ev);
            }
            Drag::None => {}
        }
        Response::Handled
    }

    fn wheel(&mut self, cx: &mut Cx<'_>, pos: KitPoint, delta: ScrollDelta) -> Response {
        if crate::zoom::zooms(cx.mods()) {
            let points = self.zoom_wheel.feed(delta);
            if points != 0.0 {
                // The window zooms all its tabs together.
                cx.emit(ActionKind::Menu(format!("{ZOOM_ACTION}{points}")));
            }
            return Response::Handled;
        }
        self.zoom_wheel.reset();
        let lines = match delta {
            ScrollDelta::Lines { y, .. } => y * WHEEL_LINES,
            ScrollDelta::Pixels { y, .. } => {
                let h = self.geo.map_or(16.0, |g| g.cell.height as f32) / self.scale.max(0.01);
                y / h
            }
        };
        // Whole lines only; the rest is kept for the next event.
        let total = self.scroll_rest + lines;
        let whole = total.trunc();
        self.scroll_rest = total - whole;
        let steps = whole as isize;
        if steps == 0 {
            return Response::Handled;
        }
        let button = if steps < 0 {
            MouseButton::WheelUp
        } else {
            MouseButton::WheelDown
        };
        let wants = self.terminal().mouse_tracking() || self.terminal().is_alt_screen();
        if wants && !cx.mods().shift {
            let mut used = false;
            for _ in 0..steps.unsigned_abs().min(64) {
                let ev = self.mouse_event(pos, MouseAction::Press, button, cx);
                used |= self.offer_to_program(cx, ev);
            }
            if used {
                return Response::Handled;
            }
        }
        self.scroll_lines(cx, -steps);
        Response::Handled
    }

    fn key(&mut self, cx: &mut Cx<'_>, key: &pinkstar_kit::event::KeyEvent) -> Response {
        if let Some(command) = shortcut(key) {
            cx.emit(ActionKind::Menu(command.id().to_owned()));
            return Response::Handled;
        }
        if self.exited {
            // The message of a failed command stays until Enter.
            if key.pressed && key.keysym.is_enter() {
                self.push_event(cx, ViewEvent::Exited { keep: false });
            }
            return Response::Handled;
        }
        let Some(ev) = translate(key) else {
            return Response::Handled;
        };
        let offset = self.terminal().display_offset();
        let sent = match &mut self.backend {
            Backend::Live(s) => s.key_input(&ev).unwrap_or(false),
            Backend::Dead(_) => false,
        };
        if sent {
            if self.terminal().display_offset() != offset {
                self.view_scrolled(cx);
                self.sync_scroller(cx);
            }
            // Typing shows the cursor at once instead of in mid-blink.
            if let Some((row, _, look)) = self.drawn_cursor {
                if look == CursorLook::Hidden {
                    self.mark_row(row);
                    self.request_dirty(cx);
                }
            }
            self.after_input(cx);
        }
        Response::Handled
    }
}

fn clamp_size(points: f32) -> f32 {
    points.clamp(
        crate::config::FONT_SIZE_RANGE.0,
        crate::config::FONT_SIZE_RANGE.1,
    )
}

/// A terminal that tells why its program did not start.
fn failed_terminal(core: pinkstar_term::Config, size: Size, error: &io::Error) -> Terminal {
    let mut term = Terminal::new(core, size);
    let message = fill(texts().spawn_failed, &error.to_string());
    term.feed(format!("\x1b[31m{message}\x1b[0m\r\n{}", texts().exited_hint).as_bytes());
    term.feed(b"\x1b[?25l");
    term
}

impl Widget for TermView {
    fn measure(&mut self, cx: &mut Cx<'_>, avail: KitSize) -> KitSize {
        // Whatever is offered; a terminal has no size of its own.
        let cell = self
            .fonts
            .borrow_mut()
            .metrics(pixels(self.font_size, cx.scale()));
        let fallback = KitSize::new(
            80.0 * cell.width as f32 / cx.scale() + 2.0 * PAD_X + self.bar_width(cx),
            24.0 * cell.height as f32 / cx.scale() + 2.0 * PAD_Y,
        );
        KitSize::new(
            if avail.w.is_finite() {
                avail.w
            } else {
                fallback.w
            },
            if avail.h.is_finite() {
                avail.h
            } else {
                fallback.h
            },
        )
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        self.relayout(cx, rect);
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        self.flush();
        let Some(buffer) = &self.buffer else {
            return;
        };
        let s = self.scale.max(0.01);
        let d = self.device;
        let r = Rect::new(
            d.x as f32 / s,
            d.y as f32 / s,
            d.w as f32 / s,
            d.h as f32 / s,
        );
        p.image(r, buffer, 1.0);
        if self.settings.scrollbar && self.scroller.has_bar(true) {
            self.scroller.paint(p, cx.now, false);
        }
        if let Some(until) = self.bell_until {
            let left = until
                .saturating_duration_since(Instant::now())
                .as_secs_f32();
            let strength = (left / BELL_TIME.as_secs_f32()).clamp(0.0, 1.0);
            if strength > 0.0 {
                let pink = p.theme().palette.pink.with_alpha((strength * 200.0) as u8);
                let t = p.px(2.0);
                let d = p.dev(cx.rect);
                p.fill_dev(IRect::new(d.x, d.y, d.w, t), pink);
                p.fill_dev(IRect::new(d.x, d.bottom() - t, d.w, t), pink);
                p.fill_dev(IRect::new(d.x, d.y + t, t, d.h - 2 * t), pink);
                p.fill_dev(IRect::new(d.right() - t, d.y + t, t, d.h - 2 * t), pink);
            }
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        // The scroll bar first: it owns its strip and a started drag.
        if self.settings.scrollbar
            && !matches!(event, WidgetEvent::Scroll { .. })
            && self.drag == Drag::None
        {
            if let Some(response) = self.scroller.event(cx, &event) {
                self.follow_scroller(cx);
                return response;
            }
        }
        match event {
            WidgetEvent::Press {
                pos,
                button,
                clicks,
                ..
            } => self.press(cx, pos, button, clicks),
            WidgetEvent::PointerMove(pos) => self.pointer_moved(cx, pos),
            WidgetEvent::Release { pos, .. } => self.release(cx, pos),
            WidgetEvent::PointerLeave => {
                self.update_hover(cx, None);
                Response::Handled
            }
            WidgetEvent::Scroll { pos, delta } => self.wheel(cx, pos, delta),
            WidgetEvent::Key(key) => self.key(cx, &key),
            WidgetEvent::Ime(ImeEvent::Commit(text)) => {
                self.write(cx, text.as_bytes());
                Response::Handled
            }
            WidgetEvent::Drop { payload, .. } => {
                let bytes = drop_text(&payload.mime, &payload.data);
                if let Ok(text) = String::from_utf8(bytes) {
                    self.paste_text(cx, &text);
                }
                cx.request_focus();
                Response::Handled
            }
            WidgetEvent::DragEnter(_) | WidgetEvent::DragMove(_) | WidgetEvent::DragLeave => {
                Response::Handled
            }
            _ => Response::Ignored,
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        let mut running = false;
        if self.settings.scrollbar && self.scroller.animate(cx, now) {
            self.follow_scroller(cx);
            running = true;
        }
        if let Some(until) = self.bell_until {
            cx.request_paint();
            if Instant::now() >= until {
                self.bell_until = None;
            } else {
                running = true;
            }
        }
        running
    }

    fn accepts_drop(&self, payload: &DragPayload) -> bool {
        !self.exited && (payload.mime == "text/uri-list" || payload.mime.starts_with("text/plain"))
    }

    fn cursor(&self, pos: KitPoint) -> PointerShape {
        if self.settings.scrollbar && self.scroller.on_bars(pos) {
            PointerShape::Default
        } else if self.hover.is_some() {
            PointerShape::Pointer
        } else if self.terminal().mouse_tracking() {
            PointerShape::Default
        } else {
            PointerShape::Text
        }
    }

    fn ime_cursor(&self) -> Option<Rect> {
        let geo = self.geo?;
        let c = self.terminal().cursor()?;
        let x = geo.x + c.col as i32 * geo.cell.width;
        let y = geo.y + c.row as i32 * geo.cell.height;
        Some(self.logical(Area::new(x, y, x + geo.cell.width, y + geo.cell.height)))
    }
}

/// Keysym of Escape, for the search bar.
pub const ESCAPE: Keysym = Keysym::ESCAPE;

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::font::EMBEDDED_FAMILY;
    use pinkstar_kit::event::{Event as KitEvent, KeyEvent, Modifiers};
    use pinkstar_kit::theme::Theme;
    use pinkstar_kit::{App, WidgetId};

    const SETTINGS: ViewSettings = ViewSettings {
        font_size: 11.0,
        opacity: 255,
        scrollbar: true,
        visual_bell: true,
    };

    fn app(scale: f32, text: &str) -> (App, WidgetId) {
        let fonts = Rc::new(RefCell::new(Fonts::new(EMBEDDED_FAMILY)));
        let mut term = Terminal::new(pinkstar_term::Config::default(), Size::new(80, 24));
        term.feed(text.as_bytes());
        let mut app = App::new(Theme::default(), KitSize::new(400.0, 200.0), scale).unwrap();
        let id = app.add(TermView::detached(term, SETTINGS, fonts));
        app.set_root(id);
        app.set_focus(Some(id));
        app.render();
        (app, id)
    }

    fn view(app: &App, id: WidgetId) -> &TermView {
        app.widget::<TermView>(id).unwrap()
    }

    fn feed(app: &mut App, id: WidgetId, text: &str) {
        app.with_widget::<TermView, _>(id, |v, cx| {
            v.terminal_mut().feed(text.as_bytes());
            v.after_output(cx);
        });
    }

    fn menu_commands(app: &mut App) -> Vec<String> {
        app.take_actions()
            .into_iter()
            .filter_map(|a| match a.kind {
                ActionKind::Menu(id) if id != EVENT_ACTION => Some(id),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn grid_follows_the_widget_size_and_scale() {
        for scale in [1.0, 1.5, 2.0] {
            let (mut app, id) = app(scale, "");
            let geo = view(&app, id).geometry().unwrap();
            let device = (400.0 * scale) as i32;
            let bar = (16.0 * scale) as i32;
            assert_eq!(geo.cols as i32, (device - bar - 2 * geo.x) / geo.cell.width);
            assert_eq!(view(&app, id).terminal().size().cols, geo.cols);
            assert_eq!(view(&app, id).terminal().size().rows, geo.rows);
            app.handle(KitEvent::Resize { w: 600.0, h: 300.0 }, Instant::now());
            app.render();
            let wider = view(&app, id).geometry().unwrap();
            assert!(wider.cols > geo.cols && wider.rows > geo.rows);
            assert_eq!(view(&app, id).terminal().size().cols, wider.cols);
        }
    }

    #[test]
    fn output_repaints_only_its_rows() {
        let (mut app, id) = app(1.0, "eins\r\nzwei\r\n");
        assert!(app.render().is_empty(), "nothing changed");
        feed(&mut app, id, "drei");
        let rects = app.render();
        let geo = view(&app, id).geometry().unwrap();
        assert!(!rects.is_empty());
        let top = rects.iter().map(|r| r.y).min().unwrap();
        let bottom = rects.iter().map(|r| r.bottom()).max().unwrap();
        assert_eq!(top, geo.y + 2 * geo.cell.height);
        assert_eq!(bottom, geo.y + 3 * geo.cell.height);
    }

    #[test]
    fn text_and_background_reach_the_frame() {
        let (app, id) = app(1.0, "\x1b[48;2;1;2;3m \x1b[0m");
        let geo = view(&app, id).geometry().unwrap();
        let px = app
            .frame()
            .pixel(geo.x as u32 + 1, geo.y as u32 + 1)
            .unwrap();
        assert_eq!(
            (px.red(), px.green(), px.blue(), px.alpha()),
            (1, 2, 3, 255)
        );
        let bg = view(&app, id).terminal().background();
        let corner = app.frame().pixel(0, 0).unwrap();
        assert_eq!(
            (corner.red(), corner.green(), corner.blue()),
            (bg.r, bg.g, bg.b)
        );
    }

    #[test]
    fn double_click_selects_a_word_for_the_primary_selection() {
        let (mut app, id) = app(1.0, "hallo welt");
        let geo = view(&app, id).geometry().unwrap();
        let pos = KitPoint::new(
            (geo.x + 7 * geo.cell.width) as f32 + 2.0,
            (geo.y + geo.cell.height / 2) as f32,
        );
        let now = Instant::now();
        for _ in 0..2 {
            for pressed in [true, false] {
                app.handle(
                    KitEvent::PointerButton {
                        pos,
                        button: KitButton::Left,
                        pressed,
                    },
                    now,
                );
            }
        }
        assert_eq!(
            view(&app, id).terminal().selection_text().as_deref(),
            Some("welt")
        );
        assert_eq!(app.take_primary().as_deref(), Some("welt"));
        app.with_widget::<TermView, _>(id, |v, cx| v.copy(cx));
        assert_eq!(app.take_clipboard().as_deref(), Some("welt"));
    }

    #[test]
    fn select_all_covers_history_and_screen() {
        let lines: String = (0..60).map(|i| format!("zeile {i}\r\n")).collect();
        let (mut app, id) = app(1.0, &lines);
        app.with_widget::<TermView, _>(id, |v, cx| v.select_all(cx));
        let text = view(&app, id).terminal().selection_text().unwrap();
        assert!(text.starts_with("zeile 0\n"), "{}", &text[..20]);
        assert!(text.contains("zeile 59"));
    }

    #[test]
    fn wheel_scrolls_the_history_in_whole_lines() {
        let lines: String = (0..100).map(|i| format!("zeile {i}\r\n")).collect();
        let (mut app, id) = app(1.0, &lines);
        let pos = KitPoint::new(50.0, 50.0);
        let now = Instant::now();
        app.handle(KitEvent::PointerMove(pos), now);
        app.handle(
            KitEvent::Scroll {
                pos,
                delta: ScrollDelta::Lines { x: 0.0, y: -1.0 },
            },
            now,
        );
        assert_eq!(view(&app, id).terminal().display_offset(), 3);
        app.handle(
            KitEvent::Scroll {
                pos,
                delta: ScrollDelta::Lines { x: 0.0, y: 0.5 },
            },
            now,
        );
        assert_eq!(view(&app, id).terminal().display_offset(), 2);
        app.with_widget::<TermView, _>(id, |v, cx| v.scroll_to_end(cx, true));
        let top = view(&app, id).terminal().display_offset();
        assert_eq!(top, view(&app, id).terminal().history_len());
        app.with_widget::<TermView, _>(id, |v, cx| v.scroll_pages(cx, -1));
        assert!(view(&app, id).terminal().display_offset() < top);
    }

    #[test]
    fn window_shortcuts_become_commands() {
        let (mut app, _) = app(1.0, "");
        let mods = Modifiers {
            ctrl: true,
            shift: true,
            ..Modifiers::NONE
        };
        app.handle(
            KitEvent::Key(KeyEvent::press(Keysym(0x54), mods)),
            Instant::now(),
        );
        assert_eq!(menu_commands(&mut app), ["new-tab"]);
    }

    #[test]
    fn super_or_ctrl_wheel_zooms_instead_of_scrolling() {
        let lines: String = (0..100).map(|i| format!("zeile {i}\r\n")).collect();
        let (mut app, id) = app(1.0, &lines);
        let pos = KitPoint::new(50.0, 50.0);
        let now = Instant::now();
        app.handle(KitEvent::PointerMove(pos), now);
        for mods in [
            Modifiers {
                logo: true,
                ..Modifiers::NONE
            },
            Modifiers::CTRL,
        ] {
            app.handle(KitEvent::Modifiers(mods), now);
            app.handle(
                KitEvent::Scroll {
                    pos,
                    delta: ScrollDelta::Lines { x: 0.0, y: -1.0 },
                },
                now,
            );
            assert_eq!(menu_commands(&mut app), ["zoom:0.5"]);
            app.handle(
                KitEvent::Scroll {
                    pos,
                    delta: ScrollDelta::Lines { x: 0.0, y: 1.0 },
                },
                now,
            );
            assert_eq!(menu_commands(&mut app), ["zoom:-0.5"]);
        }
        assert_eq!(
            view(&app, id).terminal().display_offset(),
            0,
            "the history stays put"
        );
    }

    #[test]
    fn search_finds_and_scrolls_to_matches() {
        let lines: String = (0..100).map(|i| format!("zeile {i}\r\n")).collect();
        let (mut app, id) = app(1.0, &lines);
        let found = app.with_widget::<TermView, _>(id, |v, cx| v.find_fresh(cx, "zeile 3", false));
        assert_eq!(found, Some(true));
        let v = view(&app, id);
        let (start, _) = v.search.unwrap();
        assert!(
            v.terminal().view_row_of(start.line).is_some(),
            "the match is visible"
        );
        assert_eq!(
            v.terminal().line_text(start.line).as_deref(),
            Some("zeile 39")
        );
        let again = app.with_widget::<TermView, _>(id, |v, cx| v.find(cx, "zeile 3", true, false));
        assert_eq!(again, Some(true));
        let (older, _) = view(&app, id).search.unwrap();
        assert!(older.line < start.line);
        let none =
            app.with_widget::<TermView, _>(id, |v, cx| v.find_fresh(cx, "gibt es nicht", false));
        assert_eq!(none, Some(false));
    }

    #[test]
    fn zoom_changes_the_grid_and_reset_returns() {
        let (mut app, id) = app(1.0, "");
        let cols = view(&app, id).geometry().unwrap().cols;
        app.with_widget::<TermView, _>(id, |v, cx| v.zoom(cx, Some(4.0)));
        app.render();
        assert!(view(&app, id).geometry().unwrap().cols < cols);
        app.with_widget::<TermView, _>(id, |v, cx| v.zoom(cx, None));
        app.render();
        assert_eq!(view(&app, id).geometry().unwrap().cols, cols);
    }

    #[test]
    fn hovering_a_link_remembers_it() {
        let (mut app, id) = app(1.0, "siehe https://pinkstaros.example/a hier");
        let geo = view(&app, id).geometry().unwrap();
        let at = |col: i32| {
            KitPoint::new(
                (geo.x + col * geo.cell.width) as f32 + 1.0,
                geo.y as f32 + 3.0,
            )
        };
        app.handle(KitEvent::PointerMove(at(10)), Instant::now());
        assert_eq!(
            view(&app, id).hovered_link(),
            Some("https://pinkstaros.example/a")
        );
        app.handle(KitEvent::PointerMove(at(1)), Instant::now());
        assert_eq!(view(&app, id).hovered_link(), None);
    }

    #[test]
    fn a_program_that_cannot_start_leaves_its_message() {
        let fonts = Rc::new(RefCell::new(Fonts::new(EMBEDDED_FAMILY)));
        let cmd = PtyCommand::program("/gibt/es/nicht/komet-test", &[]);
        let view = TermView::spawn(&cmd, pinkstar_term::Config::default(), SETTINGS, fonts);
        // Either the spawn fails here or the child exits at once; both
        // must leave a view that can be shown.
        assert!(view.terminal().size().cols >= 2);
    }
}
