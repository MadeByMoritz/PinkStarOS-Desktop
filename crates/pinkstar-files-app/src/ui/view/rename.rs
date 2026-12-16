// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Editing a name in place, in the row or under the icon.
//!
//! The kit's text field cannot preselect a range, and a rename starts with
//! the name selected up to its extension, so the view runs its own small
//! editor on the kit's edit buffer.

use crate::text;
use std::ffi::{OsStr, OsString};

use pinkstar_kit::event::{ImeEvent, KeyEvent, Keysym, MouseButton};
use pinkstar_kit::geom::{IRect, Point, Rect};
use pinkstar_kit::painter::{Align, Painter};
use pinkstar_kit::text::{caret_x_in, hit_in};
use pinkstar_kit::widget::{PaintCx, Response};
use pinkstar_kit::widgets::EditBuffer;
use pinkstar_kit::{ActionKind, Cx, WidgetEvent};

use super::{FileView, CELL_PAD, ICON_GAP, ICON_PAD, PLATE_PAD, PLATE_PAD_Y};
use crate::entry::Entry;
use crate::rename::{invalid_reason, stem_range, warning};
use crate::state::ViewMode;

/// Room between the field edge and its text.
const FIELD_PAD: f32 = 4.0;
/// The field is never narrower than this.
const FIELD_MIN: f32 = 64.0;
/// Gap between the field and the hint under it.
const HINT_GAP: f32 = 4.0;

/// A name being edited.
#[derive(Debug, Clone)]
pub struct Rename {
    /// Position of the entry in the model.
    pub(super) pos: usize,
    /// Its name on disk.
    pub(super) name: OsString,
    was_hidden: bool,
    buf: EditBuffer,
    /// Logical width of the text, for the field under an icon.
    width: f32,
    /// How far long text is scrolled left.
    scroll: f32,
    selecting: bool,
    preedit: Option<String>,
    hint: Option<&'static str>,
    /// The name cannot be used; Enter does nothing.
    blocked: bool,
}

impl Rename {
    pub(super) fn new(pos: usize, e: &Entry) -> Self {
        let mut buf = EditBuffer::new(&e.name, false);
        let stem = stem_range(&e.name, e.dir_like);
        buf.select(stem.start, stem.end);
        Self {
            pos,
            name: e.os_name_owned(),
            was_hidden: e.name.starts_with('.'),
            buf,
            width: 0.0,
            scroll: 0.0,
            selecting: false,
            preedit: None,
            hint: None,
            blocked: false,
        }
    }

    pub fn text(&self) -> &str {
        self.buf.text()
    }

    /// The text as drawn: the buffer with the composition in progress.
    fn shown(&self) -> String {
        match &self.preedit {
            Some(pe) => {
                let mut s = self.buf.text().to_owned();
                s.insert_str(self.buf.cursor(), pe);
                s
            }
            None => self.buf.text().to_owned(),
        }
    }
}

/// Apply an editing key to the buffer: `Some(edited)` when the key was
/// for the editor.
fn edit_key(buf: &mut EditBuffer, cx: &mut Cx<'_>, k: &KeyEvent) -> Option<bool> {
    let (ctrl, shift) = (k.mods.ctrl, k.mods.shift);
    match k.keysym {
        Keysym::LEFT => {
            buf.move_left(ctrl, shift);
            Some(false)
        }
        Keysym::RIGHT => {
            buf.move_right(ctrl, shift);
            Some(false)
        }
        Keysym::HOME | Keysym::UP => {
            buf.move_home(true, shift);
            Some(false)
        }
        Keysym::END | Keysym::DOWN => {
            buf.move_end(true, shift);
            Some(false)
        }
        Keysym::BACKSPACE => Some(buf.backspace(ctrl)),
        Keysym::DELETE => Some(buf.delete(ctrl)),
        _ if ctrl => match k.keysym.letter() {
            Some('a') => {
                buf.select_all();
                Some(false)
            }
            Some('c') => {
                if buf.selection().is_some() {
                    cx.set_clipboard(buf.selected_text().to_owned());
                }
                Some(false)
            }
            Some('x') => match buf.cut() {
                Some(s) => {
                    cx.set_clipboard(s);
                    Some(true)
                }
                None => Some(false),
            },
            // A pasted path or list keeps only its first line.
            Some('v') => match cx.clipboard() {
                Some(s) => Some(buf.insert(s.lines().next().unwrap_or_default())),
                None => Some(false),
            },
            Some('z') if shift => Some(buf.redo()),
            Some('z') => Some(buf.undo()),
            Some('y') => Some(buf.redo()),
            // Other shortcuts are not for the file under the field.
            _ => Some(false),
        },
        _ => {
            let text = k
                .text
                .as_deref()
                .filter(|t| !t.chars().any(char::is_control))?;
            Some(buf.insert(text))
        }
    }
}

