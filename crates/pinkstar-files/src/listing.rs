// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Directory listings: incremental reading, sorting and filtering.

use std::cmp::Ordering;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use pinkstar_xdg::mime::glob::{glob_match, has_wildcards};
use pinkstar_xdg::mime::MimeDb;

use crate::info::{FileInfo, FileKind, InfoOptions};
use crate::sys::OwnerCache;

/// One batch of a listing.
#[derive(Debug, Default)]
pub struct Batch {
    /// Entries read in this batch.
    pub entries: Vec<FileInfo>,
    /// Entries that could not be read (vanished, permission denied).
    pub errors: Vec<(PathBuf, io::Error)>,
}

/// Reads a directory in batches.
///
/// The caller drives it in a worker thread and hands each batch to the UI,
/// so the first files appear at once even in a folder with 100 000
/// entries, and the UI thread never blocks on the disk.
#[derive(Debug)]
pub struct DirLister {
    dir: PathBuf,
    rd: Option<fs::ReadDir>,
    db: Arc<MimeDb>,
    owners: OwnerCache,
    opts: InfoOptions,
}

impl DirLister {
    /// Opens a directory.
    pub fn open(
        dir: &Path,
        db: Arc<MimeDb>,
        owners: OwnerCache,
        opts: InfoOptions,
    ) -> io::Result<Self> {
        Ok(Self {
            dir: dir.to_path_buf(),
            rd: Some(fs::read_dir(dir)?),
            db,
            owners,
            opts,
        })
    }

    /// The directory being listed.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Reads up to `max` entries. Returns `None` when the directory is done.
    pub fn next_batch(&mut self, max: usize) -> Option<Batch> {
        let rd = self.rd.as_mut()?;
        let mut batch = Batch::default();
        let mut taken = 0;
        while taken < max.max(1) {
            let Some(item) = rd.next() else {
                self.rd = None;
                break;
            };
            taken += 1;
            match item {
                Ok(ent) => {
                    let path = ent.path();
                    match ent.metadata() {
                        Ok(meta) => batch.entries.push(FileInfo::from_metadata(
                            &path,
                            &meta,
                            &self.db,
                            &self.owners,
                            self.opts,
                        )),
                        Err(e) => batch.errors.push((path, e)),
                    }
                }
                Err(e) => batch.errors.push((self.dir.clone(), e)),
            }
        }
        if taken == 0 {
            return None;
        }
        Some(batch)
    }
}

impl Iterator for DirLister {
    type Item = io::Result<FileInfo>;

    fn next(&mut self) -> Option<Self::Item> {
        let rd = self.rd.as_mut()?;
        match rd.next() {
            None => {
                self.rd = None;
                None
            }
            Some(Err(e)) => Some(Err(e)),
            Some(Ok(ent)) => {
                let path = ent.path();
                Some(
                    ent.metadata().map(|m| {
                        FileInfo::from_metadata(&path, &m, &self.db, &self.owners, self.opts)
                    }),
                )
            }
        }
    }
}

/// Sort criteria.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortKey {
    /// Natural name order: numbers by value, case-insensitive.
    #[default]
    Name,
    /// Size in bytes.
    Size,
    /// Modification time.
    Modified,
    /// MIME type, then name.
    Type,
}

/// A complete sort specification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SortSpec {
    /// Main criterion.
    pub key: SortKey,
    /// Reverse the main criterion. Folders stay first regardless.
    pub descending: bool,
    /// Group folders (and links to folders) before files.
    pub dirs_first: bool,
}

impl Default for SortSpec {
    fn default() -> Self {
        Self {
            key: SortKey::Name,
            descending: false,
            dirs_first: true,
        }
    }
}

/// A precomputed key for natural, locale-independent name ordering.
///
/// Digit runs compare by numeric value ("file2" < "file10"), everything
/// else case-insensitively by Unicode lowercase. Equal keys fall back to the
/// raw name, so the order is total and stable across runs.
///
/// The key is one flat byte string so that comparing two keys is a single
/// `memcmp`: with 100k entries in random disk order, chasing pointers into
/// many small strings per comparison costs more than the comparison itself.
/// Layout per run: text as `0x02`, lowercase UTF-8, `0x00`; numbers as
/// `0x01`, digit count (4 bytes big-endian), digits without leading zeros,
/// count of leading zeros (4 bytes). A `0x00` and the raw name follow the
/// runs. Since `0x00` is smaller than both markers, a key whose runs are a
/// prefix of another's sorts first, as it should.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct NaturalKey(Vec<u8>);

