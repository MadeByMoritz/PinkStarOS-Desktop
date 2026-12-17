// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Single line text fields and multi-line text areas.
//!
//! Both are sunken wells with a pink caret. The backend blinks it only for a
//! few seconds after the last input, so an idle window stays asleep.
//! Selection, clipboard, primary selection (middle-click paste), undo,
//! input methods and dropping text work the same in both.

use orbit_i18n::tr;
use std::time::Instant;

use crate::anim::Anim;
use crate::app::{Cx, Placement};
use crate::event::{ImeEvent, KeyEvent, Keysym, MouseButton};
use crate::geom::{Point, Rect, Size};
use crate::painter::Painter;
use crate::speech::Speech;
use crate::text::{caret_x_in, hit_in, FontSpec, TextRenderer};
use crate::theme::{Rgba, Theme};
use crate::widget::{
    ActionKind, CursorShape, DragPayload, FocusReason, PaintCx, Response, Widget, WidgetEvent,
};
use crate::widgets::edit::EditBuffer;
use crate::widgets::menu::{Menu, MenuCommand, MenuItem};
use crate::widgets::scroll::{ScrollPolicy, Scroller};
use crate::widgets::wants_menu;

/// Horizontal room between the well and the text.
const PAD_X: f32 = 8.0;
/// Room above the first and below the last line of a text area.
const PAD_Y: f32 = 4.0;
/// Shown for each character of a password.
const BULLET: char = '•';

/// What a key did to an editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keyed {
    Moved,
    Edited,
    /// Consumed without effect (undo with nothing to undo, ...).
    Nothing,
}

/// The keys text fields and text areas share. `None` means not handled.
fn common_key(
    buf: &mut EditBuffer,
    cx: &mut Cx<'_>,
    k: &KeyEvent,
    read_only: bool,
) -> Option<Keyed> {
    let (ctrl, shift, alt) = (k.mods.ctrl, k.mods.shift, k.mods.alt);
    if alt {
        return None;
    }
    let edited = |changed: bool| {
        if changed {
            Keyed::Edited
        } else {
            Keyed::Nothing
        }
    };
    let sym = k.keysym;
    let result = match sym {
        Keysym::LEFT => {
            buf.move_left(ctrl, shift);
            Keyed::Moved
        }
        Keysym::RIGHT => {
            buf.move_right(ctrl, shift);
            Keyed::Moved
        }
        Keysym::HOME => {
            buf.move_home(ctrl, shift);
            Keyed::Moved
        }
        Keysym::END => {
            buf.move_end(ctrl, shift);
            Keyed::Moved
        }
        Keysym::BACKSPACE if !read_only => edited(buf.backspace(ctrl)),
        Keysym::DELETE if !read_only => edited(buf.delete(ctrl)),
        _ if ctrl => match sym.letter() {
            Some('a') => {
                buf.select_all();
                Keyed::Moved
            }
            Some('c') => {
                if buf.selection().is_some() {
                    cx.set_clipboard(buf.selected_text().to_owned());
                }
                Keyed::Nothing
            }
            Some('x') if !read_only => match buf.cut() {
                Some(s) => {
                    cx.set_clipboard(s);
                    Keyed::Edited
                }
                None => Keyed::Nothing,
            },
            Some('v') if !read_only => match cx.clipboard() {
                Some(s) => edited(buf.insert(&s)),
                None => Keyed::Nothing,
            },
            Some('z') if !read_only && shift => edited(buf.redo()),
            Some('z') if !read_only => edited(buf.undo()),
            Some('y') if !read_only => edited(buf.redo()),
            _ => return None,
        },
        _ => {
            let text = k
                .text
                .as_deref()
                .filter(|t| !t.chars().any(char::is_control))?;
            if read_only {
                Keyed::Nothing
            } else {
                edited(buf.insert(text))
            }
        }
    };
    Some(result)
}

/// The context menu of an editor; entries that would do nothing are greyed.
fn context_menu(buf: &EditBuffer, cx: &Cx<'_>, read_only: bool, secret: bool) -> Menu {
    let edit = !read_only;
    let sel = buf.selection().is_some();
    let paste = cx.clipboard().is_some_and(|c| !c.is_empty());
    Menu::new(vec![
        MenuItem::action(tr("&Rückgängig"), "undo")
            .shortcut(tr("Strg+Z"))
            .enabled(edit && buf.can_undo()),
        MenuItem::action(tr("&Wiederholen"), "redo")
            .shortcut(tr("Strg+Y"))
            .enabled(edit && buf.can_redo()),
        MenuItem::separator(),
        MenuItem::action(tr("Aus&schneiden"), "cut")
            .shortcut(tr("Strg+X"))
            .enabled(edit && sel && !secret),
        MenuItem::action(tr("&Kopieren"), "copy")
            .shortcut(tr("Strg+C"))
            .enabled(sel && !secret),
        MenuItem::action(tr("&Einfügen"), "paste")
            .shortcut(tr("Strg+V"))
            .enabled(edit && paste),
        MenuItem::action(tr("&Löschen"), "delete").enabled(edit && sel),
        MenuItem::separator(),
        MenuItem::action(tr("&Alles auswählen"), "select-all")
            .shortcut(tr("Strg+A"))
            .enabled(!buf.text().is_empty()),
    ])
}

/// Run a command of the context menu.
fn run_command(buf: &mut EditBuffer, cx: &mut Cx<'_>, command: &str, read_only: bool) -> Keyed {
    let edit = !read_only;
    let edited = |changed: bool| {
        if changed {
            Keyed::Edited
        } else {
            Keyed::Nothing
        }
    };
    match command {
        "undo" if edit => edited(buf.undo()),
        "redo" if edit => edited(buf.redo()),
        "cut" if edit => match buf.cut() {
            Some(s) => {
                cx.set_clipboard(s);
                Keyed::Edited
            }
            None => Keyed::Nothing,
        },
        "copy" => {
            if buf.selection().is_some() {
                cx.set_clipboard(buf.selected_text().to_owned());
            }
            Keyed::Nothing
        }
        "paste" if edit => match cx.clipboard() {
            Some(s) => edited(buf.insert(&s)),
            None => Keyed::Nothing,
        },
        "delete" if edit && buf.selection().is_some() => edited(buf.delete(false)),
        "select-all" => {
            buf.select_all();
            Keyed::Moved
        }
        _ => Keyed::Nothing,
    }
}

