// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Operating system commands (OSC).

use std::sync::Arc;

use super::{State, MAX_TITLE_LEN};
use crate::cell::Hyperlink;
use crate::color::Rgb;
use crate::event::{ClipboardKind, Event, PromptMark};
use crate::row::ROW_PROMPT;

/// Longest accepted hyperlink URI and id.
const MAX_URI_LEN: usize = 8192;
const MAX_LINK_ID_LEN: usize = 256;

fn sanitize(s: &str, max: usize) -> String {
    let mut out = String::new();
    for c in s.chars().filter(|c| !c.is_control()) {
        if out.len() + c.len_utf8() > max {
            break;
        }
        out.push(c);
    }
    out
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let hex = |c: u8| (c as char).to_digit(16);
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl State {
    pub(crate) fn osc(&mut self, data: &[u8], bell: bool) {
        let text = String::from_utf8_lossy(data);
        let (num, rest) = match text.split_once(';') {
            Some((n, r)) => (n, r),
            None => (text.as_ref(), ""),
        };
        let st = if bell { "\x07" } else { "\x1b\\" };
        match num {
            "0" | "2" => self.set_title(sanitize(rest, MAX_TITLE_LEN)),
            "1" => {}
            "4" => self.osc_palette(rest, st),
            "104" => {
                if rest.is_empty() {
                    self.palette.reset_all();
                } else {
                    for i in rest.split(';').filter_map(|s| s.parse::<u8>().ok()) {
                        self.palette.reset(i);
                    }
                }
                self.colors_changed();
            }
            "10" | "11" | "12" => {
                // "OSC 10;a;b" sets 10 to a and 11 to b, and so on.
                let first = num.as_bytes()[1] - b'0';
                for (which, spec) in (first..=2).zip(rest.split(';')) {
                    if spec == "?" {
                        let c = self.palette.dynamic(which);
                        self.write_output(
                            format!("\x1b]{};{}{st}", 10 + which, c.to_x11()).as_bytes(),
                        );
                    } else if let Some(c) = Rgb::parse_x11(spec) {
                        self.palette.set_dynamic(which, c);
                        self.colors_changed();
                    }
                }
            }
            "110" | "111" | "112" => {
                self.palette.reset_dynamic(num.as_bytes()[2] - b'0');
                self.colors_changed();
            }
            "7" => self.osc_cwd(rest),
            "8" => self.osc_link(rest),
            "52" => self.osc_clipboard(rest),
            "133" => self.osc_prompt(rest),
            _ => tracing::trace!("unhandled OSC {num}"),
        }
    }

    fn colors_changed(&mut self) {
        self.damage.full();
        if !matches!(self.events.last(), Some(Event::ColorsChanged)) {
            self.events.push(Event::ColorsChanged);
        }
    }

    fn osc_palette(&mut self, rest: &str, st: &str) {
        let mut it = rest.split(';');
        let mut changed = false;
        while let (Some(idx), Some(spec)) = (it.next(), it.next()) {
            let Ok(i) = idx.parse::<u8>() else { continue };
            if spec == "?" {
                let c = self.palette.get(i);
                self.write_output(format!("\x1b]4;{i};{}{st}", c.to_x11()).as_bytes());
            } else if let Some(c) = Rgb::parse_x11(spec) {
                self.palette.set(i, c);
                changed = true;
            }
        }
        if changed {
            self.colors_changed();
        }
    }

    fn osc_cwd(&mut self, rest: &str) {
        let path = match rest.strip_prefix("file://") {
            Some(r) => match r.find('/') {
                Some(i) => percent_decode(&r[i..]),
                None => return,
            },
            None if rest.starts_with('/') => rest.to_string(),
            None => return,
        };
        let path = sanitize(&path, 4096);
        if self.cwd.as_deref() != Some(path.as_str()) {
            self.cwd = Some(path.clone());
            self.events.push(Event::WorkingDirectory(path));
        }
    }

    fn osc_link(&mut self, rest: &str) {
        let Some((params, uri)) = rest.split_once(';') else {
            self.set_link(None);
            return;
        };
        if uri.is_empty() || uri.len() > MAX_URI_LEN {
            self.set_link(None);
            return;
        }
        let id = params
            .split(':')
            .find_map(|kv| kv.strip_prefix("id="))
            .filter(|v| !v.is_empty())
            .map(|v| sanitize(v, MAX_LINK_ID_LEN));
        let uri = sanitize(uri, MAX_URI_LEN);
        if let Some(cur) = &self.link {
            if cur.uri == uri && cur.id == id {
                return;
            }
        }
        self.set_link(Some(Arc::new(Hyperlink { id, uri })));
    }

    fn set_link(&mut self, link: Option<Arc<Hyperlink>>) {
        self.link = link.clone();
        self.cursor.pen.extra.link = link;
    }

    fn osc_clipboard(&mut self, rest: &str) {
        let Some((targets, data)) = rest.split_once(';') else {
            return;
        };
        let kind = if targets.contains(['p', 's']) && !targets.contains('c') {
            ClipboardKind::Primary
        } else {
            ClipboardKind::Clipboard
        };
        if data == "?" {
            if self.cfg.allow_clipboard_read {
                self.events.push(Event::ClipboardLoad(kind));
            } else {
                tracing::debug!("OSC 52 read request ignored (not allowed)");
            }
            return;
        }
        if !self.cfg.allow_clipboard_write {
            return;
        }
        match crate::base64::decode(data.as_bytes()) {
            Some(bytes) => {
                let text = String::from_utf8_lossy(&bytes).into_owned();
                self.events.push(Event::ClipboardStore(kind, text));
            }
            None => tracing::debug!("OSC 52 with invalid base64 ignored"),
        }
    }

    fn osc_prompt(&mut self, rest: &str) {
        let mut parts = rest.split(';');
        let mark = match parts.next() {
            Some("A") => {
                let row = self.cursor.row;
                self.grid_mut().row_mut(row).flags |= ROW_PROMPT;
                PromptMark::PromptStart
            }
            Some("B") => PromptMark::CommandStart,
            Some("C") => PromptMark::CommandExecuted,
            Some("D") => PromptMark::CommandFinished(parts.next().and_then(|s| s.parse().ok())),
            _ => return,
        };
        self.events.push(Event::Prompt(mark));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        assert_eq!(percent_decode("/a%20b/%C3%A4"), "/a b/ä");
        assert_eq!(percent_decode("/x%2"), "/x%2");
        assert_eq!(sanitize("a\x07b\u{9b}c", 10), "abc");
        assert_eq!(sanitize("äää", 4), "ää");
    }
}