impl NaturalKey {
    /// Builds the key for a name.
    pub fn new(name: &str) -> Self {
        let bytes = name.as_bytes();
        let mut key = Vec::with_capacity(bytes.len() * 2 + 16);
        let mut start = 0;
        while start < bytes.len() {
            let digit = bytes[start].is_ascii_digit();
            // ASCII digits never occur inside a multi-byte UTF-8 sequence,
            // so splitting at digit boundaries always lands on char
            // boundaries.
            let len = bytes[start..]
                .iter()
                .take_while(|b| b.is_ascii_digit() == digit)
                .count();
            let run = &name[start..start + len];
            if digit {
                let trimmed = run.trim_start_matches('0');
                key.push(0x01);
                key.extend_from_slice(
                    &u32::try_from(trimmed.len())
                        .unwrap_or(u32::MAX)
                        .to_be_bytes(),
                );
                key.extend_from_slice(trimmed.as_bytes());
                let zeros = run.len() - trimmed.len();
                key.extend_from_slice(&u32::try_from(zeros).unwrap_or(u32::MAX).to_be_bytes());
            } else {
                key.push(0x02);
                if run.is_ascii() {
                    key.extend(run.bytes().map(|b| b.to_ascii_lowercase()));
                } else {
                    key.extend_from_slice(run.to_lowercase().as_bytes());
                }
                key.push(0x00);
            }
            start += len;
        }
        key.push(0x00);
        key.extend_from_slice(bytes);
        Self(key)
    }
}

/// Natural comparison of two names. See [`NaturalKey`].
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    NaturalKey::new(a).cmp(&NaturalKey::new(b))
}

/// Sorts entries in place. Keys are computed once per entry.
pub fn sort_files(files: &mut Vec<FileInfo>, spec: SortSpec) {
    // Sort a permutation instead of the entries themselves: a FileInfo is a
    // few hundred bytes, and moving those around costs more than comparing.
    let keys: Vec<(bool, NaturalKey)> = files
        .iter()
        .map(|f| {
            (
                spec.dirs_first && f.is_dir_like(),
                NaturalKey::new(&f.display_name),
            )
        })
        .collect();
    let mut order: Vec<usize> = (0..files.len()).collect();
    // The keys make the order total, so an unstable sort gives the same result.
    order.sort_unstable_by(|&i, &j| {
        let ((da, ka), (db, kb)) = (&keys[i], &keys[j]);
        let (a, b) = (&files[i], &files[j]);
        let group = db.cmp(da);
        if group != Ordering::Equal {
            return group;
        }
        let main = match spec.key {
            SortKey::Name => Ordering::Equal,
            // Folder sizes say nothing about their content; folders keep
            // name order when sorting by size.
            SortKey::Size if *da && *db => Ordering::Equal,
            SortKey::Size => a.size.cmp(&b.size),
            SortKey::Modified => a.modified.cmp(&b.modified),
            SortKey::Type => a.mime.cmp(&b.mime),
        };
        let ord = main.then_with(|| ka.cmp(kb));
        if spec.descending {
            ord.reverse()
        } else {
            ord
        }
    });
    let mut slots: Vec<Option<FileInfo>> = files.drain(..).map(Some).collect();
    files.extend(order.into_iter().filter_map(|i| slots[i].take()));
}

/// A name pattern for filters and search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NamePattern {
    /// Case-insensitive substring.
    Contains(String),
    /// Case-insensitive shell glob (`*.png`, `IMG_????.jpg`).
    Glob(String),
}

impl NamePattern {
    /// Interprets user input: with wildcards it is a glob, otherwise a
    /// substring.
    pub fn parse(input: &str) -> Self {
        if has_wildcards(input) {
            NamePattern::Glob(input.to_lowercase())
        } else {
            NamePattern::Contains(input.to_lowercase())
        }
    }

    /// Tests a name.
    pub fn matches(&self, name: &str) -> bool {
        let lower = name.to_lowercase();
        match self {
            NamePattern::Contains(s) => lower.contains(s.as_str()),
            NamePattern::Glob(g) => glob_match(g, &lower),
        }
    }
}

/// Which entries a view shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    /// Show dot files and backup files.
    pub show_hidden: bool,
    /// Only names matching this pattern.
    pub pattern: Option<NamePattern>,
    /// Only these MIME types or media (`image/` matches all images).
    /// Folders always pass, so the user can navigate (file dialogs).
    pub mime_types: Vec<String>,
}

impl Filter {
    /// Tests an entry.
    pub fn matches(&self, f: &FileInfo) -> bool {
        if !self.show_hidden && (f.hidden || f.backup) {
            return false;
        }
        if let Some(p) = &self.pattern {
            if !p.matches(&f.display_name) {
                return false;
            }
        }
        if !self.mime_types.is_empty() && !f.is_dir_like() {
            let ok = self.mime_types.iter().any(|m| {
                if m.ends_with('/') {
                    f.mime.starts_with(m.as_str())
                } else {
                    f.mime == *m
                }
            });
            if !ok {
                return false;
            }
        }
        true
    }

    /// Applies the filter to a slice.
    pub fn apply<'a>(&self, files: &'a [FileInfo]) -> Vec<&'a FileInfo> {
        files.iter().filter(|f| self.matches(f)).collect()
    }
}

/// Convenience: lists a whole directory at once (for small folders and tests).
pub fn list_dir(
    dir: &Path,
    db: Arc<MimeDb>,
    owners: OwnerCache,
    opts: InfoOptions,
) -> io::Result<Vec<FileInfo>> {
    let lister = DirLister::open(dir, db, owners, opts)?;
    Ok(lister.filter_map(Result::ok).collect())
}