/// Input method composition shown at the cursor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Preedit {
    text: String,
    cursor: usize,
}

/// Colours of the well, by state.
pub(crate) fn well(theme: &Theme, disabled: bool, read_only: bool) -> Rgba {
    let pal = &theme.palette;
    if disabled {
        pal.field.mix(pal.window, 0.5)
    } else if read_only {
        pal.field_alt
    } else {
        pal.field
    }
}

/// Selection colour: pink while the field has the focus, graphite without.
pub(crate) fn selection_color(theme: &Theme, focused: bool) -> Rgba {
    let pal = &theme.palette;
    if focused {
        pal.pink.mix(pal.pink_dark, 0.35)
    } else {
        pal.selection_inactive
    }
}

/// Selected text becomes the primary selection, as in every X11 and
/// Wayland program, so a middle click elsewhere pastes it.
fn offer_primary(buf: &EditBuffer, cx: &mut Cx<'_>) {
    if buf.selection().is_some() {
        cx.set_primary(buf.selected_text().to_owned());
    }
}

/// Middle click: put the caret at `at` and insert the primary selection.
fn paste_primary(buf: &mut EditBuffer, cx: &mut Cx<'_>, at: usize) -> bool {
    let Some(text) = cx.primary().filter(|t| !t.is_empty()) else {
        return false;
    };
    buf.set_cursor(at, false);
    let id = cx.id();
    cx.focus(id, FocusReason::Pointer);
    buf.insert(&text)
}

pub(crate) fn hover_ring(p: &mut Painter<'_>, r: Rect, hover: f32, focused: bool) {
    let theme = p.theme();
    if hover > 0.0 && !focused {
        let ring = theme.palette.outline_hover;
        let a = (hover.clamp(0.0, 1.0) * f32::from(ring.a)) as u8;
        p.outline(r, theme.metrics.radius, ring.with_alpha(a));
    }
}

/// A one line text field.
#[derive(Debug, Clone)]
pub struct TextField {
    buf: EditBuffer,
    placeholder: String,
    password: bool,
    read_only: bool,
    width: f32,
    /// Horizontal scroll of the text, logical pixels.
    scroll: f32,
    /// Width of the text box the scroll was computed for.
    box_w: f32,
    preedit: Option<Preedit>,
    selecting: bool,
    hover: Anim,
    caret: Option<Rect>,
    drop_at: Option<usize>,
}

impl TextField {
    pub fn new(text: &str) -> Self {
        Self {
            buf: EditBuffer::new(text, false),
            placeholder: String::new(),
            password: false,
            read_only: false,
            width: 160.0,
            scroll: 0.0,
            box_w: 0.0,
            preedit: None,
            selecting: false,
            hover: Anim::new(0.0),
            caret: None,
            drop_at: None,
        }
    }

    /// Change the hint shown while the field is empty.
    pub fn set_placeholder(&mut self, cx: &mut Cx<'_>, text: &str) {
        self.placeholder = text.to_owned();
        cx.request_paint();
    }

    /// Dim hint shown while the field is empty.
    pub fn placeholder(mut self, text: &str) -> Self {
        self.placeholder = text.to_owned();
        self
    }

    /// Show bullets instead of the characters; copying is disabled.
    pub fn password(mut self, password: bool) -> Self {
        self.password = password;
        self
    }

    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    /// Preferred width in logical pixels.
    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    pub fn text(&self) -> &str {
        self.buf.text()
    }

    pub fn buffer(&self) -> &EditBuffer {
        &self.buf
    }

    pub fn set_text(&mut self, cx: &mut Cx<'_>, text: &str) {
        self.buf.set_text(text);
        self.scroll = 0.0;
        cx.request_paint();
    }

    /// Select everything, as when the field is entered with Tab.
    pub fn select_all(&mut self, cx: &mut Cx<'_>) {
        self.buf.select_all();
        cx.request_paint();
    }

    /// Select a byte range, such as a file name without its extension.
    pub fn select(&mut self, cx: &mut Cx<'_>, range: std::ops::Range<usize>) {
        self.buf.select(range.start, range.end);
        cx.request_paint();
    }

    fn font(theme: &Theme) -> FontSpec {
        theme.fonts.ui
    }

    /// The text as drawn: bullets for passwords, with the composition.
    fn shown(&self) -> String {
        let base = if self.password {
            BULLET.to_string().repeat(self.buf.text().chars().count())
        } else {
            self.buf.text().to_owned()
        };
        match &self.preedit {
            Some(pe) => {
                let at = self.shown_pos(self.buf.cursor());
                let mut s = base;
                s.insert_str(at, &pe.text);
                s
            }
            None => base,
        }
    }

    /// Buffer offset to offset in the shown text (without composition).
    fn shown_pos(&self, pos: usize) -> usize {
        if self.password {
            self.buf.text()[..pos].chars().count() * BULLET.len_utf8()
        } else {
            pos
        }
    }

    /// Shown offset (without composition) back to a buffer offset.
    fn buffer_pos(&self, pos: usize) -> usize {
        if !self.password {
            return pos;
        }
        let n = pos / BULLET.len_utf8();
        self.buf
            .text()
            .char_indices()
            .nth(n)
            .map_or(self.buf.text().len(), |(i, _)| i)
    }

    /// Where the caret is in the shown text.
    fn shown_caret(&self) -> usize {
        let at = self.shown_pos(self.buf.cursor());
        match &self.preedit {
            Some(pe) => at + pe.cursor.min(pe.text.len()),
            None => at,
        }
    }

    fn text_box(r: Rect) -> Rect {
        Rect::new(r.x + PAD_X, r.y, (r.w - 2.0 * PAD_X).max(0.0), r.h)
    }

    /// Scroll so the caret is inside the box.
    fn follow_caret(&mut self, text: &mut TextRenderer, font: FontSpec, scale: f32, width: f32) {
        self.box_w = width;
        let shown = self.shown();
        let stops = text.caret_stops(&shown, font, scale);
        let caret = caret_x_in(&stops, self.shown_caret());
        let total = stops.last().map_or(0.0, |s| s.1);
        let room = (width - 1.0).max(0.0);
        if caret - self.scroll > room {
            self.scroll = caret - room;
        }
        if caret < self.scroll {
            self.scroll = caret;
        }
        self.scroll = self.scroll.clamp(0.0, (total - room).max(0.0)).round();
    }

