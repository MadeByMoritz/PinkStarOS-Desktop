// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The freedesktop.org Trash specification 1.0.
//!
//! Files on the home file system go to `$XDG_DATA_HOME/Trash`. Files on
//! other file systems go to a trash directory at the top of that file
//! system, so trashing never copies data between disks: `$topdir/.Trash/$uid`
//! if an administrator prepared a safe `.Trash` (a real directory with the
//! sticky bit), otherwise `$topdir/.Trash-$uid`.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};

use pinkstar_xdg::basedir::BaseDirs;
use pinkstar_xdg::keyfile::KeyFile;
use pinkstar_xdg::uri::{encode_path_bytes, percent_decode};

use crate::cancel::CancelToken;
use crate::jobs::{self, remove_tree, JobHandler, Resolution};
use crate::sys::{self, LocalDateTime};

/// Error while trashing.
#[derive(Debug)]
pub enum TrashError {
    /// An I/O error.
    Io(io::Error),
    /// No usable trash directory exists for the file's file system (for
    /// example a read-only medium). The caller may offer to delete the file
    /// permanently instead.
    NoTrashDir(PathBuf),
    /// The trash directory itself or a file inside it cannot be trashed.
    InsideTrash,
}

impl fmt::Display for TrashError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TrashError::Io(e) => write!(f, "{e}"),
            TrashError::NoTrashDir(p) => write!(f, "no trash available for {}", p.display()),
            TrashError::InsideTrash => write!(f, "the file is already in the trash"),
        }
    }
}

impl std::error::Error for TrashError {}

impl From<io::Error> for TrashError {
    fn from(e: io::Error) -> Self {
        TrashError::Io(e)
    }
}

/// A trash directory (with `files/` and `info/` below it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashDir {
    /// The directory containing `files` and `info`.
    pub path: PathBuf,
    /// For trash directories on other file systems: the top directory that
    /// relative `Path=` values refer to. `None` for the home trash.
    pub topdir: Option<PathBuf>,
}

impl TrashDir {
    fn files(&self) -> PathBuf {
        self.path.join("files")
    }

    fn info(&self) -> PathBuf {
        self.path.join("info")
    }

    fn ensure(&self) -> io::Result<()> {
        let mut b = fs::DirBuilder::new();
        b.recursive(true).mode(0o700);
        b.create(self.files())?;
        b.create(self.info())
    }
}

/// One item in the trash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashItem {
    /// The trash directory holding it.
    pub trash: TrashDir,
    /// Name inside `files/` (also the base name of the `.trashinfo`).
    pub id: OsString,
    /// Where the file was before.
    pub original_path: PathBuf,
    /// When it was trashed (local time), if the info file says so.
    pub deletion_date: Option<LocalDateTime>,
    /// True for folders.
    pub is_dir: bool,
    /// Size in bytes: the file size, or for folders the cached size from
    /// `directorysizes` when it is up to date.
    pub size: Option<u64>,
}

impl TrashItem {
    /// Path of the trashed file inside `files/`.
    pub fn file_path(&self) -> PathBuf {
        self.trash.files().join(&self.id)
    }

    /// Path of the `.trashinfo` file.
    pub fn info_path(&self) -> PathBuf {
        info_path_for(&self.trash, &self.id)
    }

    /// Display name: the original base name.
    pub fn name(&self) -> String {
        self.original_path
            .file_name()
            .unwrap_or(&self.id)
            .to_string_lossy()
            .into_owned()
    }
}

/// An entry that does not follow the spec: an info file that cannot be
/// parsed, or a file without an info file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokenItem {
    /// The trash directory.
    pub trash: TrashDir,
    /// Name in `files/` or `info/` (without `.trashinfo`).
    pub id: OsString,
    /// Why it is broken.
    pub reason: &'static str,
}

/// Result of listing all trash directories.
#[derive(Debug, Default, Clone)]
pub struct TrashListing {
    /// Valid items.
    pub items: Vec<TrashItem>,
    /// Broken entries; they still count when emptying the trash.
    pub broken: Vec<BrokenItem>,
}

