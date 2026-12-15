// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Properties of a selection: sizes, permissions and "Open with".

use std::collections::HashSet;
use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use pinkstar_xdg::apps::AppIndex;
use pinkstar_xdg::basedir::Env;
use pinkstar_xdg::desktop_entry::DesktopEntry;
use pinkstar_xdg::launch::{launch_entry, LaunchError, LaunchOptions};
use pinkstar_xdg::mime::{MimeApps, MimeDb};

use crate::cancel::CancelToken;

/// Summary of a selection, possibly still being computed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SelectionSummary {
    /// Regular files (and other non-folders), counted recursively.
    pub files: u64,
    /// Folders, counted recursively (including selected ones).
    pub dirs: u64,
    /// Symbolic links (not followed).
    pub symlinks: u64,
    /// Sum of file sizes in bytes; hard links count once.
    pub size: u64,
    /// Allocated bytes on disk.
    pub disk_usage: u64,
    /// Folders that could not be read; the totals are then lower bounds.
    pub unreadable: u64,
    /// False while counting or if cancelled.
    pub complete: bool,
}

/// Counts a selection recursively without following symlinks. Calls
/// `progress` now and then with the partial result, so a properties dialog
/// can show growing numbers. Cancellable.
pub fn summarize(
    paths: &[PathBuf],
    cancel: &CancelToken,
    mut progress: impl FnMut(&SelectionSummary),
) -> SelectionSummary {
    let mut s = SelectionSummary::default();
    let mut seen_links: HashSet<(u64, u64)> = HashSet::new();
    let mut stack: Vec<PathBuf> = paths.to_vec();
    let mut n = 0u64;
    while let Some(p) = stack.pop() {
        if cancel.is_cancelled() {
            return s;
        }
        let Ok(meta) = fs::symlink_metadata(&p) else {
            continue;
        };
        let ft = meta.file_type();
        if ft.is_dir() {
            s.dirs += 1;
            s.disk_usage += meta.blocks() * 512;
            match fs::read_dir(&p) {
                Ok(rd) => stack.extend(rd.flatten().map(|e| e.path())),
                Err(_) => s.unreadable += 1,
            }
        } else if ft.is_symlink() {
            s.symlinks += 1;
        } else {
            s.files += 1;
            // A file with several hard links occupies its space once.
            if meta.nlink() < 2 || seen_links.insert((meta.dev(), meta.ino())) {
                s.size += meta.len();
                s.disk_usage += meta.blocks() * 512;
            }
        }
        n += 1;
        if n.is_multiple_of(2048) {
            progress(&s);
        }
    }
    s.complete = true;
    progress(&s);
    s
}

/// The MIME type shared by all entries, if they all have the same one.
pub fn common_mime<'a>(mimes: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let mut it = mimes.into_iter();
    let first = it.next()?;
    it.all(|m| m == first).then_some(first)
}

/// Sets the permission bits (`0o7777` mask) of one file or folder.
pub fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(mode & 0o7777))
}

/// A change of permission bits applied to many files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ModeChange {
    /// Bits to set on regular files.
    pub file_set: u32,
    /// Bits to clear on regular files.
    pub file_clear: u32,
    /// Bits to set on folders.
    pub dir_set: u32,
    /// Bits to clear on folders.
    pub dir_clear: u32,
}

impl ModeChange {
    fn apply(&self, mode: u32, is_dir: bool) -> u32 {
        let (set, clear) = if is_dir {
            (self.dir_set, self.dir_clear)
        } else {
            (self.file_set, self.file_clear)
        };
        ((mode & !clear) | set) & 0o7777
    }
}

/// Applies a permission change to the paths and, with `recursive`, to
/// everything below them. Symlinks are skipped (their mode is meaningless).
/// Returns the files that failed; the rest is changed.
pub fn change_modes(
    paths: &[PathBuf],
    change: ModeChange,
    recursive: bool,
    cancel: &CancelToken,
) -> Vec<(PathBuf, io::Error)> {
    let mut errors = Vec::new();
    let mut stack: Vec<PathBuf> = paths.to_vec();
    while let Some(p) = stack.pop() {
        if cancel.is_cancelled() {
            break;
        }
        let meta = match fs::symlink_metadata(&p) {
            Ok(m) => m,
            Err(e) => {
                errors.push((p, e));
                continue;
            }
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let new = change.apply(meta.mode(), meta.is_dir());
        if new != meta.mode() & 0o7777 {
            if let Err(e) = set_mode(&p, new) {
                errors.push((p.clone(), e));
            }
        }
        if recursive && meta.is_dir() {
            match fs::read_dir(&p) {
                Ok(rd) => stack.extend(rd.flatten().map(|e| e.path())),
                Err(e) => errors.push((p, e)),
            }
        }
    }
    errors
}

/// Applications offered in "Open with" for a type, default first.
pub fn open_with_candidates<'a>(
    mime: &str,
    db: &MimeDb,
    apps: &'a AppIndex,
    assoc: &MimeApps,
) -> Vec<&'a DesktopEntry> {
    assoc.open_with(mime, db, apps)
}

