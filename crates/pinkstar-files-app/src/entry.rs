// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! One row of a folder, kept small: a folder of 100 000 files holds this
//! instead of the full [`FileInfo`].

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use pinkstar_files::listing::NaturalKey;
use pinkstar_files::sys::LocalDateTime;
use pinkstar_files::trash::TrashItem;
use pinkstar_files::{FileInfo, FileKind};

/// What a trashed entry remembers.
#[derive(Debug, Clone)]
pub struct TrashMeta {
    pub item: TrashItem,
    pub deleted: Option<LocalDateTime>,
}

#[derive(Debug, Clone)]
pub struct Entry {
    /// Name for display (invalid UTF-8 replaced).
    pub name: Box<str>,
    /// Name on disk when it is not valid UTF-8.
    pub raw: Option<Box<OsStr>>,
    pub key: NaturalKey,
    pub mime: Arc<str>,
    pub size: u64,
    pub modified: Option<SystemTime>,
    /// Permission bits.
    pub mode: u32,
    pub uid: u32,
    pub kind: FileKind,
    /// A folder or a link to one: opening it navigates.
    pub dir_like: bool,
    /// Dot files and backups (`name~`), hidden unless asked for.
    pub hidden: bool,
    /// A symbolic link (followed for everything but this flag).
    pub symlink: bool,
    /// A symbolic link whose target is missing.
    pub broken: bool,
    /// Full path, for entries that do not live in the listed folder
    /// (search results, the trash).
    pub path: Option<Box<Path>>,
    pub trash: Option<Box<TrashMeta>>,
}

/// Shares one allocation per MIME type over a whole folder.
#[derive(Debug, Default)]
pub struct Interner(HashMap<String, Arc<str>>);

impl Interner {
    pub fn get(&mut self, s: &str) -> Arc<str> {
        if let Some(a) = self.0.get(s) {
            return a.clone();
        }
        let a: Arc<str> = Arc::from(s);
        self.0.insert(s.to_owned(), a.clone());
        a
    }
}

impl Entry {
    /// A folder entry from its metadata; `keep_path` for entries outside
    /// the listed folder.
    pub fn from_info(info: FileInfo, interner: &mut Interner, keep_path: bool) -> Self {
        let raw = (info.name.to_str().is_none()).then(|| info.name.clone().into_boxed_os_str());
        let dir_like = info.is_dir_like();
        Self {
            key: NaturalKey::new(&info.display_name),
            name: info.display_name.into_boxed_str(),
            raw,
            mime: interner.get(&info.mime),
            size: info.size,
            modified: info.modified,
            mode: info.mode,
            uid: info.uid,
            kind: info.kind,
            dir_like,
            hidden: info.hidden || info.backup,
            symlink: info.kind == FileKind::Symlink,
            broken: info.kind == FileKind::Symlink && info.target_kind.is_none(),
            path: keep_path.then(|| info.path.into_boxed_path()),
            trash: None,
        }
    }

    /// A trash entry; `info` describes the file inside `files/`.
    pub fn from_trash(item: TrashItem, info: Option<FileInfo>, interner: &mut Interner) -> Self {
        let name = item.name();
        let path = item.file_path();
        let mime = info.as_ref().map_or(
            if item.is_dir {
                "inode/directory"
            } else {
                "application/octet-stream"
            },
            |i| i.mime.as_str(),
        );
        Self {
            key: NaturalKey::new(&name),
            raw: None,
            mime: interner.get(mime),
            size: item.size.or(info.as_ref().map(|i| i.size)).unwrap_or(0),
            modified: info.as_ref().and_then(|i| i.modified),
            mode: info.as_ref().map_or(0o644, |i| i.mode),
            uid: info.as_ref().map_or(0, |i| i.uid),
            kind: info.as_ref().map_or(FileKind::File, |i| i.kind),
            dir_like: item.is_dir,
            hidden: false,
            symlink: info.as_ref().is_some_and(|i| i.kind == FileKind::Symlink),
            broken: false,
            path: Some(path.into_boxed_path()),
            name: name.into_boxed_str(),
            trash: Some(Box::new(TrashMeta {
                deleted: item.deletion_date,
                item,
            })),
        }
    }

    /// The name as stored on disk.
    pub fn os_name(&self) -> &OsStr {
        match &self.raw {
            Some(r) => r,
            None => OsStr::new(&*self.name),
        }
    }

    pub fn os_name_owned(&self) -> OsString {
        self.os_name().to_os_string()
    }

    /// Where the entry lives, given the folder that lists it.
    pub fn path_in(&self, dir: &Path) -> PathBuf {
        match &self.path {
            Some(p) => p.to_path_buf(),
            None => dir.join(self.os_name()),
        }
    }

    /// The folder holding the entry, shown in search results.
    pub fn location(&self) -> Option<&Path> {
        self.path.as_deref().and_then(Path::parent)
    }

    pub fn is_executable(&self) -> bool {
        !self.dir_like && self.mode & 0o111 != 0
    }

    /// Byte length of the name, for quick checks without allocating.
    pub fn name_len(&self) -> usize {
        self.os_name().as_bytes().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinkstar_files::{InfoOptions, OwnerCache};
    use pinkstar_xdg::mime::MimeDb;

    #[test]
    fn keeps_what_rows_need() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let file = dir.path().join(".versteckt.txt");
        std::fs::write(&file, b"hallo").unwrap_or_else(|e| panic!("{e}"));
        std::os::unix::fs::symlink(dir.path().join("fehlt"), dir.path().join("kaputt"))
            .unwrap_or_else(|e| panic!("{e}"));
        let db = MimeDb::load_from_dirs(&[]);
        let owners = OwnerCache::new();
        let opts = InfoOptions::default();
        let mut interner = Interner::default();
        let info = FileInfo::read(&file, &db, &owners, opts).unwrap_or_else(|e| panic!("{e}"));
        let e = Entry::from_info(info, &mut interner, false);
        assert_eq!(&*e.name, ".versteckt.txt");
        assert!(e.hidden && !e.dir_like && !e.symlink);
        assert_eq!(e.size, 5);
        assert_eq!(e.path_in(dir.path()), file);
        let link = FileInfo::read(&dir.path().join("kaputt"), &db, &owners, opts)
            .unwrap_or_else(|e| panic!("{e}"));
        let l = Entry::from_info(link, &mut interner, true);
        assert!(l.symlink && l.broken);
        assert_eq!(l.location(), Some(dir.path()));
    }

    #[test]
    fn invalid_utf8_names_survive() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let raw = OsStr::from_bytes(b"caf\xe9");
        std::fs::write(dir.path().join(raw), b"").unwrap_or_else(|e| panic!("{e}"));
        let db = MimeDb::load_from_dirs(&[]);
        let info = FileInfo::read(
            &dir.path().join(raw),
            &db,
            &OwnerCache::new(),
            InfoOptions::default(),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let e = Entry::from_info(info, &mut Interner::default(), false);
        assert_eq!(e.os_name(), raw);
        assert_eq!(&*e.name, "caf\u{fffd}");
        assert_eq!(e.name_len(), 4);
    }

    #[test]
    fn interner_shares_types() {
        let mut i = Interner::default();
        let a = i.get("text/plain");
        let b = i.get("text/plain");
        assert!(Arc::ptr_eq(&a, &b));
    }
}
