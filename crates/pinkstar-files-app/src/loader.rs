// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Reads folders and the trash on worker threads and hands the rows to the
//! window in batches, so the first rows of a huge folder show at once and
//! the window never waits for the disk.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use pinkstar_files::listing::DirLister;
use pinkstar_files::trash::Trash;
use pinkstar_files::{CancelToken, FileInfo, InfoOptions, OwnerCache};
use pinkstar_xdg::{GuessMode, MimeDb};

use crate::entry::{Entry, Interner};
use crate::location::Location;

/// Rows of the first batch: enough to fill a window, small enough to show
/// within a frame.
pub const FIRST_BATCH: usize = 200;
/// Rows of every later batch; larger batches merge into the model with
/// fewer passes.
pub const BATCH: usize = 2000;

/// Identifies one load; the window drops messages of older loads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ticket {
    pub tab: u64,
    pub generation: u64,
}

#[derive(Debug)]
pub enum LoadMsg {
    Batch {
        ticket: Ticket,
        entries: Vec<Entry>,
    },
    Done {
        ticket: Ticket,
        /// Entries that could not be read.
        unreadable: usize,
    },
    Failed {
        ticket: Ticket,
        error: io::Error,
    },
}

impl LoadMsg {
    pub fn ticket(&self) -> Ticket {
        match self {
            LoadMsg::Batch { ticket, .. }
            | LoadMsg::Done { ticket, .. }
            | LoadMsg::Failed { ticket, .. } => *ticket,
        }
    }
}

/// What a loader needs besides the location.
#[derive(Debug, Clone)]
pub struct Sources {
    pub db: Arc<MimeDb>,
    pub owners: OwnerCache,
    pub trash: Trash,
}

impl Sources {
    fn options() -> InfoOptions {
        // Content sniffing would read every file; owner names are not
        // shown in the list. The properties dialog reads both itself.
        InfoOptions {
            mime_mode: GuessMode::NameOnly,
            owner_names: false,
        }
    }

    /// Reads one entry; `None` when it is gone.
    pub fn read(&self, path: &Path, interner: &mut Interner) -> io::Result<Entry> {
        FileInfo::read(path, &self.db, &self.owners, Self::options())
            .map(|info| Entry::from_info(info, interner, false))
    }
}

/// Reads `location` and passes every message to `sink` until it returns
/// false (the window is gone) or `cancel` fires.
pub fn run(
    location: &Location,
    ticket: Ticket,
    src: &Sources,
    cancel: &CancelToken,
    sink: &mut dyn FnMut(LoadMsg) -> bool,
) {
    match location {
        Location::Dir(dir) => run_dir(dir, ticket, src, cancel, sink),
        Location::Trash => run_trash(ticket, src, cancel, sink),
    }
}

fn run_dir(
    dir: &Path,
    ticket: Ticket,
    src: &Sources,
    cancel: &CancelToken,
    sink: &mut dyn FnMut(LoadMsg) -> bool,
) {
    let mut lister =
        match DirLister::open(dir, src.db.clone(), src.owners.clone(), Sources::options()) {
            Ok(l) => l,
            Err(error) => {
                sink(LoadMsg::Failed { ticket, error });
                return;
            }
        };
    let mut interner = Interner::default();
    let mut unreadable = 0;
    let mut size = FIRST_BATCH;
    while let Some(batch) = lister.next_batch(size) {
        if cancel.is_cancelled() {
            return;
        }
        size = BATCH;
        unreadable += batch.errors.len();
        let entries: Vec<Entry> = batch
            .entries
            .into_iter()
            .map(|info| Entry::from_info(info, &mut interner, false))
            .collect();
        if !entries.is_empty() && !sink(LoadMsg::Batch { ticket, entries }) {
            return;
        }
    }
    if !cancel.is_cancelled() {
        sink(LoadMsg::Done { ticket, unreadable });
    }
}

fn run_trash(
    ticket: Ticket,
    src: &Sources,
    cancel: &CancelToken,
    sink: &mut dyn FnMut(LoadMsg) -> bool,
) {
    let listing = src.trash.list();
    let mut interner = Interner::default();
    let mut entries = Vec::with_capacity(FIRST_BATCH);
    for item in listing.items {
        if cancel.is_cancelled() {
            return;
        }
        let info = FileInfo::read(&item.file_path(), &src.db, &src.owners, Sources::options()).ok();
        entries.push(Entry::from_trash(item, info, &mut interner));
        if entries.len() >= BATCH {
            let batch = std::mem::take(&mut entries);
            if !sink(LoadMsg::Batch {
                ticket,
                entries: batch,
            }) {
                return;
            }
        }
    }
    if !entries.is_empty() && !sink(LoadMsg::Batch { ticket, entries }) {
        return;
    }
    sink(LoadMsg::Done {
        ticket,
        unreadable: listing.broken.len(),
    });
}

/// Runs [`run`] on a thread of its own.
pub fn spawn(
    location: Location,
    ticket: Ticket,
    src: Sources,
    cancel: CancelToken,
    mut sink: impl FnMut(LoadMsg) -> bool + Send + 'static,
) -> io::Result<()> {
    std::thread::Builder::new()
        .name("pinkstar-files-load".into())
        .spawn(move || run(&location, ticket, &src, &cancel, &mut sink))
        .map(|_| ())
}

