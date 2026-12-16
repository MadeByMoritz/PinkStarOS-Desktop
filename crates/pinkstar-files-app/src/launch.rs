// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Opening files with applications and a terminal in a folder.

use crate::text;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use pinkstar_xdg::launch::{commands_for_entry, spawn_detached, terminal_of};
use pinkstar_xdg::{AppIndex, BaseDirs, Env, LaunchOptions, MimeApps, MimeDb};

use crate::text::errors;

/// An application offered in "Öffnen mit".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppChoice {
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
}

/// What happened when files were opened.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Opened {
    /// Types without an application, with their files: the window offers
    /// "Öffnen mit" for them.
    pub unhandled: Vec<(String, Vec<PathBuf>)>,
    pub errors: Vec<String>,
}

pub struct Launcher {
    base: BaseDirs,
    env: Env,
    db: Arc<MimeDb>,
    /// Read on first use: it parses every desktop file on the system.
    apps: Option<(AppIndex, MimeApps)>,
    /// Desktop file id of the terminal from the desktop settings.
    terminal: String,
}

impl Launcher {
    pub fn new(base: BaseDirs, env: Env, db: Arc<MimeDb>, terminal: String) -> Self {
        Self {
            base,
            env,
            db,
            apps: None,
            terminal,
        }
    }

    /// Take another environment, after the language changed: programs are
    /// listed and started in it.
    pub fn set_env(&mut self, env: Env) {
        self.env = env;
        self.apps = None;
    }

    fn index(&mut self) -> &(AppIndex, MimeApps) {
        let (base, env) = (&self.base, &self.env);
        let pair = self
            .apps
            .get_or_insert_with(|| (AppIndex::load(base, env), MimeApps::load(base, env)));
        pair
    }

    /// Rereads the associations, after the user picked a new default.
    fn reload_assoc(&mut self) {
        if let Some((_, assoc)) = &mut self.apps {
            *assoc = MimeApps::load(&self.base, &self.env);
        }
    }

    /// The default application for a type.
    pub fn default_app(&mut self, mime: &str) -> Option<AppChoice> {
        let db = self.db.clone();
        let (apps, assoc) = self.index();
        assoc.default_app(mime, &db, apps).map(choice)
    }

    /// Applications that can open a type, the default first.
    pub fn candidates(&mut self, mime: &str) -> Vec<AppChoice> {
        let db = self.db.clone();
        let (apps, assoc) = self.index();
        assoc
            .open_with(mime, &db, apps)
            .into_iter()
            .map(choice)
            .collect()
    }

    /// Every visible application, for "Andere Anwendung".
    pub fn all_apps(&mut self) -> Vec<AppChoice> {
        let env = self.env.clone();
        let (apps, _) = self.index();
        let mut v: Vec<AppChoice> = apps
            .all()
            .iter()
            .filter(|e| e.is_visible(&env) && e.exec.is_some())
            .map(choice)
            .collect();
        v.sort_by_key(|a| a.name.to_lowercase());
        v.dedup_by(|a, b| a.id == b.id);
        v
    }

    /// Opens each file with the default application of its type; files of
    /// one application go to it together.
    pub fn open(&mut self, files: &[(PathBuf, String)]) -> Opened {
        let mut by_app: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
        let mut unhandled: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
        for (path, mime) in files {
            match self.default_app(mime) {
                Some(app) => by_app.entry(app.id).or_default().push(path.clone()),
                None => unhandled
                    .entry(mime.clone())
                    .or_default()
                    .push(path.clone()),
            }
        }
        let mut out = Opened {
            unhandled: unhandled.into_iter().collect(),
            errors: Vec::new(),
        };
        for (id, paths) in by_app {
            if let Err(e) = self.open_with(&id, &paths) {
                out.errors.push(e);
            }
        }
        out
    }

    /// Opens files with a chosen application.
    pub fn open_with(&mut self, app_id: &str, files: &[PathBuf]) -> Result<(), String> {
        let options = self.options();
        let env = self.env.clone();
        let (apps, _) = self.index();
        let entry = apps
            .get(app_id)
            .ok_or_else(|| text::err_app_gone().to_owned())?;
        pinkstar_files::props::open_with(entry, files, &env, &options)
            .map(|_| ())
            .map_err(|e| errors::launch_text(&e))
    }

