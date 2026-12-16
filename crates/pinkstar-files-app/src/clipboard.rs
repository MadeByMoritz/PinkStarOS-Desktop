// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Files on the clipboard and in drags.
//!
//! Copied files go out in every format other programs look for:
//! `x-special/gnome-copied-files` (GTK file managers, knows cut from copy),
//! `text/uri-list` (mail programs, browsers, chats), KDE's cut flag, and as
//! text one absolute path per line, which terminals and editors paste
//! usefully. Read is the file list the kit hands over; without one, text is
//! accepted as a URI list, as GNOME's `copy`/`cut` format, as Nautilus'
//! text variant of it, or as plain absolute paths. What this process cut is
//! remembered to draw it faded.

use std::path::{Path, PathBuf};

use pinkstar_kit::widget::{Copied, GNOME_FILES_MIME, URI_LIST_MIME};
use pinkstar_xdg::uri::{path_to_uri, uri_to_path};

/// Set to `1` by KDE programs next to a URI list of cut files.
const KDE_CUT_MIME: &str = "application/x-kde-cutselection";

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

/// Files in every format other programs understand.
pub fn encode(op: Op, paths: &[PathBuf]) -> Copied {
    let copied = Copied::text(encode_text(paths))
        .with(GNOME_FILES_MIME, encode_gnome_copied_files(op, paths))
        .with(URI_LIST_MIME, encode_uri_list(paths));
    match op {
        Op::Copy => copied,
        Op::Cut => copied.with(KDE_CUT_MIME, "1"),
    }
}

/// The files to paste for what the clipboard holds: its file list, or text
/// that names files.
pub fn resolve(files: Option<&str>, text: Option<&str>) -> Option<ClipFiles> {
    files.and_then(decode).or_else(|| text.and_then(decode))
}

/// What this process cut and nobody pasted yet.
#[derive(Debug, Default)]
pub struct Clipboard {
    cut: Vec<PathBuf>,
}

impl Clipboard {
    /// Remember files being copied or cut; returns what to offer.
    pub fn set(&mut self, op: Op, paths: Vec<PathBuf>) -> Copied {
        let copied = encode(op, &paths);
        self.cut = match op {
            Op::Cut => paths,
            Op::Copy => Vec::new(),
        };
        copied
    }

    /// The cut files were pasted.
    pub fn finish_cut(&mut self) {
        self.cut.clear();
    }

    /// Whether `path` is waiting to be moved, to draw it faded.
    pub fn is_cut(&self, path: &Path) -> bool {
        self.cut.iter().any(|p| p == path)
    }

    pub fn has_cut(&self) -> bool {
        !self.cut.is_empty()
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
    fn copies_come_in_every_format() {
        let c = encode(Op::Copy, &paths());
        assert_eq!(c.text, "/tmp/a b.txt\n/tmp/ü");
        assert_eq!(
            c.format(URI_LIST_MIME),
            Some("file:///tmp/a%20b.txt\r\nfile:///tmp/%C3%BC\r\n")
        );
        assert!(c
            .format(GNOME_FILES_MIME)
            .is_some_and(|f| f.starts_with("copy\n")));
        assert_eq!(c.format(KDE_CUT_MIME), None);
        let c = encode(Op::Cut, &paths());
        assert_eq!(c.format(KDE_CUT_MIME), Some("1"));
    }

    #[test]
    fn a_cut_is_remembered_until_it_is_pasted() {
        let mut c = Clipboard::default();
        let copied = c.set(Op::Cut, paths());
        assert!(c.is_cut(Path::new("/tmp/ü")) && c.has_cut());
        assert_eq!(
            resolve(copied.files(), Some(&copied.text)).map(|f| f.op),
            Some(Op::Cut)
        );
        c.finish_cut();
        assert!(!c.has_cut() && !c.is_cut(Path::new("/tmp/ü")));
        c.set(Op::Cut, paths());
        c.set(Op::Copy, paths());
        assert!(!c.has_cut());
    }

    #[test]
    fn the_file_list_wins_over_text() {
        let files = resolve(Some("cut\nfile:///x"), Some("Hallo"));
        assert_eq!(files.map(|f| f.op), Some(Op::Cut));
        // Only text: plain paths are a copy, anything else no files.
        assert_eq!(resolve(None, Some("/tmp/ü")).map(|f| f.op), Some(Op::Copy));
        assert_eq!(resolve(None, Some("Hallo")), None);
        assert_eq!(resolve(None, None), None);
    }
}
