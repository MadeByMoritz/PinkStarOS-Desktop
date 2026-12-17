// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Recursive search by file name, streamed and cancellable.

use std::collections::VecDeque;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::cancel::CancelToken;
use crate::info::FileKind;
use crate::listing::NamePattern;

/// What to search.
#[derive(Debug, Clone)]
pub struct SearchOptions {
    /// Name pattern; see [`NamePattern::parse`].
    pub pattern: NamePattern,
    /// Also look at and into hidden (dot) entries.
    pub include_hidden: bool,
    /// Descend into other file systems mounted below the start folder.
    pub cross_filesystems: bool,
    /// Stay out of folders marked as caches (`CACHEDIR.TAG`), which hold
    /// what programs can make again.
    pub skip_caches: bool,
    /// Maximum depth below the start folder (`None` = unlimited).
    pub max_depth: Option<usize>,
    /// When to give up, however much is left.
    pub until: Option<Instant>,
}

impl SearchOptions {
    /// Default options for a pattern typed by the user.
    pub fn new(pattern: &str) -> Self {
        Self {
            pattern: NamePattern::parse(pattern),
            include_hidden: false,
            cross_filesystems: false,
            skip_caches: false,
            max_depth: None,
            until: None,
        }
    }
}

/// One match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    /// Full path.
    pub path: PathBuf,
    /// Kind of the entry (symlinks are reported, never followed).
    pub kind: FileKind,
}

/// A running search. It is an iterator: the caller pulls results in a
/// worker thread and forwards them to the UI as they come, so the first
/// hits show up immediately. Folders are searched breadth-first, which
/// lists shallow (usually more relevant) matches first.
#[derive(Debug)]
pub struct Search {
    opts: SearchOptions,
    cancel: CancelToken,
    root_dev: Option<u64>,
    dirs: VecDeque<(PathBuf, usize)>,
    current: Option<(fs::ReadDir, usize)>,
    unreadable: Vec<PathBuf>,
    visited: u64,
}

impl Search {
    /// Starts a search below `root`.
    pub fn new(root: &Path, opts: SearchOptions, cancel: CancelToken) -> Self {
        let root_dev = fs::metadata(root).map(|m| m.dev()).ok();
        let mut dirs = VecDeque::new();
        dirs.push_back((root.to_path_buf(), 0));
        Self {
            opts,
            cancel,
            root_dev,
            dirs,
            current: None,
            unreadable: Vec::new(),
            visited: 0,
        }
    }

    /// Folders that could not be read (permission denied and the like).
    pub fn unreadable(&self) -> &[PathBuf] {
        &self.unreadable
    }

    /// Number of entries looked at so far, for a "searched N files" hint.
    pub fn visited(&self) -> u64 {
        self.visited
    }
}

impl Iterator for Search {
    type Item = SearchHit;

    fn next(&mut self) -> Option<SearchHit> {
        loop {
            let late = self.opts.until.is_some_and(|t| Instant::now() >= t);
            if late || self.cancel.is_cancelled() {
                return None;
            }
            let Some((rd, depth)) = self.current.as_mut() else {
                let (dir, depth) = self.dirs.pop_front()?;
                if self.opts.skip_caches && dir.join("CACHEDIR.TAG").exists() {
                    continue;
                }
                match fs::read_dir(&dir) {
                    Ok(rd) => self.current = Some((rd, depth)),
                    Err(_) => self.unreadable.push(dir),
                }
                continue;
            };
            let depth = *depth;
            let Some(entry) = rd.next() else {
                self.current = None;
                continue;
            };
            let Ok(entry) = entry else {
                continue;
            };
            self.visited += 1;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !self.opts.include_hidden && name.starts_with('.') {
                continue;
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            let kind = FileKind::of(ft);
            let path = entry.path();
            if kind == FileKind::Directory && self.opts.max_depth.is_none_or(|m| depth < m) {
                let same_fs = self.opts.cross_filesystems
                    || entry
                        .metadata()
                        .is_ok_and(|m| Some(m.dev()) == self.root_dev);
                if same_fs {
                    self.dirs.push_back((path.clone(), depth + 1));
                }
            }
            if self.opts.pattern.matches(&name) {
                return Some(SearchHit { path, kind });
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn setup() -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        let r = tmp.path();
        for p in [
            "a/Report.pdf",
            "a/b/report-2.txt",
            "a/b/c/d/deep_report.md",
            ".hidden/report.txt",
            "x/other.txt",
        ] {
            let f = r.join(p);
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(f, b"").unwrap();
        }
        std::os::unix::fs::symlink(r.join("a"), r.join("x/loop")).unwrap();
        tmp
    }

    fn names(it: impl Iterator<Item = SearchHit>) -> Vec<String> {
        it.map(|h| h.path.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn substring_breadth_first() {
        let tmp = setup();
        let s = Search::new(tmp.path(), SearchOptions::new("report"), CancelToken::new());
        assert_eq!(
            names(s),
            vec!["Report.pdf", "report-2.txt", "deep_report.md"]
        );
    }

    #[test]
    fn glob_hidden_depth() {
        let tmp = setup();
        let mut o = SearchOptions::new("*.txt");
        o.include_hidden = true;
        let mut got = names(Search::new(tmp.path(), o.clone(), CancelToken::new()));
        got.sort();
        assert_eq!(got, vec!["other.txt", "report-2.txt", "report.txt"]);
        o.max_depth = Some(1);
        let mut got = names(Search::new(tmp.path(), o, CancelToken::new()));
        got.sort();
        assert_eq!(got, vec!["other.txt", "report.txt"]);
        // Folders match too.
        let got = names(Search::new(
            tmp.path(),
            SearchOptions::new("b"),
            CancelToken::new(),
        ));
        assert_eq!(got, vec!["b"]);
    }

    #[test]
    fn caches_are_skipped_on_demand() {
        let tmp = setup();
        fs::write(tmp.path().join("a/b/CACHEDIR.TAG"), b"").unwrap();
        let mut o = SearchOptions::new("report");
        let find =
            |o: &SearchOptions| names(Search::new(tmp.path(), o.clone(), CancelToken::new()));
        assert_eq!(find(&o).len(), 3);
        o.skip_caches = true;
        assert_eq!(find(&o), ["Report.pdf"]);
    }

    #[test]
    fn the_time_runs_out() {
        let tmp = setup();
        let mut o = SearchOptions::new("report");
        o.until = Some(Instant::now());
        let mut s = Search::new(tmp.path(), o, CancelToken::new());
        assert!(s.next().is_none());
    }

    #[test]
    fn cancel_stops_stream() {
        let tmp = setup();
        let t = CancelToken::new();
        let mut s = Search::new(tmp.path(), SearchOptions::new("report"), t.clone());
        assert!(s.next().is_some());
        t.cancel();
        assert!(s.next().is_none());
        assert!(s.visited() > 0);
    }

    #[test]
    fn unreadable_root() {
        let mut s = Search::new(
            Path::new("/nonexistent/dir"),
            SearchOptions::new("x"),
            CancelToken::new(),
        );
        assert!(s.next().is_none());
        assert_eq!(s.unreadable().len(), 1);
    }
}