/// Opens files with an application. Paths are passed as given; the entry's
/// `Exec` decides between paths and URIs.
pub fn open_with(
    entry: &DesktopEntry,
    files: &[PathBuf],
    env: &Env,
    options: &LaunchOptions,
) -> Result<Vec<u32>, LaunchError> {
    let targets: Vec<String> = files
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    launch_entry(entry, None, &targets, options, env)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn summary_counts_and_dedupes_hard_links() {
        let tmp = tempfile::tempdir().unwrap();
        let r = tmp.path();
        fs::create_dir_all(r.join("a/b")).unwrap();
        fs::write(r.join("a/f1"), vec![0u8; 1000]).unwrap();
        fs::write(r.join("a/b/f2"), vec![0u8; 500]).unwrap();
        fs::hard_link(r.join("a/f1"), r.join("a/b/f1-link")).unwrap();
        std::os::unix::fs::symlink("/usr", r.join("a/usr-link")).unwrap();
        let mut calls = 0;
        let s = summarize(&[r.join("a")], &CancelToken::new(), |_| calls += 1);
        assert!(s.complete);
        assert_eq!((s.files, s.dirs, s.symlinks), (3, 2, 1));
        assert_eq!(s.size, 1500);
        assert!(calls >= 1);
        let t = CancelToken::new();
        t.cancel();
        assert!(!summarize(&[r.join("a")], &t, |_| {}).complete);
        assert_eq!(common_mime(["a/b", "a/b"]), Some("a/b"));
        assert_eq!(common_mime(["a/b", "a/c"]), None);
        assert_eq!(common_mime(Vec::<&str>::new()), None);
    }

    #[test]
    fn mode_changes() {
        let tmp = tempfile::tempdir().unwrap();
        let r = tmp.path();
        fs::create_dir_all(r.join("d/sub")).unwrap();
        fs::write(r.join("d/sub/f"), b"x").unwrap();
        set_mode(&r.join("d/sub/f"), 0o600).unwrap();
        set_mode(&r.join("d/sub"), 0o700).unwrap();
        std::os::unix::fs::symlink("f", r.join("d/sub/l")).unwrap();
        // Make everything group-readable; folders also group-searchable.
        let ch = ModeChange {
            file_set: 0o040,
            dir_set: 0o050,
            ..ModeChange::default()
        };
        let errs = change_modes(&[r.join("d")], ch, true, &CancelToken::new());
        assert!(errs.is_empty());
        let mode = |p: &str| fs::metadata(r.join(p)).unwrap().mode() & 0o7777;
        assert_eq!(mode("d/sub/f"), 0o640);
        assert_eq!(mode("d/sub"), 0o750);
        let ch = ModeChange {
            file_clear: 0o040,
            ..ModeChange::default()
        };
        change_modes(&[r.join("d/sub/f")], ch, false, &CancelToken::new());
        assert_eq!(mode("d/sub/f"), 0o600);
        let errs = change_modes(&[r.join("missing")], ch, false, &CancelToken::new());
        assert_eq!(errs.len(), 1);
    }

    #[test]
    fn open_with_launches_entry() {
        let tmp = tempfile::tempdir().unwrap();
        let out = tmp.path().join("out");
        let entry = DesktopEntry::parse(
            format!(
                "[Desktop Entry]\nType=Application\nName=Writer\nExec=/bin/sh -c \"printf %%s \\\\\"$1\\\\\" > {}\" sh %f\n",
                out.display()
            )
            .as_bytes(),
            Path::new("/x.desktop"),
            None,
        )
        .unwrap();
        let pids = open_with(
            &entry,
            &[PathBuf::from("/some/file name")],
            &Env::from_process(),
            &LaunchOptions::default(),
        )
        .unwrap();
        assert_eq!(pids.len(), 1);
        for _ in 0..500 {
            if fs::read_to_string(&out).is_ok_and(|s| !s.is_empty()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(fs::read_to_string(&out).unwrap(), "/some/file name");
    }
}