    fn after_change(&mut self, cx: &mut Cx<'_>, edited: bool) {
        let font = Self::font(cx.theme());
        let scale = cx.scale();
        let width = Self::text_box(cx.rect()).w;
        self.follow_caret(&mut cx.resources().text, font, scale, width);
        cx.request_paint();
        if !self.password {
            offer_primary(&self.buf, cx);
        }
        if edited {
            cx.emit(ActionKind::TextChanged(self.buf.text().to_owned()));
        }
    }

    /// Buffer offset under a window position.
    fn hit(&self, cx: &mut Cx<'_>, pos: Point) -> usize {
        let font = Self::font(cx.theme());
        let scale = cx.scale();
        let b = Self::text_box(cx.rect());
        let base = if self.password {
            BULLET.to_string().repeat(self.buf.text().chars().count())
        } else {
            self.buf.text().to_owned()
        };
        let stops = cx.resources().text.caret_stops(&base, font, scale);
        self.buffer_pos(hit_in(&stops, pos.x - b.x + self.scroll))
    }
}

impl Widget for TextField {
    fn speech(&self) -> Option<Speech> {
        let mut speech = if self.password {
            let stars = "*".repeat(self.text().chars().count());
            Speech::new(&self.placeholder, tr("Passwortfeld"), stars)
        } else {
            Speech::new(&self.placeholder, tr("Textfeld"), self.text())
        };
        speech.edited = true;
        Some(speech)
    }

