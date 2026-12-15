// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Input methods over text-input-v3.
//!
//! The compositor sends preedit and commit strings in batches that only
//! apply at `done`; the kit wants them as [`ImeEvent`]s. In the other
//! direction the kit's text focus and caret become enable, disable and
//! cursor rectangle requests.

use crate::event::ImeEvent;
use crate::geom::Rect;

/// A request for the text input object.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Request {
    Enable,
    Disable,
    CursorRect(i32, i32, i32, i32),
    Commit,
}

#[derive(Debug, Default)]
pub(super) struct TextInput {
    /// The compositor reported text-input focus on one of our surfaces.
    focused: bool,
    enabled: bool,
    rect: Option<(i32, i32, i32, i32)>,
    preedit: Option<(String, usize)>,
    commit: Option<String>,
    /// The kit shows a preedit string that has to be cleared again.
    shown: bool,
}

impl TextInput {
    /// Text-input focus arrived on a surface of ours.
    pub(super) fn enter(&mut self) {
        self.focused = true;
        self.enabled = false;
        self.rect = None;
    }

    /// Whether text-input focus is on one of our surfaces.
    pub(super) fn focused(&self) -> bool {
        self.focused
    }

    /// Text-input focus left; returns what clears a shown preedit.
    pub(super) fn leave(&mut self) -> Vec<ImeEvent> {
        self.focused = false;
        self.enabled = false;
        self.rect = None;
        self.preedit = None;
        self.commit = None;
        self.clear()
    }

    fn clear(&mut self) -> Vec<ImeEvent> {
        if std::mem::take(&mut self.shown) {
            vec![ImeEvent::Preedit {
                text: String::new(),
                cursor: 0,
            }]
        } else {
            Vec::new()
        }
    }

    /// Requests that bring the compositor in line with the kit: text input
    /// on while a text widget has the focus, and where its caret is
    /// (surface coordinates).
    pub(super) fn sync(&mut self, wants: bool, caret: Option<Rect>) -> Vec<Request> {
        if !self.focused {
            return Vec::new();
        }
        let mut out = Vec::new();
        if wants != self.enabled {
            out.push(if wants {
                Request::Enable
            } else {
                Request::Disable
            });
            self.enabled = wants;
            self.rect = None;
        }
        let rect = caret.map(|r| {
            (
                r.x.floor() as i32,
                r.y.floor() as i32,
                (r.w.ceil() as i32).max(1),
                (r.h.ceil() as i32).max(1),
            )
        });
        if wants && rect.is_some() && rect != self.rect {
            if let Some((x, y, w, h)) = rect {
                out.push(Request::CursorRect(x, y, w, h));
            }
            self.rect = rect;
        }
        if !out.is_empty() {
            out.push(Request::Commit);
        }
        out
    }

    pub(super) fn preedit_string(&mut self, text: Option<String>, cursor_begin: i32) {
        let text = text.unwrap_or_default();
        // A negative cursor means "hidden"; the kit then puts it at the end.
        let cursor = usize::try_from(cursor_begin)
            .ok()
            .filter(|&c| c <= text.len() && text.is_char_boundary(c))
            .unwrap_or(text.len());
        self.preedit = Some((text, cursor));
    }

    pub(super) fn commit_string(&mut self, text: Option<String>) {
        self.commit = text;
    }

    /// Apply the batch: committed text first, then the new preedit. A
    /// batch without preedit clears the shown one.
    pub(super) fn done(&mut self) -> Vec<ImeEvent> {
        let mut out = Vec::new();
        if let Some(text) = self.commit.take() {
            // A commit replaces the preedit in the kit.
            self.shown = false;
            out.push(ImeEvent::Commit(text));
        }
        match self.preedit.take() {
            Some((text, cursor)) if !text.is_empty() => {
                self.shown = true;
                out.push(ImeEvent::Preedit { text, cursor });
            }
            _ => out.extend(self.clear()),
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enables_while_a_text_widget_has_focus() {
        let mut ti = TextInput::default();
        // Nothing happens before the compositor gives focus.
        assert!(ti.sync(true, None).is_empty());
        ti.enter();
        let caret = Rect::new(10.2, 20.0, 1.0, 16.0);
        assert_eq!(
            ti.sync(true, Some(caret)),
            vec![
                Request::Enable,
                Request::CursorRect(10, 20, 1, 16),
                Request::Commit
            ]
        );
        assert!(ti.sync(true, Some(caret)).is_empty());
        let moved = Rect::new(18.0, 20.0, 1.0, 16.0);
        assert_eq!(
            ti.sync(true, Some(moved)),
            vec![Request::CursorRect(18, 20, 1, 16), Request::Commit]
        );
        assert_eq!(
            ti.sync(false, None),
            vec![Request::Disable, Request::Commit]
        );
    }

    #[test]
    fn batches_apply_at_done() {
        let mut ti = TextInput::default();
        ti.enter();
        ti.preedit_string(Some("ka".into()), 2);
        assert_eq!(
            ti.done(),
            vec![ImeEvent::Preedit {
                text: "ka".into(),
                cursor: 2
            }]
        );
        ti.commit_string(Some("か".into()));
        assert_eq!(ti.done(), vec![ImeEvent::Commit("か".into())]);
        // Nothing shown any more, so an empty batch sends nothing.
        assert!(ti.done().is_empty());
    }

    #[test]
    fn preedit_without_update_is_cleared() {
        let mut ti = TextInput::default();
        ti.enter();
        ti.preedit_string(Some("ab".into()), -1);
        assert_eq!(
            ti.done(),
            vec![ImeEvent::Preedit {
                text: "ab".into(),
                cursor: 2
            }]
        );
        assert_eq!(
            ti.done(),
            vec![ImeEvent::Preedit {
                text: String::new(),
                cursor: 0
            }]
        );
    }

    #[test]
    fn leave_clears_the_preedit() {
        let mut ti = TextInput::default();
        ti.enter();
        ti.preedit_string(Some("x".into()), 1);
        ti.done();
        assert_eq!(
            ti.leave(),
            vec![ImeEvent::Preedit {
                text: String::new(),
                cursor: 0
            }]
        );
        assert!(ti.sync(true, None).is_empty());
    }

    #[test]
    fn cursor_inside_a_character_goes_to_the_end() {
        let mut ti = TextInput::default();
        ti.enter();
        ti.preedit_string(Some("ä".into()), 1);
        assert_eq!(
            ti.done(),
            vec![ImeEvent::Preedit {
                text: "ä".into(),
                cursor: 2
            }]
        );
    }
}
