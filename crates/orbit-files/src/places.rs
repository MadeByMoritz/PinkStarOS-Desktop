// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Places of the sidebar and the GTK bookmarks file.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use orbit_xdg::basedir::{BaseDirs, UserDir, UserDirs};
use orbit_xdg::uri::{path_to_uri, uri_to_path};

use crate::drives::Volume;

/// What a place stands for; the UI uses it for labels and context menus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaceKind {
    /// The home folder.
    Home,
    /// One of the XDG user directories (desktop, documents, ...).
    UserDir(UserDir),
    /// The trash (`trash:///`).
    Trash,
    /// The root of the file system.
    Root,
    /// A user bookmark.
    Bookmark,
    /// A volume from UDisks2; the object path identifies it for
    /// mounting and ejecting.
    Volume {
        /// D-Bus object path.
        object_path: String,
        /// Whether it can be ejected.
        ejectable: bool,
    },
}

/// An entry of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// Kind.
    pub kind: PlaceKind,
    /// Label (folder name, bookmark label or volume name).
    pub name: String,
    /// Local path; `None` for the trash and for unmounted volumes.
    pub path: Option<PathBuf>,
    /// Icon name.
    pub icon_name: String,
}

/// Home, the user directories that exist, trash and root, in the usual
/// order.
pub fn standard_places(base: &BaseDirs, user_dirs: &UserDirs) -> Vec<Place> {
    let mut out = vec![Place {
        kind: PlaceKind::Home,
        name: "Home".into(),
        path: Some(base.home.clone()),
        icon_name: "user-home".into(),
    }];
    for (kind, path) in user_dirs.iter() {
        if !path.is_dir() || path == base.home {
            continue;
        }
        out.push(Place {
            kind: PlaceKind::UserDir(kind),
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            path: Some(path.to_path_buf()),
            icon_name: kind.icon_name().into(),
        });
    }
    out.push(Place {
        kind: PlaceKind::Trash,
        name: "Trash".into(),
        path: None,
        icon_name: "user-trash".into(),
    });
    out.push(Place {
        kind: PlaceKind::Root,
        name: "/".into(),
        path: Some(PathBuf::from("/")),
        icon_name: "drive-harddisk".into(),
    });
    out
}

/// Sidebar entries for volumes. The root file system is already covered by
/// [`PlaceKind::Root`]; other system volumes appear only while mounted
/// somewhere other than `/`.
pub fn volume_places(volumes: &[Volume]) -> Vec<Place> {
    volumes
        .iter()
        .filter(|v| !v.mount_points.iter().any(|m| m == Path::new("/")))
        .filter(|v| !v.system || v.is_mounted())
        .map(|v| Place {
            kind: PlaceKind::Volume {
                object_path: v.object_path.clone(),
                ejectable: v.ejectable,
            },
            name: v.name.clone(),
            path: v.mount_points.first().cloned(),
            icon_name: v.icon_name.clone(),
        })
        .collect()
}

/// One bookmark line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bookmark {
    /// The URI (usually `file://`, but `sftp://` and others are kept).
    pub uri: String,
    /// Optional custom label.
    pub label: Option<String>,
}

impl Bookmark {
    /// Local path for `file://` bookmarks.
    pub fn path(&self) -> Option<PathBuf> {
        uri_to_path(&self.uri)
    }

    /// Label to show: the custom label or the last path component.
    pub fn display_name(&self) -> String {
        if let Some(l) = &self.label {
            return l.clone();
        }
        match self.path() {
            Some(p) => p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "/".into()),
            None => self.uri.clone(),
        }
    }

    /// As a sidebar place.
    pub fn to_place(&self) -> Place {
        Place {
            kind: PlaceKind::Bookmark,
            name: self.display_name(),
            path: self.path(),
            icon_name: if self.path().is_some() {
                "folder"
            } else {
                "folder-remote"
            }
            .into(),
        }
    }
}

/// The bookmarks file `$XDG_CONFIG_HOME/gtk-3.0/bookmarks`, shared with GTK
/// file choosers so bookmarks appear in every program's file dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bookmarks {
    path: PathBuf,
    items: Vec<Bookmark>,
}

impl Bookmarks {
    /// Location of the file.
    pub fn default_path(base: &BaseDirs) -> PathBuf {
        base.config_home.join("gtk-3.0").join("bookmarks")
    }

