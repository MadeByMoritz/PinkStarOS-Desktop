// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Icon names for entries: by MIME type, with the user folders and the
//! home folder drawn with icons of their own.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use pinkstar_xdg::basedir::UserDirs;
use pinkstar_xdg::mime::MimeDb;

use crate::entry::Entry;

/// Shown when the theme has nothing better.
const FALLBACK: &str = "application-x-generic";

pub struct Icons {
    db: Arc<MimeDb>,
    by_mime: HashMap<Arc<str>, Arc<str>>,
    special: HashMap<PathBuf, &'static str>,
    /// Folders that hold one of the special folders, so most rows skip
    /// the path lookup.
    parents: HashSet<PathBuf>,
}

impl Icons {
    pub fn new(db: Arc<MimeDb>, home: &Path, user_dirs: &UserDirs) -> Self {
        let mut special: HashMap<PathBuf, &'static str> = user_dirs
            .iter()
            .filter(|(_, p)| *p != home)
            .map(|(kind, p)| (p.to_path_buf(), kind.icon_name()))
            .collect();
        special.insert(home.to_path_buf(), "user-home");
        let parents = special
            .keys()
            .filter_map(|p| p.parent().map(Path::to_path_buf))
            .collect();
        Self {
            db,
            by_mime: HashMap::new(),
            special,
            parents,
        }
    }

    /// The icon of a special folder (home, documents, ...).
    pub fn special(&self, path: &Path) -> Option<&'static str> {
        self.special.get(path).copied()
    }

    /// The icon of a MIME type: the first candidate the theme has.
    pub fn for_mime(&mut self, mime: &Arc<str>, has: &mut dyn FnMut(&str) -> bool) -> Arc<str> {
        if let Some(name) = self.by_mime.get(mime) {
            return Arc::clone(name);
        }
        let name: Arc<str> = self
            .db
            .icon_names(mime)
            .into_iter()
            .find(|n| has(n))
            .map_or_else(|| Arc::from(FALLBACK), Arc::from);
        self.by_mime.insert(Arc::clone(mime), Arc::clone(&name));
        name
    }

    /// The icon of an entry listed in `dir`.
    pub fn for_entry(
        &mut self,
        e: &Entry,
        dir: Option<&Path>,
        has: &mut dyn FnMut(&str) -> bool,
    ) -> Arc<str> {
        if e.dir_like {
            let special = match (&e.path, dir) {
                (Some(p), _) => self.special(p),
                (None, Some(d)) if self.parents.contains(d) => self.special(&e.path_in(d)),
                _ => None,
            };
            if let Some(name) = special {
                return Arc::from(name);
            }
            if e.symlink || e.mime.as_ref() != "inode/directory" {
                return Arc::from("folder");
            }
        }
        self.for_mime(&e.mime, has)
    }
}

/// The small picture over the corner of an icon, if any.
pub fn emblem(e: &Entry) -> Option<&'static str> {
    if e.broken {
        Some("emblem-unreadable")
    } else if e.symlink {
        Some("emblem-symbolic-link")
    } else if e.mode & 0o444 == 0 && e.trash.is_none() {
        Some("emblem-noread")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use pinkstar_files::listing::NaturalKey;
    use pinkstar_files::FileKind;

    use super::*;

    fn entry(name: &str, mime: &str, dir: bool) -> Entry {
        Entry {
            name: name.into(),
            raw: None,
            key: NaturalKey::new(name),
            mime: Arc::from(mime),
            size: 0,
            modified: None,
            mode: 0o644,
            uid: 0,
            kind: if dir {
                FileKind::Directory
            } else {
                FileKind::File
            },
            dir_like: dir,
            hidden: false,
            symlink: false,
            broken: false,
            path: None,
            trash: None,
        }
    }

    fn icons(home: &Path) -> Icons {
        let dirs = UserDirs::parse(b"XDG_MUSIC_DIR=\"$HOME/Musik\"\n", home);
        Icons::new(Arc::new(MimeDb::default()), home, &dirs)
    }

    #[test]
    fn user_folders_get_their_own_icons() {
        let home = Path::new("/home/a");
        let mut i = icons(home);
        let mut all = |_: &str| true;
        let music = entry("Musik", "inode/directory", true);
        assert_eq!(&*i.for_entry(&music, Some(home), &mut all), "folder-music");
        let other = entry("Projekte", "inode/directory", true);
        assert_eq!(&*i.for_entry(&other, Some(home), &mut all), "folder");
        let me = entry("a", "inode/directory", true);
        assert_eq!(
            &*i.for_entry(&me, Some(Path::new("/home")), &mut all),
            "user-home"
        );
    }

    #[test]
    fn types_fall_back_to_what_the_theme_has() {
        let mut i = icons(Path::new("/home/a"));
        let mime: Arc<str> = Arc::from("text/x-foo");
        let mut generic_only = |n: &str| n == "text-x-generic";
        assert_eq!(&*i.for_mime(&mime, &mut generic_only), "text-x-generic");
        // The answer is kept for the next row of the same type.
        let mut none = |_: &str| false;
        assert_eq!(&*i.for_mime(&mime, &mut none), "text-x-generic");
        let odd: Arc<str> = Arc::from("chemical/x-bar");
        assert_eq!(&*i.for_mime(&odd, &mut none), FALLBACK);
    }

    #[test]
    fn links_and_unreadable_files_wear_emblems() {
        let mut e = entry("a", "text/plain", false);
        assert_eq!(emblem(&e), None);
        e.symlink = true;
        assert_eq!(emblem(&e), Some("emblem-symbolic-link"));
        e.broken = true;
        assert_eq!(emblem(&e), Some("emblem-unreadable"));
        let mut locked = entry("b", "text/plain", false);
        locked.mode = 0o200;
        assert_eq!(emblem(&locked), Some("emblem-noread"));
    }
}