fn info_path_for(trash: &TrashDir, id: &OsStr) -> PathBuf {
    let mut n = id.to_os_string();
    n.push(".trashinfo");
    trash.info().join(n)
}

/// Access to all trash directories of the user.
#[derive(Debug, Clone)]
pub struct Trash {
    home: TrashDir,
    uid: u32,
    topdirs: Option<Vec<PathBuf>>,
}

impl Trash {
    /// The trash of the current user.
    pub fn new(base: &BaseDirs) -> Self {
        Self::with_home(base.data_home.join("Trash"))
    }

    /// A trash with an explicit home trash directory (tests, sandboxes).
    pub fn with_home(home_trash: PathBuf) -> Self {
        Self {
            home: TrashDir {
                path: home_trash,
                topdir: None,
            },
            uid: sys::uid(),
            topdirs: None,
        }
    }

    /// Restricts the file system top directories considered for listing
    /// and emptying (instead of all mount points).
    pub fn with_topdirs(mut self, topdirs: Vec<PathBuf>) -> Self {
        self.topdirs = Some(topdirs);
        self
    }

    /// The home trash directory.
    pub fn home(&self) -> &TrashDir {
        &self.home
    }

    /// All existing trash directories: home first, then those at the top of
    /// mounted file systems.
    pub fn trash_dirs(&self) -> Vec<TrashDir> {
        let mut out = vec![self.home.clone()];
        let tops = match &self.topdirs {
            Some(t) => t.clone(),
            None => mount_points(),
        };
        for top in tops {
            for cand in [
                top.join(".Trash").join(self.uid.to_string()),
                top.join(format!(".Trash-{}", self.uid)),
            ] {
                let is_safe_dir =
                    fs::symlink_metadata(&cand).is_ok_and(|m| m.is_dir() && m.uid() == self.uid);
                if is_safe_dir && !out.iter().any(|t| t.path == cand) {
                    out.push(TrashDir {
                        path: cand,
                        topdir: Some(top.clone()),
                    });
                }
            }
        }
        out
    }

    /// Directories to watch for changes of the trash content.
    pub fn watch_paths(&self) -> Vec<PathBuf> {
        self.trash_dirs()
            .into_iter()
            .map(|t| t.info())
            .filter(|p| p.is_dir())
            .collect()
    }

    /// Chooses the trash directory for a file, creating it if needed.
    pub fn trash_dir_for(&self, path: &Path) -> Result<TrashDir, TrashError> {
        let meta = fs::symlink_metadata(path)?;
        fs::create_dir_all(&self.home.path)?;
        let home_dev = fs::metadata(&self.home.path)?.dev();
        if meta.dev() == home_dev {
            self.home.ensure()?;
            return Ok(self.home.clone());
        }
        let top = find_topdir(path, meta.dev())?;
        self.topdir_trash(&top)
    }

    /// The trash directory at a file system top directory, with the
    /// security checks of the spec.
    pub fn topdir_trash(&self, top: &Path) -> Result<TrashDir, TrashError> {
        let admin = top.join(".Trash");
        // (1) An administrator-created .Trash must be a real directory with
        // the sticky bit; anything else could be a trap set by another user
        // (a symlink into their directory) and must not be used.
        if let Ok(m) = fs::symlink_metadata(&admin) {
            if m.is_dir() && m.mode() & 0o1000 != 0 {
                let dir = TrashDir {
                    path: admin.join(self.uid.to_string()),
                    topdir: Some(top.to_path_buf()),
                };
                if self.usable(&dir) {
                    return Ok(dir);
                }
            }
        }
        // (2) The per-user directory, created on demand.
        let dir = TrashDir {
            path: top.join(format!(".Trash-{}", self.uid)),
            topdir: Some(top.to_path_buf()),
        };
        if self.usable(&dir) {
            return Ok(dir);
        }
        Err(TrashError::NoTrashDir(top.to_path_buf()))
    }