impl FileView {
    /// The field in window coordinates.
    pub(super) fn rename_rect(&self, r: &Rename) -> Rect {
        let view = self.scroller.view();
        let item = self.item_rect(r.pos);
        match self.mode {
            ViewMode::Details => {
                let (x, w) = self.spans(self.scroller.target().x)[0];
                let left = x + ICON_PAD + self.icon_small + ICON_PAD - FIELD_PAD;
                let right = (x + w - CELL_PAD + FIELD_PAD).max(left + FIELD_MIN);
                Rect::new(left, item.y, right - left, self.row_h)
            }
            ViewMode::Icons => {
                let icon = self.icon_rect(item);
                let w = (self.cell.w - 2.0 * PLATE_PAD)
                    .max(r.width.ceil() + 2.0 * FIELD_PAD + 2.0)
                    .min(view.w)
                    .round();
                let x = (item.x + (item.w - w) / 2.0)
                    .round()
                    .clamp(view.x, (view.right() - w).max(view.x));
                let h = self.line_h + 2.0 * PLATE_PAD_Y + 2.0;
                Rect::new(x, icon.bottom() + ICON_GAP - 1.0, w, h)
            }
        }
    }

    /// The part of the field that shows text.
    fn rename_text_box(&self, r: &Rename) -> Rect {
        let f = self.rename_rect(r);
        Rect::new(f.x + FIELD_PAD, f.y, (f.w - 2.0 * FIELD_PAD).max(0.0), f.h)
    }

    /// Measure the text, scroll the caret into view and check the name.
    fn rename_changed(&mut self, cx: &mut Cx<'_>) {
        let Some(r) = self.rename.take() else {
            return;
        };
        let font = cx.theme().fonts.ui;
        let scale = cx.scale();
        let shown = r.shown();
        let stops = cx.resources().text.caret_stops(&shown, font, scale);
        let mut r = r;
        r.width = stops.last().map_or(0.0, |s| s.1);
        let room = (self.rename_text_box(&r).w - 1.0).max(0.0);
        let caret = caret_x_in(
            &stops,
            r.buf.cursor() + r.preedit.as_ref().map_or(0, String::len),
        );
        if caret - r.scroll > room {
            r.scroll = caret - room;
        }
        if caret < r.scroll {
            r.scroll = caret;
        }
        r.scroll = r.scroll.clamp(0.0, (r.width - room).max(0.0)).round();
        let text = r.buf.text();
        let taken = text != r.name.to_string_lossy()
            && self
                .model
                .find(OsStr::new(text))
                .is_some_and(|p| p != r.pos);
        (r.hint, r.blocked) = match invalid_reason(text) {
            Some(why) => (Some(why), true),
            None if taken => (Some(text::name_taken()), true),
            None => (warning(text, r.was_hidden), false),
        };
        self.rename = Some(r);
        cx.request_paint();
    }

    /// End editing and hand the new name over, unless it did not change
    /// or cannot be used.
    pub(super) fn commit_rename(&mut self, cx: &mut Cx<'_>) {
        let Some(r) = self.rename.take() else {
            return;
        };
        let text = r.buf.text().to_owned();
        if r.blocked || OsStr::new(&text) == r.name.as_os_str() {
            cx.emit(ActionKind::Cancelled);
        } else {
            self.renamed = Some((r.name, text.clone()));
            cx.emit(ActionKind::Submitted(text));
        }
        cx.request_paint();
    }

    fn cancel_rename(&mut self, cx: &mut Cx<'_>) {
        if self.rename.take().is_some() {
            cx.emit(ActionKind::Cancelled);
            cx.request_paint();
        }
    }

    pub(super) fn rename_key(&mut self, cx: &mut Cx<'_>, k: &KeyEvent) -> Response {
        let Some(r) = &mut self.rename else {
            return Response::Ignored;
        };
        if k.keysym == Keysym::ESCAPE {
            self.cancel_rename(cx);
            return Response::Handled;
        }
        if k.keysym.is_enter() || k.keysym == Keysym::TAB {
            if !r.blocked {
                self.commit_rename(cx);
            }
            return Response::Handled;
        }
        if k.mods.alt || k.mods.logo {
            return Response::Ignored;
        }
        match edit_key(&mut r.buf, cx, k) {
            Some(_) => {
                self.rename_changed(cx);
                Response::Handled
            }
            None => Response::Handled,
        }
    }

    /// Byte offset in the edited text under a window position.
    fn rename_hit(&self, cx: &mut Cx<'_>, r: &Rename, pos: Point) -> usize {
        let font = cx.theme().fonts.ui;
        let scale = cx.scale();
        let b = self.rename_text_box(r);
        let stops = cx.resources().text.caret_stops(r.buf.text(), font, scale);
        hit_in(&stops, pos.x - b.x + r.scroll)
    }

