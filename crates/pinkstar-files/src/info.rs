// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Metadata of a single file as the file manager shows it.

use std::ffi::OsString;
use std::fs::{self, Metadata};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use pinkstar_xdg::mime::{GuessMode, MimeDb, DIRECTORY, SYMLINK};

use crate::sys::OwnerCache;

/// Type of a directory entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FileKind {
    /// Directory.
    Directory,
    /// Regular file.
    File,
    /// Symbolic link (never followed for this field).
    Symlink,
    /// Block device.
    BlockDevice,
    /// Character device.
    CharDevice,
    /// Named pipe.
    Fifo,
    /// Unix socket.
    Socket,
}

impl FileKind {
    /// Kind of a file type.
    pub fn of(ft: fs::FileType) -> Self {
        if ft.is_dir() {
            FileKind::Directory
        } else if ft.is_symlink() {
            FileKind::Symlink
        } else if ft.is_block_device() {
            FileKind::BlockDevice
        } else if ft.is_char_device() {
            FileKind::CharDevice
        } else if ft.is_fifo() {
            FileKind::Fifo
        } else if ft.is_socket() {
            FileKind::Socket
        } else {
            FileKind::File
        }
    }
}

/// Everything a file view needs about one entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileInfo {
    /// Full path.
    pub path: PathBuf,
    /// File name as stored on disk (may be invalid UTF-8).
    pub name: OsString,
    /// Name for display, with invalid UTF-8 replaced.
    pub display_name: String,
    /// Kind of the entry itself (a symlink stays a symlink).
    pub kind: FileKind,
    /// For symlinks: kind of the final target, `None` if the link is broken.
    pub target_kind: Option<FileKind>,
    /// For symlinks: the link text.
    pub symlink_target: Option<PathBuf>,
    /// Size in bytes (of the link itself for symlinks).
    pub size: u64,
    /// Allocated bytes on disk.
    pub disk_usage: u64,
    /// Last modification.
    pub modified: Option<SystemTime>,
    /// Last access.
    pub accessed: Option<SystemTime>,
    /// Last status change.
    pub changed: Option<SystemTime>,
    /// Creation time, where the file system records it.
    pub created: Option<SystemTime>,
    /// Permission bits including setuid, setgid and sticky (`st_mode & 0o7777`).
    pub mode: u32,
    /// Owner user ID.
    pub uid: u32,
    /// Owner group ID.
    pub gid: u32,
    /// Owner user name, if known.
    pub owner: Option<Arc<str>>,
    /// Owner group name, if known.
    pub group: Option<Arc<str>>,
    /// Device ID of the containing file system.
    pub dev: u64,
    /// Inode number.
    pub ino: u64,
    /// Number of hard links.
    pub nlink: u64,
    /// Hidden by convention: the name starts with a dot.
    pub hidden: bool,
    /// Backup file by convention: the name ends with `~`. File managers
    /// hide these together with dot files.
    pub backup: bool,
    /// MIME type (`inode/directory` for directories, `inode/symlink` for
    /// broken links, otherwise the type of the file or link target).
    pub mime: String,
}

/// Options for building [`FileInfo`] values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InfoOptions {
    /// How far MIME detection may go.
    pub mime_mode: GuessMode,
    /// Resolve owner and group names.
    pub owner_names: bool,
}

impl Default for InfoOptions {
    fn default() -> Self {
        Self {
            mime_mode: GuessMode::NameOnly,
            owner_names: true,
        }
    }
}

fn time_from(secs: i64, nsec: i64) -> Option<SystemTime> {
    let nsec = u32::try_from(nsec).ok()?;
    if secs >= 0 {
        UNIX_EPOCH.checked_add(Duration::new(u64::try_from(secs).ok()?, nsec))
    } else {
        UNIX_EPOCH
            .checked_sub(Duration::from_secs(secs.unsigned_abs()))?
            .checked_add(Duration::from_nanos(u64::from(nsec)))
    }
}

impl FileInfo {
    /// Reads the metadata of `path` without following a final symlink.
    pub fn read(
        path: &Path,
        db: &MimeDb,
        owners: &OwnerCache,
        opts: InfoOptions,
    ) -> io::Result<Self> {
        let meta = fs::symlink_metadata(path)?;
        Ok(Self::from_metadata(path, &meta, db, owners, opts))
    }