    /// Makes `app_id` the default for `mime`.
    pub fn set_default(&mut self, mime: &str, app_id: &str) -> Result<(), String> {
        let mut assoc = MimeApps::load(&self.base, &self.env);
        assoc
            .set_default(mime, app_id)
            .map_err(|e| errors::io_text(&e))?;
        self.reload_assoc();
        Ok(())
    }

    /// Programs for the command line run in the terminal of the settings.
    fn options(&mut self) -> LaunchOptions {
        let id = self.terminal.clone();
        let (apps, _) = self.index();
        LaunchOptions {
            terminal: apps.get(&id).and_then(terminal_of),
            activation_token: None,
        }
    }

    /// Starts the terminal of the desktop settings in `dir`.
    pub fn open_terminal(&mut self, dir: &Path) -> Result<(), String> {
        let id = self.terminal.clone();
        let options = self.options();
        let env = self.env.clone();
        let (apps, _) = self.index();
        let entry = apps
            .get(&id)
            .ok_or_else(|| text::err_no_terminal().to_owned())?;
        let cmds = commands_for_entry(entry, None, &[], &options, &env)
            .map_err(|e| errors::launch_text(&e))?;
        for mut cmd in cmds {
            cmd.working_dir = Some(dir.to_path_buf());
            spawn_detached(&cmd).map_err(|e| errors::launch_text(&e))?;
        }
        Ok(())
    }
}

fn choice(e: &pinkstar_xdg::DesktopEntry) -> AppChoice {
    AppChoice {
        id: e.id.clone().unwrap_or_else(|| {
            e.path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        }),
        name: e.name.clone(),
        icon: e.icon.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A home with one application for plain text and one terminal.
    fn setup() -> (tempfile::TempDir, Launcher) {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let root = tmp.path();
        let apps = root.join("data/applications");
        fs::create_dir_all(&apps).unwrap_or_else(|e| panic!("{e}"));
        fs::write(
            apps.join("editor.desktop"),
            "[Desktop Entry]\nType=Application\nName=Editor\nExec=true %F\nMimeType=text/plain;\n",
        )
        .unwrap_or_else(|e| panic!("{e}"));
        fs::write(
            apps.join("term.desktop"),
            "[Desktop Entry]\nType=Application\nName=Terminal\nExec=true\n",
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let env = Env::from_pairs([
            ("HOME", root.to_string_lossy().into_owned()),
            (
                "XDG_DATA_HOME",
                root.join("data").to_string_lossy().into_owned(),
            ),
            (
                "XDG_DATA_DIRS",
                root.join("none").to_string_lossy().into_owned(),
            ),
            (
                "XDG_CONFIG_HOME",
                root.join("config").to_string_lossy().into_owned(),
            ),
            (
                "XDG_CONFIG_DIRS",
                root.join("none").to_string_lossy().into_owned(),
            ),
            ("PATH", "/usr/bin:/bin".to_owned()),
        ]);
        let base = BaseDirs::from_env(&env);
        let l = Launcher::new(
            base,
            env,
            Arc::new(MimeDb::default()),
            "term.desktop".into(),
        );
        (tmp, l)
    }

    #[test]
    fn finds_and_sets_defaults() {
        let (_tmp, mut l) = setup();
        let c = l.candidates("text/plain");
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].name, "Editor");
        assert!(l.default_app("image/png").is_none());
        l.set_default("image/png", "editor.desktop")
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            l.default_app("image/png").map(|a| a.id),
            Some("editor.desktop".to_owned())
        );
        assert!(l.all_apps().len() >= 2);
    }

    #[test]
    fn opening_splits_unhandled_types() {
        let (tmp, mut l) = setup();
        let a = tmp.path().join("a.txt");
        let b = tmp.path().join("b.bin");
        let out = l.open(&[
            (a, "text/plain".into()),
            (b.clone(), "application/x-unbekannt".into()),
        ]);
        assert!(out.errors.is_empty(), "{:?}", out.errors);
        assert_eq!(
            out.unhandled,
            vec![("application/x-unbekannt".to_owned(), vec![b])]
        );
    }

    #[test]
    fn terminal_needs_an_installed_entry() {
        let (tmp, mut l) = setup();
        assert!(l.open_terminal(tmp.path()).is_ok());
        l.terminal = "fehlt.desktop".into();
        assert!(l.open_terminal(tmp.path()).is_err());
    }
}
