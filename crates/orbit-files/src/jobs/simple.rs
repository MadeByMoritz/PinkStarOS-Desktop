// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Single-step operations: rename, new folder, new file, new link.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use rustix::fs::{renameat_with, RenameFlags, CWD};

fn validate_name(name: &OsStr) -> io::Result<()> {
    let b = name.as_bytes();
    if b.is_empty() || b == b"." || b == b".." || b.contains(&b'/') || b.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid file name",
        ));
    }
    Ok(())
}

/// Splits a file name into stem and extension for numbering. Hidden files
/// without another dot and folders keep the whole name as stem; `.tar.*`
/// counts as one extension so `a.tar.gz` becomes `a (2).tar.gz`.
fn split_ext(name: &[u8], is_dir: bool) -> (&[u8], &[u8]) {
    if is_dir {
        return (name, b"");
    }
    let search_from = usize::from(name.first() == Some(&b'.'));
    let Some(dot) = name[search_from..]
        .iter()
        .rposition(|b| *b == b'.')
        .map(|p| p + search_from)
    else {
        return (name, b"");
    };
    if dot == 0 || dot + 1 == name.len() {
        return (name, b"");
    }
    let stem = &name[..dot];
    if stem.ends_with(b".tar") && stem.len() > 4 {
        let d = stem.len() - 4;
        return (&name[..d], &name[d..]);
    }
    (stem, &name[dot..])
}

/// A free name in `dir` based on `name`: `name`, then `name (2)`,
/// `name (3)`, ... An existing ` (n)` suffix is continued rather than
/// stacked, so copying `a (2).txt` yields `a (3).txt`.
pub fn unique_name(dir: &Path, name: &OsStr, is_dir: bool) -> PathBuf {
    let first = dir.join(name);
    if fs::symlink_metadata(&first).is_err() {
        return first;
    }
    let (stem, ext) = split_ext(name.as_bytes(), is_dir);
    let (base, start) = match parse_counter(stem) {
        Some((base, n)) => (base, n + 1),
        None => (stem, 2),
    };
    let mut n = start;
    loop {
        let mut candidate = base.to_vec();
        candidate.extend_from_slice(format!(" ({n})").as_bytes());
        candidate.extend_from_slice(ext);
        let path = dir.join(OsString::from_vec(candidate));
        if fs::symlink_metadata(&path).is_err() {
            return path;
        }
        n += 1;
    }
}

fn parse_counter(stem: &[u8]) -> Option<(&[u8], u64)> {
    let inner = stem.strip_suffix(b")")?;
    let open = inner.iter().rposition(|b| *b == b'(')?;
    let digits = &inner[open + 1..];
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) || open == 0 {
        return None;
    }
    let base = inner[..open].strip_suffix(b" ")?;
    let n: u64 = std::str::from_utf8(digits).ok()?.parse().ok()?;
    Some((base, n))
}

/// Renames a file within its folder. Fails with `AlreadyExists` instead of
/// replacing another file. A change of letter case only works on file
/// systems that ignore case, where source and target are the same file.
pub fn rename(path: &Path, new_name: &OsStr) -> io::Result<PathBuf> {
    validate_name(new_name)?;
    let parent = path.parent().unwrap_or(Path::new("/"));
    let target = parent.join(new_name);
    if target == path {
        return Ok(target);
    }
    if let (Ok(a), Ok(b)) = (fs::symlink_metadata(path), fs::symlink_metadata(&target)) {
        if a.dev() == b.dev() && a.ino() == b.ino() {
            fs::rename(path, &target)?;
            return Ok(target);
        }
    }
    match renameat_with(CWD, path, CWD, &target, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(target),
        // Some file systems (older FUSE, NFS) do not know the flag; fall
        // back to check-then-rename, which has a tiny race but works.
        Err(e) if e == rustix::io::Errno::INVAL || e == rustix::io::Errno::NOSYS => {
            if fs::symlink_metadata(&target).is_ok() {
                return Err(io::Error::from(io::ErrorKind::AlreadyExists));
            }
            fs::rename(path, &target)?;
            Ok(target)
        }
        Err(e) => Err(e.into()),
    }
}

/// Creates a new folder. Fails if the name is taken.
pub fn create_dir(parent: &Path, name: &OsStr) -> io::Result<PathBuf> {
    validate_name(name)?;
    let p = parent.join(name);
    fs::create_dir(&p)?;
    Ok(p)
}

/// Creates a new empty file. Fails if the name is taken.
pub fn create_file(parent: &Path, name: &OsStr) -> io::Result<PathBuf> {
    validate_name(name)?;
    let p = parent.join(name);
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&p)?;
    Ok(p)
}

/// Creates a symbolic link at `link` pointing to `target` (stored as given,
/// relative targets stay relative).
pub fn create_symlink(target: &Path, link: &Path) -> io::Result<PathBuf> {
    if let Some(name) = link.file_name() {
        validate_name(name)?;
    }
    std::os::unix::fs::symlink(target, link)?;
    Ok(link.to_path_buf())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn numbering() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        let n = |name: &str, dir: bool| {
            unique_name(d, OsStr::new(name), dir)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        };
        assert_eq!(n("a.txt", false), "a.txt");
        fs::write(d.join("a.txt"), b"").unwrap();
        assert_eq!(n("a.txt", false), "a (2).txt");
        fs::write(d.join("a (2).txt"), b"").unwrap();
        assert_eq!(n("a.txt", false), "a (3).txt");
        assert_eq!(n("a (2).txt", false), "a (3).txt");
        fs::write(d.join("x.tar.gz"), b"").unwrap();
        assert_eq!(n("x.tar.gz", false), "x (2).tar.gz");
        fs::write(d.join(".bashrc"), b"").unwrap();
        assert_eq!(n(".bashrc", false), ".bashrc (2)");
        fs::create_dir(d.join("v1.0")).unwrap();
        assert_eq!(n("v1.0", true), "v1.0 (2)");
        fs::write(d.join("(1)"), b"").unwrap();
        assert_eq!(n("(1)", false), "(1) (2)");
    }

    #[test]
    fn rename_and_create() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path();
        let f = create_file(d, OsStr::new("one")).unwrap();
        assert_eq!(
            create_file(d, OsStr::new("one")).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        create_file(d, OsStr::new("two")).unwrap();
        assert_eq!(
            rename(&f, OsStr::new("two")).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        let r = rename(&f, OsStr::new("three")).unwrap();
        assert!(r.exists() && !f.exists());
        assert!(rename(&r, OsStr::new("a/b")).is_err());
        assert!(rename(&r, OsStr::new("..")).is_err());
        let dir = create_dir(d, OsStr::new("dir")).unwrap();
        assert!(dir.is_dir());
        assert!(create_dir(d, OsStr::new("dir")).is_err());
        let l = create_symlink(Path::new("three"), &d.join("ln")).unwrap();
        assert_eq!(fs::read_link(l).unwrap(), Path::new("three"));
    }
}
