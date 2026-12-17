// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Association between MIME types and applications (`mimeapps.list`).

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::db::MimeDb;
use crate::apps::{write_atomic, AppIndex};
use crate::basedir::{BaseDirs, Env};
use crate::desktop_entry::DesktopEntry;
use crate::keyfile::KeyFile;

const DEFAULT: &str = "Default Applications";
const ADDED: &str = "Added Associations";
const REMOVED: &str = "Removed Associations";

#[derive(Debug, Clone)]
struct ListFile {
    path: PathBuf,
    data: KeyFile,
    /// `defaults.list` files only contribute default applications.
    defaults_only: bool,
}

impl ListFile {
    fn ids(&self, group: &str, mime: &str) -> Vec<String> {
        if self.defaults_only && group != DEFAULT {
            return Vec::new();
        }
        self.data
            .group(group)
            .and_then(|g| g.list(mime))
            .unwrap_or_default()
    }
}

/// The merged `mimeapps.list` configuration.
///
/// Files are consulted in the order of the MIME Applications Associations
/// specification. Changes are written only to the user's own file,
/// `$XDG_CONFIG_HOME/mimeapps.list`.
#[derive(Debug, Clone)]
pub struct MimeApps {
    files: Vec<ListFile>,
    write_path: PathBuf,
}

impl MimeApps {
    /// The lookup order of the spec for the desktops of
    /// `XDG_CURRENT_DESKTOP`: config home, config dirs, data home and data
    /// dirs, each with the desktop-specific files before `mimeapps.list`.
    /// The deprecated `defaults.list` of each applications directory comes
    /// last for that directory, because distributions still ship it.
    pub fn search_paths(base: &BaseDirs, env: &Env) -> Vec<PathBuf> {
        let desktops: Vec<String> = env
            .current_desktops()
            .iter()
            .map(|d| d.to_lowercase())
            .collect();
        let mut out = Vec::new();
        let mut push_dir = |dir: &Path, legacy: bool| {
            for d in &desktops {
                out.push(dir.join(format!("{d}-mimeapps.list")));
            }
            out.push(dir.join("mimeapps.list"));
            if legacy {
                out.push(dir.join("defaults.list"));
            }
        };
        for d in base.all_config_dirs() {
            push_dir(&d, false);
        }
        for d in base.all_data_dirs() {
            push_dir(&d.join("applications"), true);
        }
        out
    }

    /// Loads all files for the environment.
    pub fn load(base: &BaseDirs, env: &Env) -> Self {
        Self::load_from(
            Self::search_paths(base, env),
            base.config_home.join("mimeapps.list"),
        )
    }

    /// Loads explicit files (highest priority first); `write_path` receives
    /// changes. Unreadable or broken files are skipped.
    pub fn load_from(paths: Vec<PathBuf>, write_path: PathBuf) -> Self {
        let mut files = Vec::new();
        for path in paths {
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            let Ok(data) = KeyFile::parse_bytes(&bytes) else {
                continue;
            };
            let defaults_only = path.file_name().is_some_and(|n| n == "defaults.list");
            files.push(ListFile {
                path,
                data,
                defaults_only,
            });
        }
        Self { files, write_path }
    }

    /// The files that were read, highest priority first.
    pub fn files(&self) -> impl Iterator<Item = &Path> {
        self.files.iter().map(|f| f.path.as_path())
    }