    fn usable(&self, dir: &TrashDir) -> bool {
        match fs::symlink_metadata(&dir.path) {
            Ok(m) => m.is_dir() && m.uid() == self.uid && dir.ensure().is_ok(),
            Err(_) => {
                fs::DirBuilder::new().mode(0o700).create(&dir.path).is_ok() && dir.ensure().is_ok()
            }
        }
    }

    /// Moves a file or folder into the matching trash directory.
    pub fn trash(&self, path: &Path) -> Result<TrashItem, TrashError> {
        let dir = self.trash_dir_for(path)?;
        self.trash_into(path, &dir)
    }

    /// Moves a file into a given trash directory, which must be on the same
    /// file system.
    pub fn trash_into(&self, path: &Path, dir: &TrashDir) -> Result<TrashItem, TrashError> {
        let abs = absolute(path)?;
        if abs.starts_with(&dir.path) || abs.starts_with(&self.home.path) {
            return Err(TrashError::InsideTrash);
        }
        let meta = fs::symlink_metadata(&abs)?;
        dir.ensure()?;
        let name = abs
            .file_name()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no file name"))?
            .to_os_string();
        let stored_path = match &dir.topdir {
            Some(top) => abs
                .strip_prefix(top)
                .map(Path::to_path_buf)
                .unwrap_or(abs.clone()),
            None => abs.clone(),
        };
        let date = LocalDateTime::now();
        let body = format!(
            "[Trash Info]\nPath={}\nDeletionDate={}\n",
            encode_path_bytes(stored_path.as_os_str().as_bytes()),
            date.map(|d| d.to_string()).unwrap_or_default()
        );
        // The info file is created with O_EXCL first: that atomically
        // reserves the name against other programs trashing at the same
        // time, as the spec requires.
        let (id, info_path) = reserve_info(dir, &name, body.as_bytes())?;
        let target = dir.files().join(&id);
        if let Err(e) = fs::rename(&abs, &target) {
            let _ = fs::remove_file(&info_path);
            return Err(e.into());
        }
        let mut size = Some(meta.len());
        if meta.is_dir() {
            let used = disk_usage(&target);
            size = Some(used);
            let mtime = fs::metadata(&info_path).map(|m| m.mtime()).unwrap_or(0);
            let _ = update_dirsizes(dir, |map| {
                map.insert(id.clone(), (used, mtime));
            });
        }
        Ok(TrashItem {
            trash: dir.clone(),
            id,
            original_path: abs,
            deletion_date: date,
            is_dir: meta.is_dir(),
            size,
        })
    }

    /// Lists all items of all trash directories.
    pub fn list(&self) -> TrashListing {
        let mut out = TrashListing::default();
        for dir in self.trash_dirs() {
            list_dir(&dir, &mut out);
        }
        out
    }

    /// True if no trash directory holds anything (for the trash icon).
    pub fn is_empty(&self) -> bool {
        self.trash_dirs().iter().all(|d| {
            fs::read_dir(d.files()).map_or(true, |mut rd| rd.next().is_none())
                && fs::read_dir(d.info()).map_or(true, |mut rd| rd.next().is_none())
        })
    }