    /// Pointer input while editing; `None` lets the view handle it, after
    /// a press outside the field has ended the editing.
    pub(super) fn rename_pointer(
        &mut self,
        cx: &mut Cx<'_>,
        event: &WidgetEvent,
    ) -> Option<Response> {
        let r = self.rename.as_ref()?;
        match *event {
            WidgetEvent::Press {
                pos,
                button,
                clicks,
                mods,
            } => {
                if !self.rename_rect(r).contains(pos) {
                    self.commit_rename(cx);
                    return None;
                }
                if button != MouseButton::Left {
                    return Some(Response::Handled);
                }
                let at = self.rename_hit(cx, r, pos);
                let r = self.rename.as_mut()?;
                match clicks {
                    1 => {
                        r.buf.set_cursor(at, mods.shift);
                        r.selecting = true;
                    }
                    2 => r.buf.select_word_at(at),
                    _ => r.buf.select_all(),
                }
                self.rename_changed(cx);
                Some(Response::Capture)
            }
            WidgetEvent::PointerMove(pos) if r.selecting => {
                let at = self.rename_hit(cx, r, pos);
                let r = self.rename.as_mut()?;
                if at != r.buf.cursor() {
                    r.buf.set_cursor(at, true);
                    self.rename_changed(cx);
                }
                Some(Response::Handled)
            }
            WidgetEvent::Release {
                button: MouseButton::Left,
                ..
            } if r.selecting => {
                self.rename.as_mut()?.selecting = false;
                Some(Response::Handled)
            }
            _ => None,
        }
    }

    pub(super) fn rename_ime(&mut self, cx: &mut Cx<'_>, ime: ImeEvent) -> Response {
        let Some(r) = &mut self.rename else {
            return Response::Ignored;
        };
        match ime {
            ImeEvent::Preedit { text, .. } => {
                r.preedit = (!text.is_empty()).then_some(text);
            }
            ImeEvent::Commit(text) => {
                r.preedit = None;
                r.buf.insert(&text);
            }
        }
        self.rename_changed(cx);
        Response::Handled
    }

    pub(super) fn paint_rename(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let Some(r) = &self.rename else {
            return;
        };
        let theme = p.theme();
        let (pal, m) = (&theme.palette, &theme.metrics);
        let font = theme.fonts.ui;
        let field = self.rename_rect(r);
        let view = self.scroller.view();
        if !field.intersects(&view) {
            return;
        }
        p.push_clip(view);
        p.sunken(field, m.radius, pal.field);
        let b = self.rename_text_box(r);
        let clip = Rect::new(field.x + 2.0, field.y, field.w - 4.0, field.h).intersect(&view);
        let top = p.line_top(field, font);
        let lh = font.line_height();
        let x0 = b.x - r.scroll;
        let shown = r.shown();
        let scale = p.scale();
        let stops = p.text_renderer().caret_stops(&shown, font, scale);
        p.text_at(x0, top, clip, &shown, font, pal.text);
        if let Some((a, z)) = r.buf.selection() {
            let xa = x0 + caret_x_in(&stops, a);
            let xz = x0 + caret_x_in(&stops, z);
            let sel = Rect::new(xa, top, xz - xa, lh).intersect(&clip);
            let color = if cx.focused {
                pal.pink.mix(pal.pink_dark, 0.35)
            } else {
                pal.selection_inactive
            };
            p.fill_rect(sel, color);
            p.text_at(x0, top, sel, &shown, font, pal.selection_text);
        }
        let cursor = r.buf.cursor();
        if let Some(pe) = &r.preedit {
            let xa = x0 + caret_x_in(&stops, cursor);
            let xz = x0 + caret_x_in(&stops, cursor + pe.len());
            p.fill_rect(
                Rect::new(xa, top + lh - 1.0, xz - xa, 1.0).intersect(&clip),
                pal.text,
            );
        }
        if cx.focused && cx.caret_visible && r.buf.selection().is_none() {
            let at = cursor + r.preedit.as_ref().map_or(0, String::len);
            let x = (x0 + caret_x_in(&stops, at)).round();
            let d = p.dev(Rect::new(x, top, 1.0, lh));
            let w = p.px(1.0).max(1);
            p.fill_dev(IRect::new(d.x, d.y, w, d.h), pal.pink);
        }
        if r.blocked {
            p.outline(field, m.radius, pal.pink_dark);
        } else {
            p.focus_ring(field, m.radius);
        }
        p.pop_clip();
        if let Some(hint) = r.hint {
            let w = (p.measure(hint, font) + 2.0 * m.spacing).ceil();
            let h = m.row_height;
            let below = field.bottom() + HINT_GAP;
            let y = if below + h <= view.bottom() {
                below
            } else {
                field.y - HINT_GAP - h
            };
            let x = field.x.clamp(view.x, (view.right() - w).max(view.x));
            let plate = Rect::new(x, y, w, h);
            p.shadow(plate, 0.0);
            p.raised(plate, pal.tooltip);
            let text = Rect::new(
                plate.x + m.spacing,
                plate.y,
                plate.w - 2.0 * m.spacing,
                plate.h,
            );
            p.text(text, hint, font, pal.text, Align::Start);
        }
    }
}
