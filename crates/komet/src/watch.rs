// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Live reload of the settings file through inotify on its directory.
//!
//! The directory is watched instead of the file: editors and our own
//! save replace the file by renaming a new one over it, which would end
//! a watch on the old inode.

use std::ffi::OsString;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use rustix::fs::inotify::{self, CreateFlags, WatchFlags};

/// Watches one file name in one directory.
pub struct Watcher {
    fd: OwnedFd,
    name: OsString,
}

impl Watcher {
    /// Watches `path`. Its directory is created when missing, so a file
    /// written later is noticed too.
    pub fn new(path: &Path) -> io::Result<Watcher> {
        let dir = path
            .parent()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no directory"))?;
        let name = path
            .file_name()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no file name"))?;
        std::fs::create_dir_all(dir)?;
        let fd = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?;
        let flags = WatchFlags::CLOSE_WRITE
            | WatchFlags::MOVED_TO
            | WatchFlags::CREATE
            | WatchFlags::DELETE
            | WatchFlags::MOVED_FROM;
        inotify::add_watch(&fd, dir, flags)?;
        Ok(Watcher {
            fd,
            name: name.to_owned(),
        })
    }

    /// Reads the pending events. True when one of them concerns the file.
    pub fn drain(&mut self) -> bool {
        let mut buf = [std::mem::MaybeUninit::<u8>::uninit(); 2048];
        let mut reader = inotify::Reader::new(&self.fd, &mut buf);
        let mut relevant = false;
        // The descriptor does not block; the loop ends with EAGAIN.
        while let Ok(event) = reader.next() {
            relevant |= event
                .file_name()
                .is_some_and(|n| n.to_bytes() == self.name.as_bytes());
        }
        relevant
    }
}

impl AsFd for Watcher {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn notices_writes_and_renames_of_its_file_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("komet.toml");
        let mut w = Watcher::new(&path).unwrap();
        assert!(!w.drain());
        std::fs::write(dir.path().join("sub").join("other.toml"), "x").unwrap();
        assert!(!w.drain());
        std::fs::write(&path, "version = 1\n").unwrap();
        assert!(w.drain());
        assert!(!w.drain());
        let tmp = dir.path().join("sub").join("komet.toml.tmp");
        std::fs::write(&tmp, "version = 1\n").unwrap();
        assert!(!w.drain());
        std::fs::rename(&tmp, &path).unwrap();
        assert!(w.drain());
        std::fs::remove_file(&path).unwrap();
        assert!(w.drain());
    }
}