    /// Restores an item to its original location. A missing parent folder
    /// is recreated. If something exists at the original path, `on_conflict`
    /// decides: `Overwrite` replaces it, `KeepBoth` restores under a new
    /// name, `Skip`/`Cancel` leave everything as it is.
    pub fn restore(
        &self,
        item: &TrashItem,
        on_conflict: impl FnOnce(&Path) -> Resolution,
    ) -> Result<Option<PathBuf>, TrashError> {
        let src = item.file_path();
        fs::symlink_metadata(&src)?;
        let mut dst = item.original_path.clone();
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        if fs::symlink_metadata(&dst).is_ok() {
            match on_conflict(&dst) {
                Resolution::Overwrite => {
                    remove_tree(&dst)?;
                }
                Resolution::KeepBoth => {
                    let parent = dst.parent().unwrap_or(Path::new("/")).to_path_buf();
                    let name = dst.file_name().unwrap_or_default().to_os_string();
                    dst = jobs::unique_name(&parent, &name, item.is_dir);
                }
                Resolution::Skip | Resolution::Cancel => return Ok(None),
            }
        }
        // Usually a rename; across file systems (restoring a home-trash item
        // whose original folder is now a mount point) a copy and delete.
        struct Fail;
        impl JobHandler for Fail {
            fn error(&mut self, _e: &jobs::JobError) -> jobs::ErrorAnswer {
                jobs::ErrorAnswer::Abort
            }
        }
        let report = jobs::move_as(&src, &dst, &CancelToken::new(), &mut Fail);
        if let Some(e) = report.errors.into_iter().next() {
            return Err(TrashError::Io(e.error));
        }
        self.forget(item)?;
        Ok(Some(dst))
    }

    /// Deletes an item permanently.
    pub fn purge(&self, item: &TrashItem) -> io::Result<()> {
        match remove_tree(&item.file_path()) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        self.forget(item)
    }

    /// Removes the info file and the directorysizes entry of an item whose
    /// file is gone.
    fn forget(&self, item: &TrashItem) -> io::Result<()> {
        match fs::remove_file(item.info_path()) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        if item.is_dir {
            update_dirsizes(&item.trash, |m| {
                m.remove(&item.id);
            })?;
        }
        Ok(())
    }

    /// Deletes a broken entry (both its file and info file, if any).
    pub fn purge_broken(&self, b: &BrokenItem) -> io::Result<()> {
        let f = b.trash.files().join(&b.id);
        if fs::symlink_metadata(&f).is_ok() {
            remove_tree(&f)?;
        }
        let i = info_path_for(&b.trash, &b.id);
        if fs::symlink_metadata(&i).is_ok() {
            fs::remove_file(i)?;
        }
        Ok(())
    }