impl FileKind {
    /// True for directories.
    pub fn is_dir(self) -> bool {
        self == FileKind::Directory
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn names(files: &[FileInfo]) -> Vec<String> {
        files.iter().map(|f| f.display_name.clone()).collect()
    }

    #[test]
    fn natural_order() {
        let mut v = vec![
            "file10", "File2", "file1", "a", "B", "file02", "10", "9", "Ä", "z",
        ];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            v,
            vec!["9", "10", "a", "B", "file1", "File2", "file02", "file10", "z", "Ä"]
        );
        assert_eq!(natural_cmp("x", "x"), Ordering::Equal);
        assert_ne!(natural_cmp("A", "a"), Ordering::Equal, "total order");
        let big = "1".repeat(40);
        assert_eq!(
            natural_cmp(&big, "2"),
            Ordering::Greater,
            "no integer overflow"
        );
    }

    fn fixture() -> (tempfile::TempDir, Vec<FileInfo>) {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path();
        fs::write(p.join("b10.txt"), vec![0; 10]).unwrap();
        fs::write(p.join("b9.txt"), vec![0; 300]).unwrap();
        fs::write(p.join("a.png"), vec![0; 20]).unwrap();
        fs::write(p.join(".hidden"), b"").unwrap();
        fs::write(p.join("backup~"), b"").unwrap();
        fs::create_dir(p.join("zdir")).unwrap();
        fs::create_dir(p.join("Adir")).unwrap();
        std::os::unix::fs::symlink("zdir", p.join("link-to-dir")).unwrap();
        let old = fs::File::options()
            .write(true)
            .open(p.join("b9.txt"))
            .unwrap();
        old.set_modified(SystemTime::now() - Duration::from_secs(3600))
            .unwrap();
        let files = list_dir(
            p,
            Arc::new(MimeDb::default()),
            OwnerCache::new(),
            InfoOptions::default(),
        )
        .unwrap();
        (tmp, files)
    }

    #[test]
    fn sorting() {
        let (_tmp, mut files) = fixture();
        sort_files(&mut files, SortSpec::default());
        assert_eq!(
            names(&files),
            vec![
                "Adir",
                "link-to-dir",
                "zdir",
                ".hidden",
                "a.png",
                "b9.txt",
                "b10.txt",
                "backup~"
            ]
        );
        sort_files(
            &mut files,
            SortSpec {
                key: SortKey::Size,
                descending: true,
                dirs_first: true,
            },
        );
        assert_eq!(
            &names(&files)[..4],
            &["zdir", "link-to-dir", "Adir", "b9.txt"]
        );
        sort_files(
            &mut files,
            SortSpec {
                key: SortKey::Modified,
                descending: false,
                dirs_first: false,
            },
        );
        assert_eq!(names(&files)[0], "b9.txt");
        sort_files(
            &mut files,
            SortSpec {
                key: SortKey::Type,
                descending: false,
                dirs_first: false,
            },
        );
        assert_eq!(files[0].mime, "application/octet-stream");
    }

    #[test]
    fn filtering() {
        let (_tmp, files) = fixture();
        let f = Filter::default();
        let shown = names(&f.apply(&files).into_iter().cloned().collect::<Vec<_>>());
        assert!(!shown.contains(&".hidden".to_owned()));
        assert!(!shown.contains(&"backup~".to_owned()));
        let f = Filter {
            show_hidden: true,
            pattern: Some(NamePattern::parse("B*.TXT")),
            ..Filter::default()
        };
        assert_eq!(f.apply(&files).len(), 2);
        let f = Filter {
            pattern: Some(NamePattern::parse("dir")),
            ..Filter::default()
        };
        assert_eq!(f.apply(&files).len(), 3);
        let f = Filter {
            mime_types: vec!["image/".into()],
            ..Filter::default()
        };
        // Only folders pass: the empty test database knows no image types.
        assert!(f.apply(&files).iter().all(|x| x.is_dir_like()));
    }

    #[test]
    fn batches_cover_everything() {
        let tmp = tempfile::tempdir().unwrap();
        for i in 0..250 {
            fs::write(tmp.path().join(format!("f{i}")), b"x").unwrap();
        }
        let mut l = DirLister::open(
            tmp.path(),
            Arc::new(MimeDb::default()),
            OwnerCache::new(),
            InfoOptions::default(),
        )
        .unwrap();
        let mut total = 0;
        let mut batches = 0;
        while let Some(b) = l.next_batch(100) {
            assert!(b.entries.len() <= 100);
            total += b.entries.len();
            batches += 1;
        }
        assert_eq!(total, 250);
        assert_eq!(batches, 3);
        assert!(l.next_batch(100).is_none());
        assert!(DirLister::open(
            &tmp.path().join("missing"),
            Arc::new(MimeDb::default()),
            OwnerCache::new(),
            InfoOptions::default()
        )
        .is_err());
    }
}
