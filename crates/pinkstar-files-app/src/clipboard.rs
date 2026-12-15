// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Files on the clipboard and in drags.
//!
//! The kit offers the clipboard as text only, so copied files go out as one
//! absolute path per line, which terminals and editors paste usefully; the
//! encoders for `text/uri-list` and `x-special/gnome-copied-files` are here
//! for the day the kit can offer several formats at once. What
//! this process copied or cut is remembered next to the text, so pasting
//! here knows whether to move. Text from other programs is accepted as a
//! URI list, as GNOME's `copy`/`cut` format, as Nautilus' text variant of
//! it, or as plain absolute paths.

use std::path::{Path, PathBuf};

use pinkstar_xdg::uri::{path_to_uri, uri_to_path};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Copy,
    Cut,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipFiles {
    pub op: Op,
    pub paths: Vec<PathBuf>,
}

/// One absolute path per line.
pub fn encode_text(paths: &[PathBuf]) -> String {
    let lines: Vec<String> = paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    lines.join("\n")
}

/// `text/uri-list` (RFC 2483): CRLF after every URI.
pub fn encode_uri_list(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .filter_map(|p| path_to_uri(p))
        .map(|u| u + "\r\n")
        .collect()
}

/// `x-special/gnome-copied-files`, the format GTK file managers use to
/// tell a cut from a copy: the operation, then one URI per line without a
/// final line break.
pub fn encode_gnome_copied_files(op: Op, paths: &[PathBuf]) -> String {
    let mut lines = vec![match op {
        Op::Copy => "copy".to_owned(),
        Op::Cut => "cut".to_owned(),
    }];
    lines.extend(paths.iter().filter_map(|p| path_to_uri(p)));
    lines.join("\n")
}

/// Files in clipboard or drop text; `None` for ordinary text.
pub fn decode(text: &str) -> Option<ClipFiles> {
    let mut lines: Vec<&str> = text
        .lines()
        .map(|l| l.trim_end_matches('\r'))
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    if lines.first() == Some(&"x-special/nautilus-clipboard") {
        lines.remove(0);
    }
    let op = match lines.first() {
        Some(&"copy") => Some(Op::Copy),
        Some(&"cut") => Some(Op::Cut),
        _ => None,
    };
    if op.is_some() {
        lines.remove(0);
    }
    if lines.is_empty() {
        return None;
    }
    let paths: Option<Vec<PathBuf>> = lines
        .iter()
        .map(|l| {
            if l.starts_with("file:") {
                uri_to_path(l)
            } else if l.starts_with('/') {
                Some(PathBuf::from(l))
            } else {
                None
            }
        })
        .collect();
    Some(ClipFiles {
        op: op.unwrap_or(Op::Copy),
        paths: paths?,
    })
}

/// What this process put on the clipboard.
#[derive(Debug, Default)]
pub struct Clipboard {
    offered: Option<(String, ClipFiles)>,
}

impl Clipboard {
    /// Remember files being copied or cut; returns the text to offer.
    pub fn set(&mut self, op: Op, paths: Vec<PathBuf>) -> String {
        let text = encode_text(&paths);
        self.offered = Some((text.clone(), ClipFiles { op, paths }));
        text
    }

    /// The files to paste for what the seat holds now. Our own text keeps
    /// its cut flag; anything else is decoded.
    pub fn resolve(&self, seat: Option<&str>) -> Option<ClipFiles> {
        let seat = seat?;
        match &self.offered {
            Some((text, files)) if text == seat => Some(files.clone()),
            _ => decode(seat),
        }
    }

    /// After a cut was pasted the files are gone from their old place; a
    /// second paste must not try to move them again.
    pub fn finish_cut(&mut self) {
        if matches!(&self.offered, Some((_, f)) if f.op == Op::Cut) {
            self.offered = None;
        }
    }

    /// Whether `path` is waiting to be moved, to draw it faded.
    pub fn is_cut(&self, path: &Path) -> bool {
        matches!(&self.offered, Some((_, f)) if f.op == Op::Cut && f.paths.iter().any(|p| p == path))
    }

    pub fn has_cut(&self) -> bool {
        matches!(&self.offered, Some((_, f)) if f.op == Op::Cut)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths() -> Vec<PathBuf> {
        vec![PathBuf::from("/tmp/a b.txt"), PathBuf::from("/tmp/ü")]
    }

    #[test]
    fn uri_lists_round_trip() {
        let list = encode_uri_list(&paths());
        assert_eq!(list, "file:///tmp/a%20b.txt\r\nfile:///tmp/%C3%BC\r\n");
        assert_eq!(
            decode(&list),
            Some(ClipFiles {
                op: Op::Copy,
                paths: paths()
            })
        );
    }

    #[test]
    fn gnome_and_nautilus_formats() {
        let gnome = "cut\nfile:///tmp/a%20b.txt\nfile:///tmp/%C3%BC";
        assert_eq!(decode(gnome).map(|c| c.op), Some(Op::Cut));
        let nautilus = format!(
            "x-special/nautilus-clipboard\ncopy\n{}\n",
            encode_uri_list(&paths())
        );
        assert_eq!(
            decode(&nautilus),
            Some(ClipFiles {
                op: Op::Copy,
                paths: paths()
            })
        );
    }

    #[test]
    fn gnome_format_names_the_operation_and_round_trips() {
        let cut = encode_gnome_copied_files(Op::Cut, &paths());
        assert_eq!(cut, "cut\nfile:///tmp/a%20b.txt\nfile:///tmp/%C3%BC");
        assert_eq!(
            decode(&cut),
            Some(ClipFiles {
                op: Op::Cut,
                paths: paths()
            })
        );
        assert!(encode_gnome_copied_files(Op::Copy, &paths()).starts_with("copy\n"));
    }

    #[test]
    fn plain_paths_and_ordinary_text() {
        assert_eq!(
            decode(&encode_text(&paths())).map(|c| c.paths),
            Some(paths())
        );
        assert_eq!(decode("Hallo Welt"), None);
        assert_eq!(decode("/tmp/a\nkein Pfad"), None);
        assert_eq!(decode(""), None);
        assert_eq!(decode("copy\n"), None);
        assert_eq!(
            decode("# Kommentar\r\nfile:///x\r\n").map(|c| c.paths),
            Some(vec![PathBuf::from("/x")])
        );
    }

    #[test]
    fn own_cut_survives_the_round_trip() {
        let mut c = Clipboard::default();
        let text = c.set(Op::Cut, paths());
        assert!(c.is_cut(Path::new("/tmp/ü")) && c.has_cut());
        assert_eq!(c.resolve(Some(&text)).map(|f| f.op), Some(Op::Cut));
        // Someone else copied the same paths as text: a copy, not a cut.
        assert_eq!(c.resolve(Some("/tmp/ü")).map(|f| f.op), Some(Op::Copy));
        c.finish_cut();
        assert!(!c.has_cut());
        assert_eq!(c.resolve(Some(&text)).map(|f| f.op), Some(Op::Copy));
        assert_eq!(c.resolve(None), None);
    }
}