    /// Empties all trash directories. Cancellable between items; returns
    /// the first error after trying everything.
    pub fn empty(&self, cancel: &CancelToken) -> io::Result<()> {
        let mut first_err = None;
        for dir in self.trash_dirs() {
            for sub in [dir.files(), dir.info()] {
                let Ok(rd) = fs::read_dir(&sub) else {
                    continue;
                };
                for e in rd.flatten() {
                    if cancel.is_cancelled() {
                        return Ok(());
                    }
                    if let Err(err) = remove_tree(&e.path()) {
                        first_err.get_or_insert(err);
                    }
                }
            }
            let ds = dir.path.join("directorysizes");
            if ds.exists() {
                if let Err(err) = fs::remove_file(ds) {
                    first_err.get_or_insert(err);
                }
            }
        }
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

fn absolute(p: &Path) -> io::Result<PathBuf> {
    let p = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir()?.join(p)
    };
    // Normalize "." and ".." lexically: the file itself must not be
    // resolved, it may be a symlink that is to be trashed as such.
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    Ok(out)
}

/// The mount point of `dev` above `path`: the highest ancestor on the same
/// device.
fn find_topdir(path: &Path, dev: u64) -> io::Result<PathBuf> {
    let abs = absolute(path)?;
    let mut top = abs.parent().unwrap_or(Path::new("/")).to_path_buf();
    while let Some(parent) = top.parent() {
        match fs::metadata(parent) {
            Ok(m) if m.dev() == dev => top = parent.to_path_buf(),
            _ => break,
        }
    }
    Ok(top)
}

/// Mount points from `/proc/self/mountinfo` (the kernel's interface,
/// documented in proc(5)); octal escapes like `\040` are decoded.
pub fn mount_points() -> Vec<PathBuf> {
    let Ok(text) = fs::read("/proc/self/mountinfo") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in text.split(|b| *b == b'\n') {
        let Some(field) = line.split(|b| *b == b' ').nth(4) else {
            continue;
        };
        let mut bytes = Vec::with_capacity(field.len());
        let mut i = 0;
        while i < field.len() {
            if field[i] == b'\\' && i + 4 <= field.len() {
                let oct = &field[i + 1..i + 4];
                if let Some(v) = std::str::from_utf8(oct)
                    .ok()
                    .and_then(|s| u8::from_str_radix(s, 8).ok())
                {
                    bytes.push(v);
                    i += 4;
                    continue;
                }
            }
            bytes.push(field[i]);
            i += 1;
        }
        let p = PathBuf::from(OsString::from_vec(bytes));
        if p.is_absolute() && !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

fn reserve_info(dir: &TrashDir, name: &OsStr, body: &[u8]) -> io::Result<(OsString, PathBuf)> {
    let files = dir.files();
    for n in 1u32..10_000 {
        let id = if n == 1 {
            name.to_os_string()
        } else {
            // Keep the extension so the trash view can still show a type.
            let path = Path::new(name);
            let mut s = path.file_stem().unwrap_or(name).to_os_string();
            s.push(format!(".{n}"));
            if let Some(ext) = path.extension() {
                s.push(".");
                s.push(ext);
            }
            s
        };
        let info = info_path_for(dir, &id);
        if fs::symlink_metadata(files.join(&id)).is_ok() {
            continue;
        }
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&info)
        {
            Ok(mut f) => {
                if let Err(e) = f.write_all(body) {
                    let _ = fs::remove_file(&info);
                    return Err(e);
                }
                return Ok((id, info));
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "no free name in trash",
    ))
}

/// Parses a `.trashinfo` file. Returns the decoded path (absolute, with
/// relative paths resolved against `topdir`) and the deletion date.
pub fn parse_trashinfo(
    data: &[u8],
    topdir: Option<&Path>,
) -> Option<(PathBuf, Option<LocalDateTime>)> {
    let kf = KeyFile::parse_bytes(data).ok()?;
    let g = kf.group("Trash Info")?;
    let raw = g.raw("Path")?;
    let bytes = percent_decode(raw.trim())?;
    if bytes.is_empty() || bytes.contains(&0) {
        return None;
    }
    let p = PathBuf::from(OsString::from_vec(bytes));
    let path = if p.is_absolute() {
        p
    } else {
        // A relative path must stay inside the top directory.
        if p.components().any(|c| matches!(c, Component::ParentDir)) {
            return None;
        }
        topdir?.join(p)
    };
    let date = g.raw("DeletionDate").and_then(LocalDateTime::parse);
    Some((path, date))
}

fn list_dir(dir: &TrashDir, out: &mut TrashListing) {
    let sizes = read_dirsizes(dir);
    let mut with_info: std::collections::HashSet<OsString> = std::collections::HashSet::new();
    if let Ok(rd) = fs::read_dir(dir.info()) {
        for e in rd.flatten() {
            let fname = e.file_name();
            let Some(id) = fname
                .as_bytes()
                .strip_suffix(b".trashinfo")
                .map(|b| OsStr::from_bytes(b).to_os_string())
            else {
                continue;
            };
            with_info.insert(id.clone());
            let file = dir.files().join(&id);
            let Ok(fmeta) = fs::symlink_metadata(&file) else {
                out.broken.push(BrokenItem {
                    trash: dir.clone(),
                    id,
                    reason: "info file without trashed file",
                });
                continue;
            };
            let parsed = fs::read(e.path())
                .ok()
                .and_then(|d| parse_trashinfo(&d, dir.topdir.as_deref()));
            let Some((original_path, deletion_date)) = parsed else {
                out.broken.push(BrokenItem {
                    trash: dir.clone(),
                    id,
                    reason: "invalid info file",
                });
                continue;
            };
            let size = if fmeta.is_dir() {
                let info_mtime = e.metadata().map(|m| m.mtime()).unwrap_or(-1);
                sizes
                    .get(&id)
                    .filter(|(_, mtime)| *mtime == info_mtime)
                    .map(|(s, _)| *s)
            } else {
                Some(fmeta.len())
            };
            out.items.push(TrashItem {
                trash: dir.clone(),
                id,
                original_path,
                deletion_date,
                is_dir: fmeta.is_dir(),
                size,
            });
        }
    }
    if let Ok(rd) = fs::read_dir(dir.files()) {
        for e in rd.flatten() {
            if !with_info.contains(&e.file_name()) {
                out.broken.push(BrokenItem {
                    trash: dir.clone(),
                    id: e.file_name(),
                    reason: "trashed file without info file",
                });
            }
        }
    }
}

type DirSizes = HashMap<OsString, (u64, i64)>;

fn read_dirsizes(dir: &TrashDir) -> DirSizes {
    let mut map = HashMap::new();
    let Ok(data) = fs::read(dir.path.join("directorysizes")) else {
        return map;
    };
    for line in data.split(|b| *b == b'\n') {
        let mut parts = line.splitn(3, |b| *b == b' ');
        let (Some(size), Some(mtime), Some(name)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let size = std::str::from_utf8(size)
            .ok()
            .and_then(|s| s.parse::<u64>().ok());
        let mtime = std::str::from_utf8(mtime)
            .ok()
            .and_then(|s| s.parse::<i64>().ok());
        let name = std::str::from_utf8(name).ok().and_then(percent_decode);
        if let (Some(s), Some(m), Some(n)) = (size, mtime, name) {
            map.insert(OsString::from_vec(n), (s, m));
        }
    }
    map
}

/// Rewrites `directorysizes` atomically (temporary file plus rename), as
/// the spec requires, dropping entries whose folder is gone.
fn update_dirsizes(dir: &TrashDir, f: impl FnOnce(&mut DirSizes)) -> io::Result<()> {
    let mut map = read_dirsizes(dir);
    f(&mut map);
    map.retain(|id, _| fs::symlink_metadata(dir.files().join(id)).is_ok());
    let mut entries: Vec<_> = map.into_iter().collect();
    entries.sort();
    let mut text = Vec::new();
    for (id, (size, mtime)) in entries {
        text.extend(format!("{size} {mtime} {}\n", encode_path_bytes(id.as_bytes())).bytes());
    }
    let path = dir.path.join("directorysizes");
    let tmp = dir
        .path
        .join(format!(".directorysizes.{}.tmp", std::process::id()));
    fs::write(&tmp, &text)?;
    fs::rename(&tmp, &path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// Disk usage of a tree in bytes (allocated blocks, like `du -B1`), which
/// is what `directorysizes` records.
fn disk_usage(path: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(p) = stack.pop() {
        let Ok(m) = fs::symlink_metadata(&p) else {
            continue;
        };
        total += m.blocks() * 512;
        if m.is_dir() {
            if let Ok(rd) = fs::read_dir(&p) {
                stack.extend(rd.flatten().map(|e| e.path()));
            }
        }
    }
    total
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn setup() -> (tempfile::TempDir, Trash) {
        let tmp = tempfile::tempdir().unwrap();
        let trash = Trash::with_home(tmp.path().join("data/Trash"))
            .with_topdirs(vec![tmp.path().join("mnt")]);
        (tmp, trash)
    }

    #[test]
    fn trash_list_restore_home() {
        let (tmp, trash) = setup();
        let f = tmp.path().join("docs/a file %.txt");
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(&f, b"content").unwrap();
        let item = trash.trash(&f).unwrap();
        assert!(!f.exists());
        assert_eq!(item.id, OsString::from("a file %.txt"));
        let info = fs::read_to_string(item.info_path()).unwrap();
        assert!(info.starts_with("[Trash Info]\nPath="));
        assert!(info.contains("a%20file%20%25.txt\n"), "{info}");
        assert!(info.contains("DeletionDate=20"));
        assert!(!trash.is_empty());

        // Same name again gets a numbered id with the extension kept.
        fs::write(&f, b"second").unwrap();
        let item2 = trash.trash(&f).unwrap();
        assert_eq!(item2.id, OsString::from("a file %.2.txt"));

        let listing = trash.list();
        assert_eq!(listing.items.len(), 2);
        assert!(listing.broken.is_empty());
        assert!(listing.items.iter().all(|i| i.original_path == f));
        assert!(listing.items.iter().all(|i| i.deletion_date.is_some()));

        // Restore with the original path missing its folder.
        fs::remove_dir(f.parent().unwrap()).unwrap();
        let restored = trash.restore(&item, |_| Resolution::Skip).unwrap();
        assert_eq!(restored.as_deref(), Some(f.as_path()));
        assert_eq!(fs::read(&f).unwrap(), b"content");
        // Conflict: skip, then keep both.
        assert_eq!(trash.restore(&item2, |_| Resolution::Skip).unwrap(), None);
        let kept = trash
            .restore(&item2, |_| Resolution::KeepBoth)
            .unwrap()
            .unwrap();
        assert_eq!(kept.file_name().unwrap(), "a file % (2).txt");
        assert_eq!(fs::read(kept).unwrap(), b"second");
        assert!(trash.is_empty());
    }

    #[test]
    fn directories_and_directorysizes() {
        let (tmp, trash) = setup();
        let d = tmp.path().join("folder");
        fs::create_dir_all(d.join("sub")).unwrap();
        fs::write(d.join("sub/x"), vec![1u8; 10_000]).unwrap();
        let item = trash.trash(&d).unwrap();
        assert!(item.is_dir);
        let ds = fs::read_to_string(trash.home().path.join("directorysizes")).unwrap();
        assert!(ds.ends_with(" folder\n"), "{ds}");
        let listed = trash.list();
        assert_eq!(listed.items[0].size, item.size);
        assert!(item.size.unwrap() >= 10_000);
        trash.purge(&listed.items[0]).unwrap();
        assert!(trash.is_empty());
        let ds = fs::read_to_string(trash.home().path.join("directorysizes")).unwrap();
        assert!(ds.is_empty());
    }

    #[test]
    fn broken_entries_and_empty() {
        let (tmp, trash) = setup();
        let f = tmp.path().join("ok.txt");
        fs::write(&f, b"1").unwrap();
        trash.trash(&f).unwrap();
        let home = trash.home().clone();
        fs::write(
            home.info().join("garbage.trashinfo"),
            b"\xff\xfe not a key file",
        )
        .unwrap();
        fs::write(home.files().join("garbage"), b"x").unwrap();
        fs::write(
            home.info().join("nopath.trashinfo"),
            b"[Trash Info]\nDeletionDate=2020-01-01T00:00:00\n",
        )
        .unwrap();
        fs::write(home.files().join("nopath"), b"x").unwrap();
        fs::write(
            home.info().join("orphan-info.trashinfo"),
            b"[Trash Info]\nPath=/x\n",
        )
        .unwrap();
        fs::write(home.files().join("orphan-file"), b"x").unwrap();
        fs::write(
            home.info().join("baddate.trashinfo"),
            b"[Trash Info]\nPath=/tmp/baddate\nDeletionDate=yesterday\n",
        )
        .unwrap();
        fs::write(home.files().join("baddate"), b"x").unwrap();
        let l = trash.list();
        assert_eq!(l.items.len(), 2, "{:?}", l.items);
        assert!(l
            .items
            .iter()
            .any(|i| i.id == "baddate" && i.deletion_date.is_none()));
        let reasons: Vec<_> = l.broken.iter().map(|b| b.reason).collect();
        assert_eq!(l.broken.len(), 4, "{reasons:?}");
        let b = l.broken.iter().find(|b| b.id == "garbage").unwrap();
        trash.purge_broken(b).unwrap();
        assert_eq!(trash.list().broken.len(), 3);
        trash.empty(&CancelToken::new()).unwrap();
        assert!(trash.is_empty());
    }

    #[test]
    fn trashinfo_parsing() {
        let top = Path::new("/media/usb");
        let (p, d) = parse_trashinfo(
            b"[Trash Info]\nPath=foo/bar%20baz\nDeletionDate=2004-08-31T22:32:08\n",
            Some(top),
        )
        .unwrap();
        assert_eq!(p, Path::new("/media/usb/foo/bar baz"));
        assert_eq!(d.unwrap().to_string(), "2004-08-31T22:32:08");
        assert!(parse_trashinfo(b"[Trash Info]\nPath=../etc/passwd\n", Some(top)).is_none());
        assert!(parse_trashinfo(b"[Trash Info]\nPath=rel\n", None).is_none());
        assert!(parse_trashinfo(b"[Other]\nPath=/x\n", None).is_none());
        assert!(parse_trashinfo(b"[Trash Info]\nPath=/bad%zz\n", None).is_none());
    }

    #[test]
    fn topdir_rules() {
        let (tmp, trash) = setup();
        let top = tmp.path().join("mnt");
        fs::create_dir_all(&top).unwrap();
        let uid = sys::uid();
        // No .Trash: falls back to .Trash-$uid.
        let d = trash.topdir_trash(&top).unwrap();
        assert_eq!(d.path, top.join(format!(".Trash-{uid}")));
        fs::remove_dir_all(&d.path).unwrap();
        // .Trash without sticky bit must be ignored.
        fs::create_dir(top.join(".Trash")).unwrap();
        fs::set_permissions(top.join(".Trash"), fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(
            trash.topdir_trash(&top).unwrap().path,
            top.join(format!(".Trash-{uid}"))
        );
        // With sticky bit it is used.
        fs::set_permissions(top.join(".Trash"), fs::Permissions::from_mode(0o1777)).unwrap();
        let d = trash.topdir_trash(&top).unwrap();
        assert_eq!(d.path, top.join(".Trash").join(uid.to_string()));
        // A symlinked .Trash is never trusted.
        fs::remove_dir_all(top.join(".Trash")).unwrap();
        fs::create_dir(tmp.path().join("elsewhere")).unwrap();
        fs::set_permissions(
            tmp.path().join("elsewhere"),
            fs::Permissions::from_mode(0o1777),
        )
        .unwrap();
        std::os::unix::fs::symlink(tmp.path().join("elsewhere"), top.join(".Trash")).unwrap();
        assert_eq!(
            trash.topdir_trash(&top).unwrap().path,
            top.join(format!(".Trash-{uid}"))
        );
        // A .Trash-$uid that is a symlink is refused as well.
        fs::remove_dir_all(top.join(format!(".Trash-{uid}"))).unwrap();
        std::os::unix::fs::symlink(
            tmp.path().join("elsewhere"),
            top.join(format!(".Trash-{uid}")),
        )
        .unwrap();
        assert!(matches!(
            trash.topdir_trash(&top),
            Err(TrashError::NoTrashDir(_))
        ));
    }

    #[test]
    fn topdir_trash_uses_relative_paths() {
        let (tmp, trash) = setup();
        let top = tmp.path().join("mnt");
        fs::create_dir_all(top.join("photos")).unwrap();
        let f = top.join("photos/pic.png");
        fs::write(&f, b"png").unwrap();
        let dir = trash.topdir_trash(&top).unwrap();
        let item = trash.trash_into(&f, &dir).unwrap();
        let info = fs::read_to_string(item.info_path()).unwrap();
        assert!(info.contains("\nPath=photos/pic.png\n"), "{info}");
        let listed = trash.list();
        assert_eq!(listed.items.len(), 1);
        assert_eq!(listed.items[0].original_path, f);
        assert!(matches!(
            trash.trash_into(&item.file_path(), &dir),
            Err(TrashError::InsideTrash)
        ));
        trash
            .restore(&listed.items[0], |_| Resolution::Overwrite)
            .unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"png");
    }

    #[test]
    fn mountinfo_is_readable() {
        // On Linux at least the root file system is listed.
        if Path::new("/proc/self/mountinfo").exists() {
            assert!(mount_points().contains(&PathBuf::from("/")));
        }
    }
}
