// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The images of a folder in natural order (`img2` before `img10`), as the
//! file manager sorts them, and stepping through them.

use std::{
    ffi::OsStr,
    io,
    path::{Path, PathBuf},
};

use pinkstar_files::listing::NaturalKey;

use crate::format;

/// Images of one folder and the one being shown.
#[derive(Clone, Debug)]
pub struct Folder {
    dir: PathBuf,
    entries: Vec<PathBuf>,
    current: usize,
    show_hidden: bool,
}

fn is_hidden(name: &OsStr) -> bool {
    name.to_str().is_some_and(|n| n.starts_with('.'))
}

pub fn is_media(path: &Path) -> bool {
    path.extension().and_then(OsStr::to_str).is_some_and(|ext| {
        matches!(
            ext.to_ascii_lowercase().as_str(),
            "mp4"
                | "mkv"
                | "webm"
                | "mov"
                | "avi"
                | "ogv"
                | "mp3"
                | "flac"
                | "ogg"
                | "opus"
                | "m4a"
                | "wav"
        )
    })
}

fn is_image_name(name: &OsStr) -> bool {
    name.to_str()
        .and_then(format::from_name)
        .is_some_and(|f| f.supported())
}

/// Lists the image files of `dir` sorted naturally.
fn list(dir: &Path, show_hidden: bool, keep: Option<&Path>) -> io::Result<Vec<PathBuf>> {
    let mut items: Vec<(NaturalKey, PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let Ok(entry) = entry else { continue };
        let path = entry.path();
        let name = entry.file_name();
        let wanted = keep == Some(path.as_path())
            || ((is_image_name(&name) || is_media(&path)) && (show_hidden || !is_hidden(&name)));
        if !wanted {
            continue;
        }
        // Symlinks to images count; directories named like images do not.
        if std::fs::metadata(&path)
            .map(|m| m.is_file())
            .unwrap_or(false)
        {
            items.push((NaturalKey::new(&name.to_string_lossy()), path));
        }
    }
    items.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(items.into_iter().map(|(_, p)| p).collect())
}

impl Folder {
    /// Opens the folder of `file` positioned at `file`. The file itself is
    /// always part of the list, even with an unusual name; hidden files
    /// are listed only when the opened file is hidden itself.
    pub fn open(file: &Path) -> io::Result<Self> {
        let dir = file
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .to_path_buf();
        let show_hidden = file.file_name().is_some_and(is_hidden);
        let entries = list(&dir, show_hidden, Some(file))?;
        let current = entries.iter().position(|p| p == file).unwrap_or(0);
        Ok(Self {
            dir,
            entries,
            current,
            show_hidden,
        })
    }

    /// The folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// All images in order.
    pub fn entries(&self) -> &[PathBuf] {
        &self.entries
    }

    /// Index of the current image.
    pub fn index(&self) -> usize {
        self.current
    }

    /// The current image, `None` in an empty folder.
    pub fn current(&self) -> Option<&Path> {
        self.entries.get(self.current).map(PathBuf::as_path)
    }

    fn offset(&self, delta: isize, wrap: bool) -> Option<usize> {
        let n = self.entries.len() as isize;
        if n == 0 {
            return None;
        }
        let i = self.current as isize + delta;
        if wrap {
            Some(i.rem_euclid(n) as usize)
        } else if (0..n).contains(&i) {
            Some(i as usize)
        } else {
            None
        }
    }

    /// Moves to the next image; with `wrap` the last is followed by the
    /// first. Returns the new current image, `None` at the end.
    pub fn next(&mut self, wrap: bool) -> Option<&Path> {
        self.current = self.offset(1, wrap)?;
        self.current()
    }

    /// Moves to the previous image.
    pub fn previous(&mut self, wrap: bool) -> Option<&Path> {
        self.current = self.offset(-1, wrap)?;
        self.current()
    }

    /// Jumps to the first image.
    pub fn first(&mut self) -> Option<&Path> {
        self.current = 0;
        self.current()
    }

    /// Jumps to the last image.
    pub fn last(&mut self) -> Option<&Path> {
        self.current = self.entries.len().saturating_sub(1);
        self.current()
    }

    /// Images worth decoding ahead: the next and the previous ones,
    /// nearest first, at most `count`.
    pub fn neighbours(&self, count: usize, wrap: bool) -> Vec<&Path> {
        let mut out: Vec<&Path> = Vec::new();
        let mut d = 1isize;
        while out.len() < count && (d as usize) <= self.entries.len() {
            for delta in [d, -d] {
                if let Some(i) = self.offset(delta, wrap) {
                    let p = self.entries[i].as_path();
                    if i != self.current && !out.contains(&p) && out.len() < count {
                        out.push(p);
                    }
                }
            }
            d += 1;
        }
        out
    }