    fn measure(&mut self, cx: &mut Cx<'_>, _avail: Size) -> Size {
        Size::new(self.width, cx.theme().metrics.control_height)
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        let width = Self::text_box(rect).w;
        if width != self.box_w {
            let font = Self::font(cx.theme());
            let scale = cx.scale();
            self.follow_caret(&mut cx.resources().text, font, scale, width);
        }
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let (pal, m) = (&theme.palette, &theme.metrics);
        let font = Self::font(theme);
        let r = cx.rect;
        p.sunken(r, m.radius, well(theme, cx.disabled, self.read_only));
        hover_ring(p, r, self.hover.value(cx.now), cx.focused);
        let b = Self::text_box(r);
        let clip = Rect::new(r.x + 2.0, r.y, r.w - 4.0, r.h);
        let top = p.line_top(r, font);
        let lh = font.line_height();
        let x0 = b.x - self.scroll;
        let shown = self.shown();
        let scale = p.scale();
        let stops = p.text_renderer().caret_stops(&shown, font, scale);
        let color = if cx.disabled {
            pal.text_disabled
        } else {
            pal.text
        };
        if shown.is_empty() && !self.placeholder.is_empty() {
            p.text_at(b.x, top, clip, &self.placeholder, font, pal.text_disabled);
        }
        p.text_at(x0, top, clip, &shown, font, color);
        if let Some((a, z)) = self.buf.selection() {
            let (a, z) = (self.shown_pos(a), self.shown_pos(z));
            let xa = x0 + caret_x_in(&stops, a);
            let xz = x0 + caret_x_in(&stops, z);
            let sel = Rect::new(xa, top, xz - xa, lh).intersect(&clip);
            let sel_color = selection_color(theme, cx.focused);
            p.fill_rect(sel, sel_color);
            p.text_at(x0, top, sel, &shown, font, pal.selection_text);
        }
        if let Some(pe) = &self.preedit {
            let at = self.shown_pos(self.buf.cursor());
            let xa = x0 + caret_x_in(&stops, at);
            let xz = x0 + caret_x_in(&stops, at + pe.text.len());
            let line = Rect::new(xa, top + lh - 1.0, xz - xa, 1.0).intersect(&clip);
            p.fill_rect(line, color);
        }
        let caret_x = (x0 + caret_x_in(&stops, self.shown_caret())).round();
        let caret = Rect::new(caret_x, top, 1.0, lh);
        self.caret = Some(caret);
        if cx.focused && cx.caret_visible && self.buf.selection().is_none() && !self.read_only {
            let d = p.dev(caret);
            let w = p.px(1.0).max(1);
            p.fill_dev(crate::geom::IRect::new(d.x, d.y, w, d.h), pal.pink);
        }
        if let Some(at) = self.drop_at {
            let x = (x0 + caret_x_in(&stops, self.shown_pos(at))).round();
            p.fill_rect(Rect::new(x, top, 1.0, lh), pal.pink_light);
        }
        if cx.focused {
            // Typing goes here, so the ring shows even after a click.
            p.focus_ring(r, m.radius);
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        match event {
            WidgetEvent::PointerEnter | WidgetEvent::PointerLeave => {
                let to = if matches!(event, WidgetEvent::PointerEnter) {
                    1.0
                } else {
                    0.0
                };
                if self.hover.set(to, cx.now(), cx.theme().fast()) {
                    cx.animate();
                }
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                clicks,
                mods,
            } => {
                let at = self.hit(cx, pos);
                match clicks {
                    1 => {
                        self.buf.set_cursor(at, mods.shift);
                        self.selecting = true;
                    }
                    2 if !self.password => self.buf.select_word_at(at),
                    _ => self.buf.select_all(),
                }
                self.after_change(cx, false);
                Response::Capture
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Middle,
                ..
            } => {
                if !self.read_only {
                    let at = self.hit(cx, pos);
                    let edited = paste_primary(&mut self.buf, cx, at);
                    self.after_change(cx, edited);
                }
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Right,
                ..
            } => {
                let at = self.hit(cx, pos);
                if !self
                    .buf
                    .selection()
                    .is_some_and(|(a, z)| (a..=z).contains(&at))
                {
                    self.buf.set_cursor(at, false);
                    self.after_change(cx, false);
                }
                let menu = context_menu(&self.buf, cx, self.read_only, self.password);
                cx.open_popup(Box::new(menu), Placement::At(pos));
                Response::Handled
            }
            WidgetEvent::Message(msg) => {
                if let Some(MenuCommand(command)) = msg.downcast_ref::<MenuCommand>() {
                    let result = run_command(&mut self.buf, cx, command, self.read_only);
                    self.after_change(cx, result == Keyed::Edited);
                }
                Response::Handled
            }
            WidgetEvent::PointerMove(pos) if self.selecting => {
                let at = self.hit(cx, pos);
                if at != self.buf.cursor() {
                    self.buf.set_cursor(at, true);
                    self.after_change(cx, false);
                }
                Response::Handled
            }
            WidgetEvent::Release {
                button: MouseButton::Left,
                ..
            } => {
                self.selecting = false;
                Response::Handled
            }
            WidgetEvent::Key(k) if k.pressed => {
                if k.keysym.is_enter() && !k.mods.alt {
                    cx.emit(ActionKind::Submitted(self.buf.text().to_owned()));
                    // Enter goes on to the dialog around the field, which
                    // presses its default button.
                    return Response::Ignored;
                }
                if wants_menu(&k) {
                    let r = cx.rect();
                    let at = self.caret.map_or(r.x, |c| c.x);
                    let menu =
                        context_menu(&self.buf, cx, self.read_only, self.password).keyboard(true);
                    cx.open_popup(Box::new(menu), Placement::At(Point::new(at, r.bottom())));
                    return Response::Handled;
                }
                if self.password && k.mods.ctrl && matches!(k.keysym.letter(), Some('c' | 'x')) {
                    return Response::Handled;
                }
                match common_key(&mut self.buf, cx, &k, self.read_only) {
                    Some(result) => {
                        self.after_change(cx, result == Keyed::Edited);
                        Response::Handled
                    }
                    None => Response::Ignored,
                }
            }
            WidgetEvent::Ime(ImeEvent::Preedit { text, cursor }) => {
                self.preedit = (!text.is_empty()).then_some(Preedit { text, cursor });
                self.after_change(cx, false);
                Response::Handled
            }
            WidgetEvent::Ime(ImeEvent::Commit(text)) => {
                self.preedit = None;
                let edited = !self.read_only && self.buf.insert(&text);
                self.after_change(cx, edited);
                Response::Handled
            }
            WidgetEvent::FocusIn(reason) => {
                if reason == FocusReason::Keyboard {
                    self.buf.select_all();
                }
                self.after_change(cx, false);
                Response::Handled
            }
            WidgetEvent::FocusOut => {
                self.preedit = None;
                self.selecting = false;
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::DragMove(pos) => {
                self.drop_at = Some(self.hit(cx, pos));
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::DragLeave => {
                self.drop_at = None;
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::Drop { payload, pos } => {
                self.drop_at = None;
                let at = self.hit(cx, pos);
                self.buf.set_cursor(at, false);
                let edited = self.buf.insert(&payload.data);
                let id = cx.id();
                cx.focus(id, FocusReason::Pointer);
                self.after_change(cx, edited);
                Response::Handled
            }
            _ => Response::Ignored,
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        cx.request_paint();
        self.hover.running(now)
    }

    fn accepts_drop(&self, payload: &DragPayload) -> bool {
        !self.read_only && payload.mime == "text/plain"
    }

    fn cursor(&self, _pos: Point) -> CursorShape {
        CursorShape::Text
    }

    fn ime_cursor(&self) -> Option<Rect> {
        self.caret
    }
}

/// A multi-line text editor without line wrapping; it scrolls both ways.
#[derive(Debug, Clone)]
pub struct TextArea {
    buf: EditBuffer,
    mono: bool,
    read_only: bool,
    rows: usize,
    scroller: Scroller,
    preedit: Option<Preedit>,
    selecting: bool,
    /// Column kept while moving up and down through shorter lines.
    goal_x: Option<f32>,
    /// Widest line, logical pixels; `None` after an edit.
    content_w: Option<f32>,
    hover: Anim,
    caret: Option<Rect>,
    drop_at: Option<usize>,
}

impl TextArea {
    pub fn new(text: &str) -> Self {
        Self {
            buf: EditBuffer::new(text, true),
            mono: false,
            read_only: false,
            rows: 6,
            scroller: Scroller::new(ScrollPolicy::Auto, ScrollPolicy::Auto),
            preedit: None,
            selecting: false,
            goal_x: None,
            content_w: None,
            hover: Anim::new(0.0),
            caret: None,
            drop_at: None,
        }
    }

    /// Use the monospaced face, for code and logs.
    pub fn monospace(mut self, mono: bool) -> Self {
        self.mono = mono;
        self
    }

    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    /// Lines shown without scrolling, for the preferred height.
    pub fn rows(mut self, rows: usize) -> Self {
        self.rows = rows.max(1);
        self
    }

    pub fn text(&self) -> &str {
        self.buf.text()
    }

    pub fn buffer(&self) -> &EditBuffer {
        &self.buf
    }

    pub fn set_text(&mut self, cx: &mut Cx<'_>, text: &str) {
        self.buf.set_text(text);
        self.content_w = None;
        cx.request_layout();
    }

    /// Place the cursor, e.g. at the start after loading a file.
    pub fn set_cursor(&mut self, cx: &mut Cx<'_>, pos: usize) {
        self.buf.set_cursor(pos, false);
        self.follow_caret(cx);
        cx.request_paint();
    }

    fn font(&self, theme: &Theme) -> FontSpec {
        if self.mono {
            theme.fonts.mono
        } else {
            theme.fonts.ui
        }
    }

    fn content_size(&mut self, cx: &mut Cx<'_>) -> Size {
        let font = self.font(cx.theme());
        let w = match self.content_w {
            Some(w) => w,
            None => {
                let text = &mut cx.resources().text;
                let w = self
                    .buf
                    .text()
                    .split('\n')
                    .map(|l| text.measure(l, font))
                    .fold(0.0, f32::max)
                    .ceil();
                self.content_w = Some(w);
                w
            }
        };
        let lines = self.buf.line_count() as f32;
        Size::new(
            w + 2.0 * PAD_X + 1.0,
            lines * font.line_height() + 2.0 * PAD_Y,
        )
    }

    /// Text of a line as drawn, with the composition on the cursor line.
    fn shown_line(&self, start: usize, end: usize) -> String {
        let line = &self.buf.text()[start..end];
        match &self.preedit {
            Some(pe) if (start..=end).contains(&self.buf.cursor()) => {
                let mut s = line.to_owned();
                s.insert_str(self.buf.cursor() - start, &pe.text);
                s
            }
            _ => line.to_owned(),
        }
    }

    /// Caret position in content coordinates.
    fn caret_rect(&self, text: &mut TextRenderer, font: FontSpec, scale: f32) -> Rect {
        let cur = self.buf.cursor();
        let (start, end) = self.buf.line_bounds(cur);
        let line = self.shown_line(start, end);
        let mut at = cur - start;
        if let Some(pe) = &self.preedit {
            at += pe.cursor.min(pe.text.len());
        }
        let x = text.caret_x(&line, font, at, scale);
        let lh = font.line_height();
        let y = PAD_Y + self.buf.line_of(cur) as f32 * lh;
        Rect::new(PAD_X + x, y, 1.0, lh)
    }

    fn follow_caret(&mut self, cx: &mut Cx<'_>) {
        let font = self.font(cx.theme());
        let scale = cx.scale();
        let size = self.content_size(cx);
        let r = cx.rect().inflate(-1.0);
        self.scroller.set_geometry(cx, r, size);
        let caret = self.caret_rect(&mut cx.resources().text, font, scale);
        let margin = Rect::new(
            caret.x - PAD_X,
            caret.y - PAD_Y,
            caret.w + 2.0 * PAD_X,
            caret.h + 2.0 * PAD_Y,
        );
        self.scroller.ensure_visible(cx, margin, false);
    }

    fn after_change(&mut self, cx: &mut Cx<'_>, edited: bool) {
        if edited {
            self.content_w = None;
            cx.emit(ActionKind::TextChanged(self.buf.text().to_owned()));
        }
        self.follow_caret(cx);
        offer_primary(&self.buf, cx);
        cx.request_paint();
    }

    /// Buffer offset under a window position.
    fn hit(&self, cx: &mut Cx<'_>, pos: Point) -> usize {
        let font = self.font(cx.theme());
        let scale = cx.scale();
        let view = self.scroller.view();
        let off = self.scroller.offset(cx.now());
        let lh = font.line_height();
        let y = pos.y - view.y + off.y - PAD_Y;
        let last = self.buf.line_count() - 1;
        let line = if y < 0.0 {
            0
        } else {
            ((y / lh) as usize).min(last)
        };
        let start = self.buf.line_start(line);
        let (_, end) = self.buf.line_bounds(start);
        let x = pos.x - view.x + off.x - PAD_X;
        let text = &self.buf.text()[start..end];
        let stops = cx.resources().text.caret_stops(text, font, scale);
        start + hit_in(&stops, x)
    }

    /// Up or down by `lines`, keeping the column.
    fn move_lines(&mut self, cx: &mut Cx<'_>, lines: isize, extend: bool) {
        let font = self.font(cx.theme());
        let scale = cx.scale();
        let cur = self.buf.cursor();
        let (start, end) = self.buf.line_bounds(cur);
        let x = match self.goal_x {
            Some(x) => x,
            None => {
                cx.resources()
                    .text
                    .caret_x(&self.buf.text()[start..end], font, cur - start, scale)
            }
        };
        let line = self.buf.line_of(cur) as isize;
        let target = line + lines;
        let last = self.buf.line_count() as isize - 1;
        let to = if target < 0 {
            0
        } else if target > last {
            self.buf.text().len()
        } else {
            let s = self.buf.line_start(target as usize);
            let (_, e) = self.buf.line_bounds(s);
            let stops = cx
                .resources()
                .text
                .caret_stops(&self.buf.text()[s..e], font, scale);
            s + hit_in(&stops, x)
        };
        self.buf.set_cursor(to, extend);
        self.goal_x = Some(x);
    }

    fn page_lines(&self, theme: &Theme) -> isize {
        let lh = self.font(theme).line_height();
        ((self.scroller.view().h / lh) as isize - 1).max(1)
    }
}

impl Widget for TextArea {
    fn speech(&self) -> Option<Speech> {
        let mut speech = Speech::new("", tr("Textfeld"), self.text());
        speech.edited = true;
        Some(speech)
    }

    fn measure(&mut self, cx: &mut Cx<'_>, avail: Size) -> Size {
        let font = self.font(cx.theme());
        let h = self.rows as f32 * font.line_height() + 2.0 * PAD_Y + 2.0;
        let h = (h / 4.0).ceil() * 4.0;
        Size::new(320.0_f32.min(avail.w), h)
    }

    fn layout(&mut self, cx: &mut Cx<'_>, rect: Rect) {
        let size = self.content_size(cx);
        self.scroller.set_geometry(cx, rect.inflate(-1.0), size);
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let (pal, m) = (&theme.palette, &theme.metrics);
        let font = self.font(theme);
        let r = cx.rect;
        p.sunken(r, m.radius, well(theme, cx.disabled, self.read_only));
        hover_ring(p, r, self.hover.value(cx.now), cx.focused);
        let view = self.scroller.view();
        let off = self.scroller.offset(cx.now);
        let lh = font.line_height();
        let scale = p.scale();
        let origin = Point::new(view.x + PAD_X - off.x, view.y + PAD_Y - off.y);
        let color = if cx.disabled {
            pal.text_disabled
        } else {
            pal.text
        };
        // Lines scroll under the padding: the text box keeps a clean inner
        // margin instead of showing slivers of lines at the frame.
        let clip = Rect::new(
            view.x,
            view.y + PAD_Y,
            view.w,
            (view.h - 2.0 * PAD_Y).max(0.0),
        )
        .intersect(&r.inflate(-1.0));
        let first = (((off.y - PAD_Y) / lh).floor().max(0.0)) as usize;
        let last = (((off.y + view.h) / lh).ceil() as usize + 1).min(self.buf.line_count());
        let sel = self.buf.selection();
        let sel_color = selection_color(theme, cx.focused);
        let mut start = self.buf.line_start(first);
        for i in first..last {
            let (s, e) = self.buf.line_bounds(start);
            let line = self.shown_line(s, e);
            let top = origin.y + i as f32 * lh;
            p.text_at(origin.x, top, clip, &line, font, color);
            if let Some((a, z)) = sel.filter(|&(a, z)| z > s && a <= e) {
                let stops = p.text_renderer().caret_stops(&line, font, scale);
                let xa = caret_x_in(&stops, a.max(s) - s);
                // A selected line break shows as a little extra width.
                let xz = if z > e {
                    caret_x_in(&stops, e - s) + 4.0
                } else {
                    caret_x_in(&stops, z - s)
                };
                let band = Rect::new(origin.x + xa, top, xz - xa, lh).intersect(&clip);
                p.fill_rect(band, sel_color);
                p.text_at(origin.x, top, band, &line, font, pal.selection_text);
            }
            if let (Some(pe), true) = (&self.preedit, (s..=e).contains(&self.buf.cursor())) {
                let stops = p.text_renderer().caret_stops(&line, font, scale);
                let at = self.buf.cursor() - s;
                let xa = caret_x_in(&stops, at);
                let xz = caret_x_in(&stops, at + pe.text.len());
                let u = Rect::new(origin.x + xa, top + lh - 1.0, xz - xa, 1.0).intersect(&clip);
                p.fill_rect(u, color);
            }
            start = e + 1;
        }
        let caret = self.caret_rect(p.text_renderer(), font, scale);
        let caret = caret.translate(view.x - off.x, view.y - off.y);
        self.caret = Some(caret);
        if cx.focused
            && cx.caret_visible
            && sel.is_none()
            && !self.read_only
            && clip.contains(Point::new(caret.x, caret.y + 1.0))
        {
            let d = p.dev(caret);
            let w = p.px(1.0).max(1);
            p.fill_dev(crate::geom::IRect::new(d.x, d.y, w, d.h), pal.pink);
        }
        if let Some(at) = self.drop_at {
            let (s, e) = self.buf.line_bounds(at);
            let x = p
                .text_renderer()
                .caret_x(&self.buf.text()[s..e], font, at - s, scale);
            let y = origin.y + self.buf.line_of(at) as f32 * lh;
            p.fill_rect(
                Rect::new((origin.x + x).round(), y, 1.0, lh).intersect(&clip),
                pal.pink_light,
            );
        }
    }

    fn paint_over(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        self.scroller.paint(p, cx.now, cx.disabled);
        if cx.focused {
            p.focus_ring(cx.rect, p.theme().metrics.radius);
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        if !self.selecting {
            if let Some(r) = self.scroller.event(cx, &event) {
                return r;
            }
        }
        match event {
            WidgetEvent::Scroll { .. } => Response::Ignored,
            WidgetEvent::PointerEnter | WidgetEvent::PointerLeave => {
                let to = if matches!(event, WidgetEvent::PointerEnter) {
                    1.0
                } else {
                    0.0
                };
                if self.hover.set(to, cx.now(), cx.theme().fast()) {
                    cx.animate();
                }
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                clicks,
                mods,
            } => {
                let at = self.hit(cx, pos);
                match clicks {
                    1 => {
                        self.buf.set_cursor(at, mods.shift);
                        self.selecting = true;
                    }
                    2 => self.buf.select_word_at(at),
                    _ => self.buf.select_line_at(at),
                }
                self.goal_x = None;
                self.after_change(cx, false);
                Response::Capture
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Middle,
                ..
            } => {
                if !self.read_only {
                    let at = self.hit(cx, pos);
                    let edited = paste_primary(&mut self.buf, cx, at);
                    self.goal_x = None;
                    self.after_change(cx, edited);
                }
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Right,
                ..
            } => {
                let at = self.hit(cx, pos);
                if !self
                    .buf
                    .selection()
                    .is_some_and(|(a, z)| (a..=z).contains(&at))
                {
                    self.buf.set_cursor(at, false);
                    self.goal_x = None;
                    self.after_change(cx, false);
                }
                let menu = context_menu(&self.buf, cx, self.read_only, false);
                cx.open_popup(Box::new(menu), Placement::At(pos));
                Response::Handled
            }
            WidgetEvent::Message(msg) => {
                if let Some(MenuCommand(command)) = msg.downcast_ref::<MenuCommand>() {
                    let result = run_command(&mut self.buf, cx, command, self.read_only);
                    self.goal_x = None;
                    self.after_change(cx, result == Keyed::Edited);
                }
                Response::Handled
            }
            WidgetEvent::PointerMove(pos) if self.selecting => {
                let at = self.hit(cx, pos);
                if at != self.buf.cursor() {
                    self.buf.set_cursor(at, true);
                    self.after_change(cx, false);
                }
                Response::Handled
            }
            WidgetEvent::Release {
                button: MouseButton::Left,
                ..
            } => {
                self.selecting = false;
                Response::Handled
            }
            WidgetEvent::Key(k) if k.pressed && !k.mods.alt => {
                if wants_menu(&k) {
                    let r = cx.rect();
                    let at = self
                        .caret
                        .map_or(Point::new(r.x, r.y), |c| Point::new(c.x, c.bottom()));
                    let menu = context_menu(&self.buf, cx, self.read_only, false).keyboard(true);
                    cx.open_popup(Box::new(menu), Placement::At(at));
                    return Response::Handled;
                }
                let shift = k.mods.shift;
                let page = self.page_lines(cx.theme());
                let vertical = match k.keysym {
                    Keysym::UP => Some(-1),
                    Keysym::DOWN => Some(1),
                    Keysym::PAGE_UP => Some(-page),
                    Keysym::PAGE_DOWN => Some(page),
                    _ => None,
                };
                if let Some(n) = vertical.filter(|_| !k.mods.ctrl) {
                    self.move_lines(cx, n, shift);
                    self.after_change(cx, false);
                    return Response::Handled;
                }
                self.goal_x = None;
                if k.keysym.is_enter() {
                    let edited = !self.read_only && self.buf.insert("\n");
                    self.after_change(cx, edited);
                    return Response::Handled;
                }
                match common_key(&mut self.buf, cx, &k, self.read_only) {
                    Some(result) => {
                        self.after_change(cx, result == Keyed::Edited);
                        Response::Handled
                    }
                    None => Response::Ignored,
                }
            }
            WidgetEvent::Ime(ImeEvent::Preedit { text, cursor }) => {
                self.preedit = (!text.is_empty()).then_some(Preedit { text, cursor });
                self.after_change(cx, false);
                Response::Handled
            }
            WidgetEvent::Ime(ImeEvent::Commit(text)) => {
                self.preedit = None;
                let edited = !self.read_only && self.buf.insert(&text);
                self.after_change(cx, edited);
                Response::Handled
            }
            WidgetEvent::FocusIn(_) | WidgetEvent::FocusOut => {
                if matches!(event, WidgetEvent::FocusOut) {
                    self.preedit = None;
                    self.selecting = false;
                }
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::DragMove(pos) => {
                self.drop_at = Some(self.hit(cx, pos));
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::DragLeave => {
                self.drop_at = None;
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::Drop { payload, pos } => {
                self.drop_at = None;
                let at = self.hit(cx, pos);
                self.buf.set_cursor(at, false);
                let edited = self.buf.insert(&payload.data);
                let id = cx.id();
                cx.focus(id, FocusReason::Pointer);
                self.after_change(cx, edited);
                Response::Handled
            }
            _ => Response::Ignored,
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        cx.request_paint();
        let scrolling = self.scroller.animate(cx, now);
        self.hover.running(now) || scrolling
    }

    fn accepts_drop(&self, payload: &DragPayload) -> bool {
        !self.read_only && payload.mime == "text/plain"
    }

    fn cursor(&self, pos: Point) -> CursorShape {
        if self.scroller.on_bars(pos) {
            CursorShape::Default
        } else {
            CursorShape::Text
        }
    }

    fn ime_cursor(&self) -> Option<Rect> {
        self.caret
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::event::{Event, Modifiers};
    use crate::layout::{CrossAlign, Flex};
    use crate::widget::{Action, WidgetId};

    fn app_with(widget: impl Widget) -> (App, WidgetId) {
        let mut app = App::new(Theme::default(), Size::new(400.0, 200.0), 1.0)
            .unwrap_or_else(|| panic!("frame"));
        let root = app.add(Flex::column().cross(CrossAlign::Start));
        let w = app.add_child(root, widget);
        app.set_root(root);
        app.render();
        app.set_focus(Some(w));
        (app, w)
    }

    fn typed(app: &mut App, s: &str) {
        for c in s.chars() {
            app.handle(Event::Key(KeyEvent::typed(c)), Instant::now());
        }
    }

    fn key(app: &mut App, k: Keysym, mods: Modifiers) {
        app.handle(Event::Key(KeyEvent::press(k, mods)), Instant::now());
    }

    fn kinds(actions: Vec<Action>) -> Vec<ActionKind> {
        actions.into_iter().map(|a| a.kind).collect()
    }

    #[test]
    fn typing_editing_and_submit() {
        let (mut app, f) = app_with(TextField::new(""));
        typed(&mut app, "Hallo");
        key(&mut app, Keysym::BACKSPACE, Modifiers::NONE);
        key(&mut app, Keysym::RETURN, Modifiers::NONE);
        let text = app.widget::<TextField>(f).map(|t| t.text().to_owned());
        assert_eq!(text.as_deref(), Some("Hall"));
        let actions = kinds(app.take_actions());
        assert_eq!(actions.last(), Some(&ActionKind::Submitted("Hall".into())));
        assert_eq!(actions.len(), 7);
    }

    fn right_click(app: &mut App, pos: Point) {
        for pressed in [true, false] {
            app.handle(
                Event::PointerButton {
                    pos,
                    button: MouseButton::Right,
                    pressed,
                },
                Instant::now(),
            );
        }
    }

    #[test]
    fn context_menu_edits_through_the_buffer() {
        let (mut app, f) = app_with(TextField::new("eins zwei"));
        key(&mut app, Keysym::A, Modifiers::CTRL);
        right_click(&mut app, Point::new(20.0, 12.0));
        assert_eq!(app.popup_count(), 1);
        // The selection survives a right click inside it; K is "Kopieren".
        typed(&mut app, "k");
        assert_eq!(app.popup_count(), 0);
        assert_eq!(app.take_clipboard().as_deref(), Some("eins zwei"));
        right_click(&mut app, Point::new(20.0, 12.0));
        typed(&mut app, "l");
        let text = app.widget::<TextField>(f).map(|t| t.text().to_owned());
        assert_eq!(text.as_deref(), Some(""));
        // Nothing to cut now: the entry is greyed and its key does nothing.
        key(&mut app, Keysym::MENU, Modifiers::NONE);
        typed(&mut app, "s");
        assert_eq!(app.popup_count(), 1);
        key(&mut app, Keysym::ESCAPE, Modifiers::NONE);
        typed(&mut app, "r");
        let text = app.widget::<TextField>(f).map(|t| t.text().to_owned());
        assert_eq!(text.as_deref(), Some("r"));
    }

    #[test]
    fn password_menus_never_copy() {
        let (mut app, _) = app_with(TextField::new("geheim").password(true));
        key(&mut app, Keysym::A, Modifiers::CTRL);
        right_click(&mut app, Point::new(20.0, 12.0));
        typed(&mut app, "k");
        assert_eq!(app.take_clipboard(), None);
    }

    #[test]
    fn clipboard_round_trip() {
        let (mut app, f) = app_with(TextField::new("eins zwei"));
        key(&mut app, Keysym::A, Modifiers::CTRL);
        key(&mut app, Keysym::X, Modifiers::CTRL);
        assert_eq!(app.take_clipboard().as_deref(), Some("eins zwei"));
        app.set_clipboard_contents(Some("drei\nvier".into()));
        key(&mut app, Keysym::V, Modifiers::CTRL);
        let text = app.widget::<TextField>(f).map(|t| t.text().to_owned());
        assert_eq!(text.as_deref(), Some("drei vier"));
        key(&mut app, Keysym::Z, Modifiers::CTRL);
        key(&mut app, Keysym::Z, Modifiers::CTRL);
        let text = app.widget::<TextField>(f).map(|t| t.text().to_owned());
        assert_eq!(text.as_deref(), Some("eins zwei"));
    }

    #[test]
    fn passwords_are_not_copied() {
        let (mut app, _) = app_with(TextField::new("geheim").password(true));
        key(&mut app, Keysym::A, Modifiers::CTRL);
        key(&mut app, Keysym::C, Modifiers::CTRL);
        assert_eq!(app.take_clipboard(), None);
    }

    #[test]
    fn click_places_the_cursor_and_scrolls_long_text() {
        let long = "x".repeat(200);
        let (mut app, f) = app_with(TextField::new(&long));
        let r = app.rect(f).unwrap_or_default();
        let scroll = app.widget::<TextField>(f).map(|t| t.scroll).unwrap_or(0.0);
        assert!(scroll > 0.0, "cursor at the end scrolls the text");
        let t = Instant::now();
        key(&mut app, Keysym::HOME, Modifiers::NONE);
        assert_eq!(app.widget::<TextField>(f).map(|t| t.scroll), Some(0.0));
        let pos = Point::new(r.x + PAD_X + 0.4, r.y + 10.0);
        app.handle(
            Event::PointerButton {
                pos,
                button: MouseButton::Left,
                pressed: true,
            },
            t,
        );
        app.handle(
            Event::PointerButton {
                pos,
                button: MouseButton::Left,
                pressed: false,
            },
            t,
        );
        assert_eq!(
            app.widget::<TextField>(f).map(|t| t.buffer().cursor()),
            Some(0)
        );
    }

    #[test]
    fn ime_composition_commits() {
        let (mut app, f) = app_with(TextField::new("a"));
        let t = Instant::now();
        app.handle(
            Event::Ime(ImeEvent::Preedit {
                text: "ka".into(),
                cursor: 2,
            }),
            t,
        );
        assert!(app.ime_cursor().is_some());
        app.handle(Event::Ime(ImeEvent::Commit("か".into())), t);
        let text = app.widget::<TextField>(f).map(|t| t.text().to_owned());
        assert_eq!(text.as_deref(), Some("aか"));
    }

    #[test]
    fn text_area_moves_by_lines_and_keeps_the_column() {
        let (mut app, a) = app_with(TextArea::new("abcdef\nab\nabcdef"));
        key(&mut app, Keysym::HOME, Modifiers::CTRL);
        key(&mut app, Keysym::END, Modifiers::NONE);
        key(&mut app, Keysym::DOWN, Modifiers::NONE);
        assert_eq!(
            app.widget::<TextArea>(a).map(|t| t.buffer().cursor()),
            Some(9)
        );
        key(&mut app, Keysym::DOWN, Modifiers::NONE);
        assert_eq!(
            app.widget::<TextArea>(a).map(|t| t.buffer().cursor()),
            Some(16)
        );
        key(&mut app, Keysym::RETURN, Modifiers::NONE);
        typed(&mut app, "neu");
        let text = app.widget::<TextArea>(a).map(|t| t.text().to_owned());
        assert_eq!(text.as_deref(), Some("abcdef\nab\nabcdef\nneu"));
    }

    #[test]
    fn text_area_scrolls_to_the_caret() {
        let text: Vec<String> = (0..100).map(|i| format!("Zeile {i}")).collect();
        let (mut app, a) = app_with(TextArea::new(&text.join("\n")).rows(4));
        key(&mut app, Keysym::HOME, Modifiers::CTRL);
        assert_eq!(
            app.widget::<TextArea>(a).map(|t| t.scroller.target().y),
            Some(0.0)
        );
        key(&mut app, Keysym::END, Modifiers::CTRL);
        let max = app
            .widget::<TextArea>(a)
            .map(|t| t.scroller.max().y)
            .unwrap_or(0.0);
        assert!(max > 0.0);
        assert_eq!(
            app.widget::<TextArea>(a).map(|t| t.scroller.target().y),
            Some(max)
        );
    }

    fn middle_click(app: &mut App, pos: Point) {
        for pressed in [true, false] {
            app.handle(
                Event::PointerButton {
                    pos,
                    button: MouseButton::Middle,
                    pressed,
                },
                Instant::now(),
            );
        }
    }

    #[test]
    fn selections_become_the_primary_selection() {
        let (mut app, _) = app_with(TextField::new("eins zwei"));
        key(&mut app, Keysym::END, Modifiers::NONE);
        let word = Modifiers {
            ctrl: true,
            shift: true,
            ..Modifiers::NONE
        };
        key(&mut app, Keysym::LEFT, word);
        assert_eq!(app.take_primary().as_deref(), Some("zwei"));
        // Moving without a selection keeps the last primary selection.
        key(&mut app, Keysym::HOME, Modifiers::NONE);
        assert_eq!(app.take_primary(), None);
        let (mut app, _) = app_with(TextField::new("geheim").password(true));
        key(&mut app, Keysym::A, Modifiers::CTRL);
        assert_eq!(app.take_primary(), None);
    }

    #[test]
    fn middle_click_pastes_the_primary_selection() {
        let (mut app, f) = app_with(TextField::new("ab"));
        app.set_primary_contents(Some("X".into()));
        middle_click(&mut app, Point::new(2.0, 12.0));
        let text = app.widget::<TextField>(f).map(|t| t.text().to_owned());
        assert_eq!(text.as_deref(), Some("Xab"));
        let (mut app, a) = app_with(TextArea::new("ab").read_only(true));
        app.set_primary_contents(Some("X".into()));
        middle_click(&mut app, Point::new(2.0, 12.0));
        let text = app.widget::<TextArea>(a).map(|t| t.text().to_owned());
        assert_eq!(text.as_deref(), Some("ab"));
    }

    #[test]
    fn hidden_caret_phase_repaints_only_the_caret() {
        let (mut app, _) = app_with(TextField::new("abc"));
        app.render();
        let caret = app.ime_cursor().unwrap_or(Rect::ZERO);
        let d = caret.to_device(1.0);
        let pink = |app: &App| {
            app.frame()
                .pixel(d.x as u32, (d.y + d.h / 2) as u32)
                .map(|c| (c.red(), c.green()))
        };
        assert_eq!(pink(&app), Some((0xff, 0x3d)));
        app.set_caret_visible(false);
        let damage = app.render();
        assert_eq!(damage.len(), 1);
        assert!(damage[0].w <= 4, "{damage:?}");
        assert_ne!(pink(&app), Some((0xff, 0x3d)));
        app.set_caret_visible(true);
        app.render();
        assert_eq!(pink(&app), Some((0xff, 0x3d)));
    }
}
