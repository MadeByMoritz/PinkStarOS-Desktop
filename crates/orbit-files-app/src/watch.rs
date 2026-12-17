// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Folder watching with inotify.
//!
//! Events are only collected here; the window applies them after a short
//! pause, so a copy of thousands of files turns into a few updates instead
//! of one per file. Past [`RELOAD_ABOVE`] names a full reload is cheaper
//! than looking at every name.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};

/// More changed names than this in one round reload the folder.
pub const RELOAD_ABOVE: usize = 1000;

/// What happened in one folder since the last round.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DirChanges {
    /// Names to look at again (new, written, renamed here, attributes).
    pub changed: HashSet<OsString>,
    /// Names that are gone.
    pub removed: HashSet<OsString>,
    /// Too much happened or events were lost: read the folder again.
    pub reload: bool,
    /// The folder itself was deleted or moved away.
    pub gone: bool,
}

impl DirChanges {
    pub fn is_empty(&self) -> bool {
        self.changed.is_empty() && self.removed.is_empty() && !self.reload && !self.gone
    }

    /// Fold one event in. Later events win: a name deleted and created
    /// again counts as changed, one created and deleted as removed.
    pub fn apply(&mut self, mask: ReadFlags, name: Option<&OsStr>) {
        if mask.intersects(ReadFlags::DELETE_SELF | ReadFlags::MOVE_SELF | ReadFlags::IGNORED) {
            self.gone = true;
            return;
        }
        if mask.contains(ReadFlags::QUEUE_OVERFLOW) {
            self.reload = true;
            return;
        }
        if self.reload {
            return;
        }
        let Some(name) = name else {
            return;
        };
        if mask.intersects(ReadFlags::DELETE | ReadFlags::MOVED_FROM) {
            self.changed.remove(name);
            self.removed.insert(name.to_os_string());
        } else if mask.intersects(
            ReadFlags::CREATE
                | ReadFlags::MOVED_TO
                | ReadFlags::CLOSE_WRITE
                | ReadFlags::ATTRIB
                | ReadFlags::MODIFY,
        ) {
            self.removed.remove(name);
            self.changed.insert(name.to_os_string());
        }
        if self.changed.len() + self.removed.len() > RELOAD_ABOVE {
            self.changed.clear();
            self.removed.clear();
            self.reload = true;
        }
    }
}

/// One inotify instance for all folders the open tabs show.
#[derive(Debug)]
pub struct Watcher {
    fd: OwnedFd,
    /// Watch descriptor to folder and the number of tabs showing it; the
    /// kernel hands out the same descriptor for the same folder.
    wds: HashMap<i32, (PathBuf, usize)>,
}

impl Watcher {
    pub fn new() -> io::Result<Self> {
        let fd = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?;
        Ok(Self {
            fd,
            wds: HashMap::new(),
        })
    }

    /// A second descriptor of the same instance, for the event loop to
    /// wait on.
    pub fn loop_fd(&self) -> io::Result<OwnedFd> {
        self.fd.try_clone()
    }

    pub fn watch(&mut self, dir: &Path) -> io::Result<()> {
        let flags = WatchFlags::CREATE
            | WatchFlags::DELETE
            | WatchFlags::MOVED_FROM
            | WatchFlags::MOVED_TO
            | WatchFlags::CLOSE_WRITE
            | WatchFlags::ATTRIB
            | WatchFlags::MODIFY
            | WatchFlags::DELETE_SELF
            | WatchFlags::MOVE_SELF
            | WatchFlags::ONLYDIR
            | WatchFlags::EXCL_UNLINK;
        let wd = inotify::add_watch(&self.fd, dir, flags)?;
        let slot = self.wds.entry(wd).or_insert_with(|| (dir.to_path_buf(), 0));
        slot.1 += 1;
        Ok(())
    }

    pub fn unwatch(&mut self, dir: &Path) {
        let Some((&wd, _)) = self.wds.iter().find(|(_, (p, _))| p == dir) else {
            return;
        };
        let last = self.wds.get_mut(&wd).is_some_and(|slot| {
            slot.1 -= 1;
            slot.1 == 0
        });
        if last {
            self.wds.remove(&wd);
            // Fails only when the folder is gone and the watch with it.
            let _ = inotify::remove_watch(&self.fd, wd);
        }
    }