/// Result of re-reading single names after the folder changed.
#[derive(Debug, Default)]
pub struct Refresh {
    pub dir: PathBuf,
    /// New or changed entries.
    pub entries: Vec<Entry>,
    /// Names that no longer exist.
    pub removed: Vec<OsString>,
}

/// Re-reads `names` in `dir`.
pub fn refresh(dir: &Path, names: Vec<OsString>, src: &Sources) -> Refresh {
    let mut out = Refresh {
        dir: dir.to_path_buf(),
        ..Refresh::default()
    };
    let mut interner = Interner::default();
    for name in names {
        match src.read(&dir.join(&name), &mut interner) {
            Ok(e) => out.entries.push(e),
            Err(e) if e.kind() == io::ErrorKind::NotFound => out.removed.push(name),
            // Unreadable for a moment (being replaced): the next event
            // brings it back.
            Err(_) => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn sources(home: &Path) -> Sources {
        Sources {
            db: Arc::new(MimeDb::default()),
            owners: OwnerCache::new(),
            trash: Trash::with_home(home.join("Trash")),
        }
    }

    fn collect(location: &Location, src: &Sources) -> Vec<LoadMsg> {
        let mut out = Vec::new();
        let ticket = Ticket {
            tab: 1,
            generation: 7,
        };
        run(location, ticket, src, &CancelToken::new(), &mut |m| {
            out.push(m);
            true
        });
        out
    }

    #[test]
    fn lists_a_folder_in_batches() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        for i in 0..(FIRST_BATCH + 5) {
            fs::write(tmp.path().join(format!("f{i}.txt")), b"x").unwrap_or_else(|e| panic!("{e}"));
        }
        fs::create_dir(tmp.path().join("sub")).unwrap_or_else(|e| panic!("{e}"));
        let src = sources(tmp.path());
        let msgs = collect(&Location::Dir(tmp.path().to_path_buf()), &src);
        let sizes: Vec<usize> = msgs
            .iter()
            .filter_map(|m| match m {
                LoadMsg::Batch { entries, .. } => Some(entries.len()),
                _ => None,
            })
            .collect();
        assert_eq!(sizes, vec![FIRST_BATCH, 6]);
        assert!(matches!(
            msgs.last(),
            Some(LoadMsg::Done { unreadable: 0, ticket }) if ticket.generation == 7
        ));
        let dirs = msgs
            .iter()
            .filter_map(|m| match m {
                LoadMsg::Batch { entries, .. } => Some(entries),
                _ => None,
            })
            .flatten()
            .filter(|e| e.dir_like)
            .count();
        assert_eq!(dirs, 1);
    }

    #[test]
    fn reports_a_missing_folder() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let src = sources(tmp.path());
        let msgs = collect(&Location::Dir(tmp.path().join("nope")), &src);
        assert_eq!(msgs.len(), 1);
        assert!(matches!(&msgs[0], LoadMsg::Failed { error, .. }
            if error.kind() == io::ErrorKind::NotFound));
    }

    #[test]
    fn stops_when_the_window_is_gone() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        for i in 0..(FIRST_BATCH * 2) {
            fs::write(tmp.path().join(format!("f{i}")), b"").unwrap_or_else(|e| panic!("{e}"));
        }
        let src = sources(tmp.path());
        let mut calls = 0;
        let ticket = Ticket {
            tab: 0,
            generation: 0,
        };
        run(
            &Location::Dir(tmp.path().to_path_buf()),
            ticket,
            &src,
            &CancelToken::new(),
            &mut |_| {
                calls += 1;
                false
            },
        );
        assert_eq!(calls, 1);
    }

    #[test]
    fn lists_the_trash() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let src = sources(tmp.path());
        let doomed = tmp.path().join("alt.txt");
        fs::write(&doomed, b"abc").unwrap_or_else(|e| panic!("{e}"));
        src.trash
            .trash_into(&doomed, src.trash.home())
            .unwrap_or_else(|e| panic!("{e:?}"));
        let msgs = collect(&Location::Trash, &src);
        let LoadMsg::Batch { entries, .. } = &msgs[0] else {
            panic!("expected a batch, got {msgs:?}");
        };
        assert_eq!(entries.len(), 1);
        assert_eq!(&*entries[0].name, "alt.txt");
        assert_eq!(entries[0].size, 3);
        assert!(entries[0].trash.is_some());
        assert!(matches!(msgs[1], LoadMsg::Done { .. }));
    }

    #[test]
    fn refresh_splits_changed_and_removed() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        fs::write(tmp.path().join("da"), b"12345").unwrap_or_else(|e| panic!("{e}"));
        let src = sources(tmp.path());
        let r = refresh(
            tmp.path(),
            vec![OsString::from("da"), OsString::from("weg")],
            &src,
        );
        assert_eq!(r.entries.len(), 1);
        assert_eq!(r.entries[0].size, 5);
        assert_eq!(r.removed, vec![OsString::from("weg")]);
    }
}