    /// Builds the info from already known metadata (`lstat` result).
    pub fn from_metadata(
        path: &Path,
        meta: &Metadata,
        db: &MimeDb,
        owners: &OwnerCache,
        opts: InfoOptions,
    ) -> Self {
        let name = path
            .file_name()
            .map(|n| n.to_os_string())
            .unwrap_or_else(|| path.as_os_str().to_os_string());
        let bytes = name.as_bytes();
        let kind = FileKind::of(meta.file_type());
        let (symlink_target, target_kind, mime) = if kind == FileKind::Symlink {
            let target = fs::read_link(path).ok();
            match fs::metadata(path) {
                Ok(tm) => {
                    let tk = FileKind::of(tm.file_type());
                    // A link shows the type of what it points to, which is
                    // what opening it will act on.
                    let mime = db.guess_path(path, &tm, opts.mime_mode);
                    (target, Some(tk), mime)
                }
                Err(_) => (target, None, SYMLINK.to_owned()),
            }
        } else if kind == FileKind::Directory {
            (None, None, DIRECTORY.to_owned())
        } else {
            (None, None, db.guess_path(path, meta, opts.mime_mode))
        };
        let (owner, group) = if opts.owner_names {
            (owners.user(meta.uid()), owners.group(meta.gid()))
        } else {
            (None, None)
        };
        Self {
            display_name: name.to_string_lossy().into_owned(),
            hidden: bytes.first() == Some(&b'.'),
            backup: bytes.last() == Some(&b'~'),
            name,
            path: path.to_path_buf(),
            kind,
            target_kind,
            symlink_target,
            size: meta.len(),
            disk_usage: meta.blocks().saturating_mul(512),
            modified: time_from(meta.mtime(), meta.mtime_nsec()),
            accessed: time_from(meta.atime(), meta.atime_nsec()),
            changed: time_from(meta.ctime(), meta.ctime_nsec()),
            created: meta.created().ok(),
            mode: meta.mode() & 0o7777,
            uid: meta.uid(),
            gid: meta.gid(),
            owner,
            group,
            dev: meta.dev(),
            ino: meta.ino(),
            nlink: meta.nlink(),
            mime,
        }
    }

    /// True for directories and symlinks to directories: things that open
    /// as a folder.
    pub fn is_dir_like(&self) -> bool {
        self.kind == FileKind::Directory || self.target_kind == Some(FileKind::Directory)
    }

    /// `rwxr-xr-x`-style permission string, with `s`/`t` for special bits.
    pub fn permission_string(&self) -> String {
        permission_string(self.mode)
    }
}

/// Formats permission bits like `ls -l` does (without the type letter).
pub fn permission_string(mode: u32) -> String {
    let mut s = String::with_capacity(9);
    let bit = |m: u32, c: char| if mode & m != 0 { c } else { '-' };
    let special = |exec: bool, special: bool, lower: char, upper: char| match (exec, special) {
        (true, true) => lower,
        (false, true) => upper,
        (true, false) => 'x',
        (false, false) => '-',
    };
    s.push(bit(0o400, 'r'));
    s.push(bit(0o200, 'w'));
    s.push(special(mode & 0o100 != 0, mode & 0o4000 != 0, 's', 'S'));
    s.push(bit(0o040, 'r'));
    s.push(bit(0o020, 'w'));
    s.push(special(mode & 0o010 != 0, mode & 0o2000 != 0, 's', 'S'));
    s.push(bit(0o004, 'r'));
    s.push(bit(0o002, 'w'));
    s.push(special(mode & 0o001 != 0, mode & 0o1000 != 0, 't', 'T'));
    s
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn info_fields() {
        let tmp = tempfile::tempdir().unwrap();
        let db = MimeDb::default();
        let owners = OwnerCache::new();
        let f = tmp.path().join(".hidden~");
        fs::write(&f, b"hello").unwrap();
        fs::set_permissions(&f, fs::Permissions::from_mode(0o640)).unwrap();
        let i = FileInfo::read(&f, &db, &owners, InfoOptions::default()).unwrap();
        assert_eq!(i.kind, FileKind::File);
        assert_eq!(i.size, 5);
        assert!(i.hidden && i.backup);
        assert_eq!(i.mode, 0o640);
        assert_eq!(i.permission_string(), "rw-r-----");
        assert!(i.owner.is_some());
        assert!(i.modified.is_some());

        let link = tmp.path().join("link");
        std::os::unix::fs::symlink("dir", &link).unwrap();
        let i = FileInfo::read(&link, &db, &owners, InfoOptions::default()).unwrap();
        assert_eq!(i.kind, FileKind::Symlink);
        assert_eq!(i.target_kind, None);
        assert_eq!(i.mime, SYMLINK);
        assert_eq!(i.symlink_target.as_deref(), Some(Path::new("dir")));
        fs::create_dir(tmp.path().join("dir")).unwrap();
        let i = FileInfo::read(&link, &db, &owners, InfoOptions::default()).unwrap();
        assert_eq!(i.target_kind, Some(FileKind::Directory));
        assert_eq!(i.mime, DIRECTORY);
        assert!(i.is_dir_like());
    }

    #[test]
    fn special_bits() {
        assert_eq!(permission_string(0o4755), "rwsr-xr-x");
        assert_eq!(permission_string(0o2644), "rw-r-Sr--");
        assert_eq!(permission_string(0o1777), "rwxrwxrwt");
        assert_eq!(permission_string(0o1776), "rwxrwxrwT");
    }
}