    /// Default application for exactly this type (no parent lookup).
    fn default_exact<'a>(&self, mime: &str, apps: &'a AppIndex) -> Option<&'a DesktopEntry> {
        // The first listed application that is installed wins. Removals in
        // the same or a higher-priority file veto it: a user who removed an
        // association does not want that app to stay the default because a
        // system file says so.
        let mut blacklist: HashSet<String> = HashSet::new();
        for f in &self.files {
            blacklist.extend(f.ids(REMOVED, mime));
            for id in f.ids(DEFAULT, mime) {
                if blacklist.contains(&id) {
                    continue;
                }
                if let Some(e) = apps.get(&id) {
                    return Some(e);
                }
            }
        }
        None
    }

    /// Associated applications for exactly this type, in preference order.
    fn associated_exact<'a>(&self, mime: &str, apps: &'a AppIndex) -> Vec<&'a DesktopEntry> {
        let mut blacklist: HashSet<String> = HashSet::new();
        let mut out: Vec<&DesktopEntry> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for f in &self.files {
            for id in f.ids(ADDED, mime) {
                if blacklist.contains(&id) || !seen.insert(id.clone()) {
                    continue;
                }
                if let Some(e) = apps.get(&id) {
                    out.push(e);
                }
            }
            // Removals of a file apply to itself and everything below.
            blacklist.extend(f.ids(REMOVED, mime));
        }
        out.retain(|e| e.id.as_ref().is_some_and(|id| !blacklist.contains(id)));
        for e in apps.all() {
            let Some(id) = e.id.as_ref() else {
                continue;
            };
            if e.mime_types.iter().any(|m| m == mime)
                && !blacklist.contains(id)
                && seen.insert(id.clone())
            {
                out.push(e);
            }
        }
        out
    }

    /// The default application for a type. Falls back to the most preferred
    /// associated application, and then to the parent types (an app for
    /// `text/plain` opens C sources unless something more specific exists).
    pub fn default_app<'a>(
        &self,
        mime: &str,
        db: &MimeDb,
        apps: &'a AppIndex,
    ) -> Option<&'a DesktopEntry> {
        let types = db.ancestors(mime);
        let mut original = vec![mime.to_owned()];
        original.extend(types.iter().cloned());
        for t in &original {
            if let Some(e) = self.default_exact(t, apps) {
                return Some(e);
            }
            if let Some(e) = self.associated_exact(t, apps).into_iter().next() {
                return Some(e);
            }
        }
        None
    }

    /// Candidates for "Open with": the default first, then all applications
    /// associated with the type and its parents, without duplicates.
    /// `application/octet-stream` handlers are left out unless the type
    /// itself is that: an app claiming "any binary" is no useful suggestion.
    pub fn open_with<'a>(
        &self,
        mime: &str,
        db: &MimeDb,
        apps: &'a AppIndex,
    ) -> Vec<&'a DesktopEntry> {
        let mut out: Vec<&DesktopEntry> = Vec::new();
        let mut seen: HashSet<&str> = HashSet::new();
        let mut push = |e: &'a DesktopEntry, out: &mut Vec<&'a DesktopEntry>| {
            if let Some(id) = e.id.as_deref() {
                if seen.insert(id) {
                    out.push(e);
                }
            }
        };
        if let Some(d) = self.default_app(mime, db, apps) {
            push(d, &mut out);
        }
        let canonical = db.unalias(mime).to_owned();
        let mut types = vec![mime.to_owned()];
        types.extend(db.ancestors(mime));
        for t in &types {
            if t == super::OCTET_STREAM && canonical != super::OCTET_STREAM {
                continue;
            }
            for e in self.associated_exact(t, apps) {
                push(e, &mut out);
            }
        }
        out
    }

    fn user_file(&self) -> io::Result<KeyFile> {
        match fs::read(&self.write_path) {
            Ok(bytes) => KeyFile::parse_bytes(&bytes)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(KeyFile::default()),
            Err(e) => Err(e),
        }
    }

    fn store(&mut self, kf: KeyFile) -> io::Result<()> {
        write_atomic(&self.write_path, kf.to_string().as_bytes())?;
        match self.files.iter_mut().find(|f| f.path == self.write_path) {
            Some(f) => f.data = kf,
            None => {
                // The user file has the highest priority unless a
                // desktop-specific user file exists; insert it after those.
                let pos = self
                    .files
                    .iter()
                    .position(|f| {
                        !f.path
                            .starts_with(self.write_path.parent().unwrap_or(Path::new("/")))
                            || f.path.file_name().is_some_and(|n| n == "mimeapps.list")
                    })
                    .unwrap_or(self.files.len());
                self.files.insert(
                    pos,
                    ListFile {
                        path: self.write_path.clone(),
                        data: kf,
                        defaults_only: false,
                    },
                );
            }
        }
        Ok(())
    }

    fn edit_list(kf: &mut KeyFile, group: &str, mime: &str, f: impl FnOnce(&mut Vec<String>)) {
        let g = kf.group_mut(group);
        let mut list = g.list(mime).unwrap_or_default();
        f(&mut list);
        if list.is_empty() {
            g.remove(mime);
        } else {
            g.set_list(mime, &list);
        }
    }

    /// Makes `app_id` the default for `mime`, written to the user file. The
    /// app is also put first in the added associations and taken off the
    /// removed ones, so that it shows up in "Open with" consistently.
    pub fn set_default(&mut self, mime: &str, app_id: &str) -> io::Result<()> {
        let mut kf = self.user_file()?;
        Self::edit_list(&mut kf, DEFAULT, mime, |l| {
            l.retain(|x| x != app_id);
            l.insert(0, app_id.to_owned());
        });
        Self::edit_list(&mut kf, ADDED, mime, |l| {
            l.retain(|x| x != app_id);
            l.insert(0, app_id.to_owned());
        });
        Self::edit_list(&mut kf, REMOVED, mime, |l| l.retain(|x| x != app_id));
        self.store(kf)
    }

    /// Adds an association without changing the default.
    pub fn add_association(&mut self, mime: &str, app_id: &str) -> io::Result<()> {
        let mut kf = self.user_file()?;
        Self::edit_list(&mut kf, ADDED, mime, |l| {
            if !l.iter().any(|x| x == app_id) {
                l.push(app_id.to_owned());
            }
        });
        Self::edit_list(&mut kf, REMOVED, mime, |l| l.retain(|x| x != app_id));
        self.store(kf)
    }

    /// Removes an association; the app is also no longer the default.
    pub fn remove_association(&mut self, mime: &str, app_id: &str) -> io::Result<()> {
        let mut kf = self.user_file()?;
        Self::edit_list(&mut kf, ADDED, mime, |l| l.retain(|x| x != app_id));
        Self::edit_list(&mut kf, DEFAULT, mime, |l| l.retain(|x| x != app_id));
        Self::edit_list(&mut kf, REMOVED, mime, |l| {
            if !l.iter().any(|x| x == app_id) {
                l.push(app_id.to_owned());
            }
        });
        self.store(kf)
    }

    /// Forgets all user choices for a type.
    pub fn reset(&mut self, mime: &str) -> io::Result<()> {
        let mut kf = self.user_file()?;
        for g in [DEFAULT, ADDED, REMOVED] {
            kf.group_mut(g).remove(mime);
        }
        self.store(kf)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::super::db::tests::fixture;
    use super::*;

    fn app(dir: &Path, id: &str, mimes: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(
            dir.join(id),
            format!("[Desktop Entry]\nType=Application\nName={id}\nExec=x %f\nMimeType={mimes}\n"),
        )
        .unwrap();
    }

    struct Fx {
        _tmp: tempfile::TempDir,
        base: BaseDirs,
        env: Env,
        db: MimeDb,
        apps: AppIndex,
    }

    fn setup() -> Fx {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let env = Env::from_pairs([
            ("HOME", root.join("home").into_os_string()),
            ("XDG_CONFIG_DIRS", root.join("etc").into_os_string()),
            ("XDG_DATA_DIRS", root.join("usr").into_os_string()),
            ("XDG_CURRENT_DESKTOP", "PinkStarOS".into()),
        ]);
        let base = BaseDirs::from_env(&env);
        let sys_apps = root.join("usr/applications");
        app(&sys_apps, "editor.desktop", "text/plain;");
        app(&sys_apps, "ccode.desktop", "text/x-csrc;");
        app(&sys_apps, "viewer.desktop", "image/png;");
        app(&sys_apps, "hexer.desktop", "application/octet-stream;");
        app(&sys_apps, "other.desktop", "");
        fs::write(
            sys_apps.join("mimeapps.list"),
            "[Default Applications]\ntext/plain=missing.desktop;editor.desktop;\n",
        )
        .unwrap();
        fs::write(
            sys_apps.join("defaults.list"),
            "[Default Applications]\nimage/png=viewer.desktop\n[Added Associations]\nimage/png=other.desktop;\n",
        )
        .unwrap();
        fs::create_dir_all(root.join("etc")).unwrap();
        fs::write(
            root.join("etc/pinkstaros-mimeapps.list"),
            "[Removed Associations]\ntext/x-csrc=ccode.desktop;\n",
        )
        .unwrap();
        let db = MimeDb::load_from_dirs(&[fixture(root)]);
        let apps = AppIndex::load(&base, &env);
        Fx {
            _tmp: tmp,
            base,
            env,
            db,
            apps,
        }
    }

    fn ids(v: Vec<&DesktopEntry>) -> Vec<String> {
        v.iter().map(|e| e.id.clone().unwrap()).collect()
    }

    #[test]
    fn lookup_order_and_parents() {
        let fx = setup();
        let paths = MimeApps::search_paths(&fx.base, &fx.env);
        assert_eq!(
            paths[0],
            fx.base.config_home.join("pinkstaros-mimeapps.list")
        );
        assert_eq!(paths[1], fx.base.config_home.join("mimeapps.list"));
        let ma = MimeApps::load(&fx.base, &fx.env);
        let def = |m: &str| {
            ma.default_app(m, &fx.db, &fx.apps)
                .map(|e| e.id.clone().unwrap())
        };
        assert_eq!(def("text/plain").as_deref(), Some("editor.desktop"));
        assert_eq!(def("image/png").as_deref(), Some("viewer.desktop"));
        // ccode is removed for C sources, so the text/plain parent decides.
        assert_eq!(def("text/x-csrc").as_deref(), Some("editor.desktop"));
        assert_eq!(
            def("application/x-unknown").as_deref(),
            Some("hexer.desktop")
        );
        // defaults.list contributes no associations.
        assert_eq!(
            ids(ma.open_with("image/png", &fx.db, &fx.apps)),
            vec!["viewer.desktop"]
        );
        assert_eq!(
            ids(ma.open_with("text/x-chdr", &fx.db, &fx.apps)),
            vec!["editor.desktop"]
        );
    }

    #[test]
    fn write_user_choices() {
        let fx = setup();
        let mut ma = MimeApps::load(&fx.base, &fx.env);
        ma.set_default("text/x-csrc", "ccode.desktop").unwrap();
        assert_eq!(
            ma.default_app("text/x-csrc", &fx.db, &fx.apps)
                .unwrap()
                .id
                .as_deref(),
            Some("ccode.desktop")
        );
        // The system-wide desktop-specific file removes ccode, but the user
        // file has a higher priority, so its default stands.
        ma.add_association("image/png", "editor.desktop").unwrap();
        assert_eq!(
            ids(ma.open_with("image/png", &fx.db, &fx.apps)),
            vec!["viewer.desktop", "editor.desktop"]
        );
        ma.remove_association("image/png", "viewer.desktop")
            .unwrap();
        // Reloading from disk gives the same answer.
        let ma2 = MimeApps::load(&fx.base, &fx.env);
        assert_eq!(
            ids(ma2.open_with("image/png", &fx.db, &fx.apps)),
            vec!["editor.desktop"],
            "the removal also vetoes the system default"
        );
        let text = fs::read_to_string(fx.base.config_home.join("mimeapps.list")).unwrap();
        assert!(text.contains("[Removed Associations]\nimage/png=viewer.desktop;"));
        assert!(text.contains("text/x-csrc=ccode.desktop;"));
        let mut ma3 = ma2.clone();
        ma3.reset("image/png").unwrap();
        ma3.reset("text/x-csrc").unwrap();
        let text = fs::read_to_string(fx.base.config_home.join("mimeapps.list")).unwrap();
        assert!(!text.contains("image/png"));
    }

    #[test]
    fn broken_user_file_is_not_overwritten() {
        let fx = setup();
        fs::create_dir_all(&fx.base.config_home).unwrap();
        let path = fx.base.config_home.join("mimeapps.list");
        fs::write(&path, b"\xff\xfe garbage").unwrap();
        let mut ma = MimeApps::load(&fx.base, &fx.env);
        assert!(ma.set_default("text/plain", "editor.desktop").is_err());
        assert_eq!(fs::read(&path).unwrap(), b"\xff\xfe garbage");
    }
}