    pub fn watched(&self) -> impl Iterator<Item = &Path> {
        self.wds.values().map(|(p, _)| p.as_path())
    }

    /// Read everything the kernel has queued into `pending`, by folder.
    pub fn read(&mut self, pending: &mut HashMap<PathBuf, DirChanges>) {
        let mut buf = [MaybeUninit::<u8>::uninit(); 8192];
        let mut reader = inotify::Reader::new(self.fd.as_fd(), &mut buf);
        let mut gone = Vec::new();
        // An error means drained (EAGAIN) or a broken instance; either way
        // there is nothing more to read now.
        while let Ok(event) = reader.next() {
            let mask = event.events();
            if mask.contains(ReadFlags::QUEUE_OVERFLOW) {
                for (dir, _) in self.wds.values() {
                    pending.entry(dir.clone()).or_default().reload = true;
                }
                continue;
            }
            let Some((dir, _)) = self.wds.get(&event.wd()) else {
                continue;
            };
            let name = event.file_name().map(|n| OsStr::from_bytes(n.to_bytes()));
            let changes = pending.entry(dir.clone()).or_default();
            changes.apply(mask, name);
            if mask.contains(ReadFlags::IGNORED) {
                gone.push(event.wd());
            }
        }
        // The kernel dropped these watches; forget them so a folder created
        // again under the same name gets a fresh one.
        for wd in gone {
            self.wds.remove(&wd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(s: &str) -> Option<&OsStr> {
        Some(OsStr::new(s))
    }

    #[test]
    fn later_events_win() {
        let mut c = DirChanges::default();
        c.apply(ReadFlags::CREATE, name("a"));
        c.apply(ReadFlags::DELETE, name("a"));
        c.apply(ReadFlags::DELETE, name("b"));
        c.apply(ReadFlags::MOVED_TO, name("b"));
        c.apply(ReadFlags::CLOSE_WRITE, name("c"));
        assert!(c.removed.contains(OsStr::new("a")) && !c.changed.contains(OsStr::new("a")));
        assert!(c.changed.contains(OsStr::new("b")) && !c.removed.contains(OsStr::new("b")));
        assert!(c.changed.contains(OsStr::new("c")));
        assert!(!c.reload && !c.gone);
    }

    #[test]
    fn floods_and_losses_reload() {
        let mut c = DirChanges::default();
        for i in 0..=RELOAD_ABOVE {
            c.apply(ReadFlags::CREATE, Some(OsStr::new(&format!("f{i}"))));
        }
        assert!(c.reload && c.changed.is_empty());
        c.apply(ReadFlags::CREATE, name("x"));
        assert!(c.changed.is_empty());
        let mut c = DirChanges::default();
        c.apply(ReadFlags::QUEUE_OVERFLOW, None);
        assert!(c.reload);
        let mut c = DirChanges::default();
        c.apply(ReadFlags::DELETE_SELF, None);
        assert!(c.gone && !c.is_empty());
    }

    #[test]
    fn sees_real_changes() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let d = dir.path();
        std::fs::write(d.join("alt"), b"").unwrap_or_else(|e| panic!("{e}"));
        let mut w = Watcher::new().unwrap_or_else(|e| panic!("{e}"));
        w.watch(d).unwrap_or_else(|e| panic!("{e}"));
        w.watch(d).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(d.join("neu"), b"x").unwrap_or_else(|e| panic!("{e}"));
        std::fs::remove_file(d.join("alt")).unwrap_or_else(|e| panic!("{e}"));
        let mut pending = HashMap::new();
        w.read(&mut pending);
        let c = pending.get(d).unwrap_or_else(|| panic!("no events"));
        assert!(c.changed.contains(OsStr::new("neu")));
        assert!(c.removed.contains(OsStr::new("alt")));
        // Two tabs on one folder: the first unwatch keeps the watch.
        w.unwatch(d);
        assert_eq!(w.watched().count(), 1);
        w.unwatch(d);
        assert_eq!(w.watched().count(), 0);
    }
}