    /// Loads the file; a missing file means no bookmarks.
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let text = fs::read(&path).unwrap_or_default();
        Self {
            items: Self::parse(&String::from_utf8_lossy(&text)),
            path,
        }
    }

    /// Parses `URI[ label]` lines.
    pub fn parse(text: &str) -> Vec<Bookmark> {
        text.lines()
            .map(str::trim_end)
            .filter(|l| !l.trim().is_empty())
            .filter_map(|l| {
                let (uri, label) = match l.split_once(' ') {
                    Some((u, rest)) => (u, Some(rest.trim().to_owned()).filter(|s| !s.is_empty())),
                    None => (l, None),
                };
                // Only lines that are URIs; anything else is not ours to
                // interpret, and it is dropped on the next save.
                orbit_xdg::uri::has_scheme(uri).then(|| Bookmark {
                    uri: uri.to_owned(),
                    label,
                })
            })
            .collect()
    }

    /// The bookmarks in order.
    pub fn items(&self) -> &[Bookmark] {
        &self.items
    }

    /// Adds a local folder (no duplicates). Returns false if present.
    pub fn add_path(&mut self, path: &Path, label: Option<&str>) -> bool {
        let Some(uri) = path_to_uri(path) else {
            return false;
        };
        if self.items.iter().any(|b| b.uri == uri) {
            return false;
        }
        self.items.push(Bookmark {
            uri,
            label: label.map(str::to_owned),
        });
        true
    }

    /// Removes a bookmark by URI.
    pub fn remove(&mut self, uri: &str) {
        self.items.retain(|b| b.uri != uri);
    }

    /// Sets or clears the label.
    pub fn set_label(&mut self, uri: &str, label: Option<&str>) {
        if let Some(b) = self.items.iter_mut().find(|b| b.uri == uri) {
            b.label = label.map(str::to_owned).filter(|s| !s.trim().is_empty());
        }
    }

    /// Moves a bookmark to a new position.
    pub fn move_to(&mut self, uri: &str, index: usize) {
        if let Some(pos) = self.items.iter().position(|b| b.uri == uri) {
            let b = self.items.remove(pos);
            let idx = index.min(self.items.len());
            self.items.insert(idx, b);
        }
    }

    /// Writes the file atomically.
    pub fn save(&self) -> io::Result<()> {
        let mut text = String::new();
        for b in &self.items {
            text.push_str(&b.uri);
            if let Some(l) = &b.label {
                text.push(' ');
                text.push_str(l);
            }
            text.push('\n');
        }
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = self
            .path
            .with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&tmp, text)?;
        fs::rename(&tmp, &self.path).inspect_err(|_| {
            let _ = fs::remove_file(&tmp);
        })
    }

    /// Sidebar places of all bookmarks.
    pub fn places(&self) -> Vec<Place> {
        self.items.iter().map(Bookmark::to_place).collect()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use orbit_xdg::basedir::Env;

    #[test]
    fn standard_places_follow_user_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        fs::create_dir_all(home.join("Schreibtisch")).unwrap();
        fs::create_dir_all(home.join("Dokumente")).unwrap();
        let env = Env::from_pairs([("HOME", home.as_os_str())]);
        let base = BaseDirs::from_env(&env);
        let ud = UserDirs::parse(
            b"XDG_DESKTOP_DIR=\"$HOME/Schreibtisch\"\nXDG_DOCUMENTS_DIR=\"$HOME/Dokumente\"\nXDG_MUSIC_DIR=\"$HOME/Musik\"\n",
            home,
        );
        let places = standard_places(&base, &ud);
        let names: Vec<_> = places.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["Home", "Schreibtisch", "Dokumente", "Trash", "/"]
        );
        assert_eq!(places[1].kind, PlaceKind::UserDir(UserDir::Desktop));
        assert_eq!(places[1].icon_name, "user-desktop");
    }

    #[test]
    fn bookmarks_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("gtk-3.0/bookmarks");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "file:///home/u/Projekte\nfile:///srv/a%20b Shared Stuff\nsftp://host/data Server\nnot a uri\n\n").unwrap();
        let mut b = Bookmarks::load(&file);
        assert_eq!(b.items().len(), 3);
        assert_eq!(b.items()[0].display_name(), "Projekte");
        assert_eq!(b.items()[1].display_name(), "Shared Stuff");
        assert_eq!(b.items()[1].path().unwrap(), PathBuf::from("/srv/a b"));
        assert_eq!(b.items()[2].path(), None);
        assert_eq!(b.places()[2].icon_name, "folder-remote");
        assert!(b.add_path(Path::new("/tmp/x y"), Some("Temp")));
        assert!(!b.add_path(Path::new("/tmp/x y"), None));
        b.remove("sftp://host/data");
        b.set_label("file:///home/u/Projekte", Some("Work"));
        b.move_to("file:///tmp/x%20y", 0);
        b.save().unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert_eq!(
            text,
            "file:///tmp/x%20y Temp\nfile:///home/u/Projekte Work\nfile:///srv/a%20b Shared Stuff\n"
        );
        assert!(Bookmarks::load(tmp.path().join("missing"))
            .items()
            .is_empty());
    }

    #[test]
    fn volumes_as_places() {
        let base = Volume {
            object_path: "/o/1".into(),
            device: PathBuf::from("/dev/sdb1"),
            name: "Stick".into(),
            label: "Stick".into(),
            uuid: String::new(),
            fs_type: "vfat".into(),
            size: 1,
            used: None,
            available: None,
            mount_points: vec![],
            removable: true,
            ejectable: true,
            system: false,
            auto: true,
            usb: true,
            read_only: false,
            medium: crate::drives::Medium::Disk,
            icon_name: "drive-removable-media-usb".into(),
            drive: None,
        };
        let root = Volume {
            object_path: "/o/2".into(),
            mount_points: vec![PathBuf::from("/")],
            system: true,
            ..base.clone()
        };
        let sys_unmounted = Volume {
            object_path: "/o/3".into(),
            system: true,
            ..base.clone()
        };
        let p = volume_places(&[base, root, sys_unmounted]);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].path, None);
        assert!(matches!(
            p[0].kind,
            PlaceKind::Volume {
                ejectable: true,
                ..
            }
        ));
    }
}
