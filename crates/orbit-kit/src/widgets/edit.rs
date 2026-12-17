// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The text buffer behind text fields and text areas: cursor, selection,
//! word movement and undo, without any drawing.

/// Undo steps kept per buffer.
const UNDO_LIMIT: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Snapshot {
    text: String,
    cursor: usize,
    anchor: usize,
}

/// What the last edit was, so runs of typing undo as one step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditKind {
    Typing,
    Deleting,
    Other,
}

/// Character classes for word movement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Space,
    Word,
    Punct,
}

fn class(c: char) -> Class {
    if c.is_whitespace() {
        Class::Space
    } else if c.is_alphanumeric() || c == '_' {
        Class::Word
    } else {
        Class::Punct
    }
}

/// Editable text with a cursor and a selection anchor (byte offsets on
/// char boundaries).
#[derive(Debug, Clone)]
pub struct EditBuffer {
    text: String,
    cursor: usize,
    anchor: usize,
    multiline: bool,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    last: EditKind,
}

impl EditBuffer {
    pub fn new(text: &str, multiline: bool) -> Self {
        let text = if multiline {
            text.to_owned()
        } else {
            single_line(text)
        };
        let end = text.len();
        Self {
            text,
            cursor: end,
            anchor: end,
            multiline,
            undo: Vec::new(),
            redo: Vec::new(),
            last: EditKind::Other,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn anchor(&self) -> usize {
        self.anchor
    }

    /// Replace everything, dropping the undo history.
    pub fn set_text(&mut self, text: &str) {
        *self = Self::new(text, self.multiline);
    }

    /// The selected byte range, ordered, or `None` when nothing is selected.
    pub fn selection(&self) -> Option<(usize, usize)> {
        (self.cursor != self.anchor)
            .then(|| (self.cursor.min(self.anchor), self.cursor.max(self.anchor)))
    }

    pub fn selected_text(&self) -> &str {
        self.selection()
            .and_then(|(a, b)| self.text.get(a..b))
            .unwrap_or("")
    }

    fn floor(&self, pos: usize) -> usize {
        let mut p = pos.min(self.text.len());
        while !self.text.is_char_boundary(p) {
            p -= 1;
        }
        p
    }

    /// Move the cursor; `extend` keeps the anchor and grows the selection.
    pub fn set_cursor(&mut self, pos: usize, extend: bool) {
        self.cursor = self.floor(pos);
        if !extend {
            self.anchor = self.cursor;
        }
        self.last = EditKind::Other;
    }

    pub fn select(&mut self, anchor: usize, cursor: usize) {
        self.anchor = self.floor(anchor);
        self.cursor = self.floor(cursor);
        self.last = EditKind::Other;
    }

    pub fn select_all(&mut self) {
        self.select(0, self.text.len());
    }

    /// Select the word (or run of spaces or punctuation) around `pos`.
    pub fn select_word_at(&mut self, pos: usize) {
        let pos = self.floor(pos);
        let c = self.text[pos..]
            .chars()
            .next()
            .or_else(|| self.text[..pos].chars().next_back());
        let Some(c) = c else {
            return;
        };
        let k = class(c);
        let start = self.text[..pos]
            .char_indices()
            .rev()
            .take_while(|&(_, c)| class(c) == k && c != '\n')
            .last()
            .map_or(pos, |(i, _)| i);
        let end = self.text[pos..]
            .char_indices()
            .find(|&(_, c)| class(c) != k || c == '\n')
            .map_or(self.text.len(), |(i, _)| pos + i);
        self.select(start, end);
    }

    /// Select the line around `pos`, including its line break.
    pub fn select_line_at(&mut self, pos: usize) {
        let (start, end) = self.line_bounds(pos);
        let end = if end < self.text.len() { end + 1 } else { end };
        self.select(start, end);
    }

    // --- lines ---------------------------------------------------------

    /// Start and end (before the line break) of the line holding `pos`.
    pub fn line_bounds(&self, pos: usize) -> (usize, usize) {
        let pos = self.floor(pos);
        let start = self.text[..pos].rfind('\n').map_or(0, |i| i + 1);
        let end = self.text[pos..]
            .find('\n')
            .map_or(self.text.len(), |i| pos + i);
        (start, end)
    }

    /// Index of the line holding `pos`.
    pub fn line_of(&self, pos: usize) -> usize {
        self.text[..self.floor(pos)].matches('\n').count()
    }

    pub fn line_count(&self) -> usize {
        self.text.matches('\n').count() + 1
    }

    /// Byte offset where line `index` starts; past the end gives the end.
    pub fn line_start(&self, index: usize) -> usize {
        if index == 0 {
            return 0;
        }
        self.text
            .match_indices('\n')
            .nth(index - 1)
            .map_or(self.text.len(), |(i, _)| i + 1)
    }

    /// The text of line `index` without its line break.
    pub fn line(&self, index: usize) -> &str {
        let start = self.line_start(index);
        let (_, end) = self.line_bounds(start);
        &self.text[start..end]
    }

    // --- movement ------------------------------------------------------

    fn prev_char(&self, pos: usize) -> usize {
        self.text[..pos]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn next_char(&self, pos: usize) -> usize {
        self.text[pos..]
            .chars()
            .next()
            .map_or(pos, |c| pos + c.len_utf8())
    }

    fn prev_word(&self, pos: usize) -> usize {
        let mut it = self.text[..pos].char_indices().rev().peekable();
        while it.next_if(|&(_, c)| class(c) == Class::Space).is_some() {}
        let Some(&(_, c)) = it.peek() else {
            return 0;
        };
        let k = class(c);
        let mut start = pos;
        while let Some((i, _)) = it.next_if(|&(_, c)| class(c) == k) {
            start = i;
        }
        start.min(pos)
    }

    fn next_word(&self, pos: usize) -> usize {
        let rest = &self.text[pos..];
        let mut it = rest.char_indices().peekable();
        if let Some(&(_, c)) = it.peek() {
            let k = class(c);
            if k != Class::Space {
                while it.next_if(|&(_, c)| class(c) == k).is_some() {}
            }
        }
        while it
            .next_if(|&(_, c)| class(c) == Class::Space && c != '\n')
            .is_some()
        {}
        it.peek().map_or(self.text.len(), |&(i, _)| pos + i)
    }

    /// Left: by character or word. Without `extend` a selection collapses
    /// to its start instead.
    pub fn move_left(&mut self, word: bool, extend: bool) {
        if let (Some((a, _)), false) = (self.selection(), extend) {
            self.set_cursor(a, false);
            return;
        }
        let to = if word {
            self.prev_word(self.cursor)
        } else {
            self.prev_char(self.cursor)
        };
        self.set_cursor(to, extend);
    }

    pub fn move_right(&mut self, word: bool, extend: bool) {
        if let (Some((_, b)), false) = (self.selection(), extend) {
            self.set_cursor(b, false);
            return;
        }
        let to = if word {
            self.next_word(self.cursor)
        } else {
            self.next_char(self.cursor)
        };
        self.set_cursor(to, extend);
    }

    /// Start of the line, or of the text with `document`.
    pub fn move_home(&mut self, document: bool, extend: bool) {
        let to = if document {
            0
        } else {
            self.line_bounds(self.cursor).0
        };
        self.set_cursor(to, extend);
    }

    pub fn move_end(&mut self, document: bool, extend: bool) {
        let to = if document {
            self.text.len()
        } else {
            self.line_bounds(self.cursor).1
        };
        self.set_cursor(to, extend);
    }

    // --- editing -------------------------------------------------------

    fn checkpoint(&mut self, kind: EditKind) {
        let coalesce = kind != EditKind::Other && kind == self.last && self.selection().is_none();
        if !coalesce {
            self.undo.push(Snapshot {
                text: self.text.clone(),
                cursor: self.cursor,
                anchor: self.anchor,
            });
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.last = kind;
    }

    fn replace(&mut self, start: usize, end: usize, with: &str) {
        self.text.replace_range(start..end, with);
        self.cursor = start + with.len();
        self.anchor = self.cursor;
    }

    /// Insert at the cursor, replacing the selection. Single line buffers
    /// turn line breaks into spaces. Returns whether the text changed.
    pub fn insert(&mut self, s: &str) -> bool {
        let s = if self.multiline {
            s.replace("\r\n", "\n")
        } else {
            single_line(s)
        };
        if s.is_empty() && self.selection().is_none() {
            return false;
        }
        // Typing a space or a line break closes the undo step, so undo
        // takes back one word at a time.
        let typing = s.chars().count() == 1 && !s.chars().any(char::is_whitespace);
        self.checkpoint(if typing {
            EditKind::Typing
        } else {
            EditKind::Other
        });
        let (a, b) = self.selection().unwrap_or((self.cursor, self.cursor));
        self.replace(a, b, &s);
        if !typing {
            self.last = EditKind::Other;
        }
        true
    }

    fn delete_range(&mut self, a: usize, b: usize) -> bool {
        if a == b {
            return false;
        }
        self.checkpoint(EditKind::Deleting);
        self.replace(a, b, "");
        true
    }

    /// Delete the selection or what is before the cursor.
    pub fn backspace(&mut self, word: bool) -> bool {
        if let Some((a, b)) = self.selection() {
            self.last = EditKind::Other;
            return self.delete_range(a, b);
        }
        let to = if word {
            self.prev_word(self.cursor)
        } else {
            self.prev_char(self.cursor)
        };
        self.delete_range(to, self.cursor)
    }

    /// Delete the selection or what is after the cursor.
    pub fn delete(&mut self, word: bool) -> bool {
        if let Some((a, b)) = self.selection() {
            self.last = EditKind::Other;
            return self.delete_range(a, b);
        }
        let to = if word {
            self.next_word(self.cursor)
        } else {
            self.next_char(self.cursor)
        };
        self.delete_range(self.cursor, to)
    }

    /// Remove and return the selection.
    pub fn cut(&mut self) -> Option<String> {
        let (a, b) = self.selection()?;
        let s = self.text[a..b].to_owned();
        self.last = EditKind::Other;
        self.delete_range(a, b);
        self.last = EditKind::Other;
        Some(s)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    fn restore(&mut self, s: Snapshot) -> Snapshot {
        let current = Snapshot {
            text: std::mem::replace(&mut self.text, s.text),
            cursor: self.cursor,
            anchor: self.anchor,
        };
        self.cursor = s.cursor;
        self.anchor = s.anchor;
        self.last = EditKind::Other;
        current
    }

    pub fn undo(&mut self) -> bool {
        let Some(s) = self.undo.pop() else {
            return false;
        };
        let current = self.restore(s);
        self.redo.push(current);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(s) = self.redo.pop() else {
            return false;
        };
        let current = self.restore(s);
        self.undo.push(current);
        true
    }
}

/// Line breaks and tabs become spaces in single line fields.
fn single_line(s: &str) -> String {
    s.replace("\r\n", " ")
        .chars()
        .map(|c| {
            if c == '\n' || c == '\r' || c == '\t' {
                ' '
            } else {
                c
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(buf: &mut EditBuffer, s: &str) {
        for c in s.chars() {
            buf.insert(&c.to_string());
        }
    }

    #[test]
    fn typing_undoes_word_by_word() {
        let mut b = EditBuffer::new("", false);
        typed(&mut b, "Hallo schöne Welt");
        assert_eq!(b.text(), "Hallo schöne Welt");
        assert!(b.undo());
        assert_eq!(b.text(), "Hallo schöne ");
        assert!(b.undo());
        assert!(b.undo());
        assert_eq!(b.text(), "Hallo ");
        assert!(b.redo());
        assert_eq!(b.text(), "Hallo schöne");
        typed(&mut b, "!");
        assert!(!b.can_redo());
    }

    #[test]
    fn word_movement_skips_spaces_and_classes() {
        let mut b = EditBuffer::new("foo.bar  baz", false);
        b.set_cursor(0, false);
        b.move_right(true, false);
        assert_eq!(b.cursor(), 3);
        b.move_right(true, false);
        assert_eq!(b.cursor(), 4);
        b.move_right(true, false);
        assert_eq!(b.cursor(), 9);
        b.move_left(true, false);
        assert_eq!(b.cursor(), 4);
        b.move_end(false, false);
        b.backspace(true);
        assert_eq!(b.text(), "foo.bar  ");
    }

    #[test]
    fn selection_replaces_and_collapses() {
        let mut b = EditBuffer::new("Grüße", false);
        b.set_cursor(0, false);
        b.move_right(false, true);
        b.move_right(false, true);
        b.move_right(false, true);
        assert_eq!(b.selected_text(), "Grü");
        b.move_left(false, false);
        assert_eq!((b.cursor(), b.selection()), (0, None));
        b.select_all();
        b.insert("Hi");
        assert_eq!(b.text(), "Hi");
        assert!(b.undo());
        assert_eq!(b.text(), "Grüße");
        assert_eq!(b.selected_text(), "Grüße");
    }

    #[test]
    fn single_line_flattens_breaks() {
        let mut b = EditBuffer::new("a\nb", false);
        assert_eq!(b.text(), "a b");
        b.insert("c\r\nd\te");
        assert_eq!(b.text(), "a bc d e");
    }

    #[test]
    fn lines_and_line_selection() {
        let mut b = EditBuffer::new("eins\nzwei\n\ndrei", true);
        assert_eq!(b.line_count(), 4);
        assert_eq!(b.line(1), "zwei");
        assert_eq!(b.line(2), "");
        assert_eq!(b.line_start(3), 11);
        assert_eq!(b.line_of(7), 1);
        b.select_line_at(6);
        assert_eq!(b.selected_text(), "zwei\n");
        b.set_cursor(7, false);
        b.move_home(false, false);
        assert_eq!(b.cursor(), 5);
        b.move_end(true, true);
        assert_eq!(b.selected_text(), "zwei\n\ndrei");
    }

    #[test]
    fn word_selection_and_cut() {
        let mut b = EditBuffer::new("neue Datei.txt", false);
        b.select_word_at(6);
        assert_eq!(b.selected_text(), "Datei");
        assert_eq!(b.cut().as_deref(), Some("Datei"));
        assert_eq!(b.text(), "neue .txt");
        b.delete(false);
        assert_eq!(b.text(), "neue txt");
        assert!(b.undo());
        assert!(b.undo());
        assert_eq!(b.text(), "neue Datei.txt");
    }
}