    /// Reads the folder again (after a file manager change), staying on
    /// the current image, or on its neighbour if it is gone.
    pub fn refresh(&mut self) -> io::Result<()> {
        let old = self.current().map(Path::to_path_buf);
        let entries = list(&self.dir, self.show_hidden, None)?;
        self.current = match &old {
            Some(p) => match entries.iter().position(|e| e == p) {
                Some(i) => i,
                None => {
                    // The first entry that sorted after the old one.
                    let key = NaturalKey::new(
                        &p.file_name()
                            .map(|n| n.to_string_lossy())
                            .unwrap_or_default(),
                    );
                    entries
                        .iter()
                        .position(|e| {
                            NaturalKey::new(
                                &e.file_name()
                                    .map(|n| n.to_string_lossy())
                                    .unwrap_or_default(),
                            ) > key
                        })
                        .unwrap_or(entries.len().saturating_sub(1))
                }
            },
            None => 0,
        };
        self.entries = entries;
        Ok(())
    }

    /// Drops the current entry (after deleting or moving it) and shows its
    /// successor, or the new last image.
    pub fn remove_current(&mut self) -> Option<&Path> {
        if self.current < self.entries.len() {
            self.entries.remove(self.current);
        }
        if self.current >= self.entries.len() {
            self.current = self.entries.len().saturating_sub(1);
        }
        self.current()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(names: &[&str]) -> io::Result<tempfile::TempDir> {
        let dir = tempfile::tempdir()?;
        for n in names {
            std::fs::write(dir.path().join(n), b"x")?;
        }
        Ok(dir)
    }

    #[test]
    fn mixed_folder() -> io::Result<()> {
        let d = setup(&["1.png", "2.MKV", "3.flac", "4.txt"])?;
        let mut f = Folder::open(&d.path().join("1.png"))?;
        assert_eq!(f.entries().len(), 3);
        assert_eq!(f.next(true), Some(d.path().join("2.MKV").as_path()));
        assert_eq!(f.next(true), Some(d.path().join("3.flac").as_path()));
        Ok(())
    }

    #[test]
    fn natural_order_and_navigation() -> io::Result<()> {
        let d = setup(&[
            "img10.png",
            "img2.jpg",
            "IMG1.gif",
            "notes.txt",
            ".hidden.png",
            "b.svg",
        ])?;
        std::fs::create_dir(d.path().join("dir.png"))?;
        let mut f = Folder::open(&d.path().join("img2.jpg"))?;
        let names: Vec<_> = f
            .entries()
            .iter()
            .map(|p| {
                p.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            })
            .collect();
        assert_eq!(names, ["b.svg", "IMG1.gif", "img2.jpg", "img10.png"]);
        assert_eq!(f.index(), 2);
        assert_eq!(f.next(false), Some(d.path().join("img10.png").as_path()));
        assert_eq!(f.next(false), None);
        assert_eq!(f.index(), 3);
        assert_eq!(f.next(true), Some(d.path().join("b.svg").as_path()));
        assert_eq!(f.previous(true), Some(d.path().join("img10.png").as_path()));
        let n: Vec<_> = f
            .neighbours(3, true)
            .into_iter()
            .map(Path::to_path_buf)
            .collect();
        assert_eq!(
            n,
            [
                d.path().join("b.svg"),
                d.path().join("img2.jpg"),
                d.path().join("IMG1.gif")
            ]
        );
        assert_eq!(f.neighbours(5, false).len(), 3);
        assert_eq!(f.first(), Some(d.path().join("b.svg").as_path()));
        assert_eq!(f.last(), Some(d.path().join("img10.png").as_path()));
        Ok(())
    }

    #[test]
    fn hidden_and_unusual_names() -> io::Result<()> {
        let d = setup(&["a.png", ".secret.png", "photo"])?;
        let f = Folder::open(&d.path().join(".secret.png"))?;
        assert_eq!(f.entries().len(), 2);
        let f = Folder::open(&d.path().join("photo"))?;
        assert_eq!(f.entries().len(), 2);
        assert_eq!(f.current(), Some(d.path().join("photo").as_path()));
        Ok(())
    }

    #[test]
    fn refresh_and_remove() -> io::Result<()> {
        let d = setup(&["1.png", "2.png", "3.png"])?;
        let mut f = Folder::open(&d.path().join("2.png"))?;
        std::fs::remove_file(d.path().join("2.png"))?;
        std::fs::write(d.path().join("0.png"), b"x")?;
        f.refresh()?;
        assert_eq!(f.current(), Some(d.path().join("3.png").as_path()));
        assert_eq!(f.entries().len(), 3);
        assert_eq!(f.remove_current(), Some(d.path().join("1.png").as_path()));
        f.remove_current();
        assert_eq!(f.current(), Some(d.path().join("0.png").as_path()));
        f.remove_current();
        assert_eq!(f.current(), None);
        assert_eq!(f.next(true), None);
        assert!(f.neighbours(2, true).is_empty());
        Ok(())
    }
}
