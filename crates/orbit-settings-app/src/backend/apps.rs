// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Installed applications and the current default for each role.
//!
//! Defaults go to the user's `mimeapps.list`; the terminal, which no MIME
//! type describes, goes to `desktop.toml`. File manager and editor are
//! written to both, so the shell's "open folder" and "edit" use the same
//! application as a double click in the file manager.

use std::collections::HashMap;
use std::path::PathBuf;

use orbit_i18n::tr;
use orbit_settings::{language, DesktopSettings};
use orbit_xdg::launch::commands_for_entry;
use orbit_xdg::{AppIndex, BaseDirs, DesktopEntry, Env, LaunchOptions, MimeApps, MimeDb};

use crate::files::Files;
use crate::model::defaults::{App, Kind};

enum Store {
    Real(Box<Real>),
    /// Changed types of the demo.
    Memory(HashMap<String, String>),
}

struct Real {
    mimeapps: MimeApps,
    index: AppIndex,
    db: MimeDb,
}

/// Types that are files somebody opens, unlike addresses and folders.
fn is_file_type(mime: &str) -> bool {
    !mime.starts_with("x-scheme-handler/")
        && !mime.starts_with("inode/")
        && !mime.starts_with("x-content/")
        && !mime.ends_with("/*")
        && mime.contains('/')
}

/// A type of files and the programs that open it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileType {
    pub mime: String,
    /// Endings without the dot; empty for types known by their content only.
    pub endings: Vec<String>,
    /// IDs and names of the programs, the current one first.
    pub programs: Vec<(String, String)>,
}

pub struct Apps {
    pub list: Vec<App>,
    current: HashMap<Kind, String>,
    store: Store,
    /// The desktop files behind `list`; empty in the demo.
    entries: HashMap<String, DesktopEntry>,
}

fn from_entry(e: &orbit_xdg::DesktopEntry) -> Option<App> {
    Some(App {
        id: e.id.clone()?,
        name: e.name.clone(),
        icon: e.icon.clone(),
        categories: e.categories.clone(),
        mime_types: e.mime_types.clone(),
    })
}

impl Apps {
    /// Applications and defaults of this user.
    pub fn load(files: &Files) -> Apps {
        let base = BaseDirs::from_process();
        let env = language::environment(&orbit_settings::Store::from_base(&base));
        let index = AppIndex::load(&base, &env);
        let mimeapps = MimeApps::load(&base, &env);
        let db = MimeDb::load(&base);
        let list: Vec<App> = index
            .all()
            .iter()
            .filter(|e| !e.hidden && e.is_launchable())
            .filter_map(from_entry)
            .collect();
        let mut current = HashMap::new();
        for kind in Kind::ALL {
            if let Some(t) = kind.primary() {
                if let Some(id) = mimeapps
                    .default_app(t, &db, &index)
                    .and_then(|e| e.id.clone())
                {
                    current.insert(kind, id);
                }
            }
        }
        let terminal = files.load::<DesktopSettings>().default_apps.terminal;
        if !terminal.is_empty() {
            current.insert(Kind::Terminal, terminal);
        }
        Apps {
            list,
            current,
            entries: index
                .all()
                .iter()
                .filter_map(|e| Some((e.id.clone()?, e.clone())))
                .collect(),
            store: Store::Real(Box::new(Real {
                mimeapps,
                index,
                db,
            })),
        }
    }

    /// A fixed set for `--demo` and tests; changes stay in memory.
    pub fn memory(list: Vec<App>, current: &[(Kind, &str)]) -> Apps {
        Apps {
            list,
            current: current
                .iter()
                .map(|(k, id)| (*k, (*id).to_owned()))
                .collect(),
            store: Store::Memory(HashMap::new()),
            entries: HashMap::new(),
        }
    }

    /// Desktop file ID of the current default.
    pub fn current(&self, kind: Kind) -> Option<&str> {
        self.current.get(&kind).map(String::as_str)
    }

    /// The programs the start menu offers, without services and helpers.
    pub fn in_menu(&self) -> impl Iterator<Item = &App> {
        let hidden = |id: &str| self.entries.get(id).is_some_and(|e| e.no_display);
        self.list.iter().filter(move |a| !hidden(&a.id))
    }

    /// The desktop file of a program.
    pub fn path(&self, id: &str) -> Option<PathBuf> {
        self.entries.get(id).map(|e| e.path.clone())
    }

    /// The command that starts a program, with its terminal if it needs one.
    pub fn command(&self, id: &str) -> Option<Vec<String>> {
        let Some(entry) = self.entries.get(id) else {
            let known = self.list.iter().any(|a| a.id == id);
            return known.then(|| vec![id.trim_end_matches(".desktop").to_owned()]);
        };
        let env = Env::from_process();
        let options = LaunchOptions::default();
        let commands = commands_for_entry(entry, None, &[], &options, &env).ok()?;
        let first = commands.into_iter().next()?;
        Some(std::iter::once(first.program).chain(first.args).collect())
    }

    pub fn candidates(&self, kind: Kind) -> Vec<&App> {
        kind.candidates(&self.list)
    }

    pub fn set(&mut self, kind: Kind, id: &str, files: &Files) -> Result<(), String> {
        let app = self
            .list
            .iter()
            .find(|a| a.id == id)
            .ok_or_else(|| tr!("{id} ist nicht installiert", id = id))?;
        if let Store::Real(real) = &mut self.store {
            for t in kind.types_for(app) {
                real.mimeapps
                    .set_default(t, id)
                    .map_err(|e| tr!("mimeapps.list nicht gespeichert: {e}", e = e))?;
            }
        }
        self.chosen(kind, id, files)
    }

    /// Note the new default of a role, also where the shell looks for it.
    fn chosen(&mut self, kind: Kind, id: &str, files: &Files) -> Result<(), String> {
        if matches!(kind, Kind::Terminal | Kind::Files | Kind::Editor) {
            files.update::<DesktopSettings>(|d| match kind {
                Kind::Terminal => d.default_apps.terminal = id.to_owned(),
                Kind::Files => d.default_apps.file_manager = id.to_owned(),
                _ => d.default_apps.editor = id.to_owned(),
            })?;
        }
        self.current.insert(kind, id.to_owned());
        Ok(())
    }

    /// Programs that name types of files they open, by name.
    pub fn with_file_types(&self) -> Vec<&App> {
        let mut out: Vec<&App> = self
            .in_menu()
            .filter(|a| a.mime_types.iter().any(|t| is_file_type(t)))
            .collect();
        out.sort_by_key(|a| a.name.to_lowercase());
        out
    }

    /// The types of files program `id` names, by ending.
    pub fn file_types(&self, id: &str) -> Vec<FileType> {
        let Some(app) = self.list.iter().find(|a| a.id == id) else {
            return Vec::new();
        };
        let mut out: Vec<FileType> = Vec::new();
        for mime in app.mime_types.iter().filter(|t| is_file_type(t)) {
            let mut found = self.file_type(mime);
            // It may name the type by an alias the database resolves.
            if !found.programs.iter().any(|(p, _)| p == id) {
                found.programs.push((app.id.clone(), app.name.clone()));
            }
            // Aliases of one type would be the same row again.
            if !out.iter().any(|t| t.mime == found.mime) {
                out.push(found);
            }
        }
        out.sort_by(|a, b| {
            let key = |t: &FileType| (t.endings.is_empty(), t.endings.first().cloned());
            key(a).cmp(&key(b)).then_with(|| a.mime.cmp(&b.mime))
        });
        out
    }

    fn file_type(&self, mime: &str) -> FileType {
        match &self.store {
            Store::Real(real) => {
                let mime = real.db.unalias(mime);
                FileType {
                    mime: mime.to_owned(),
                    endings: real.db.extensions(mime),
                    programs: real
                        .mimeapps
                        .open_with(mime, &real.db, &real.index)
                        .into_iter()
                        .filter_map(|e| Some((e.id.clone()?, e.name.clone())))
                        .collect(),
                }
            }
            Store::Memory(changed) => {
                let mut programs: Vec<(String, String)> = self
                    .list
                    .iter()
                    .filter(|a| a.mime_types.iter().any(|t| t == mime))
                    .map(|a| (a.id.clone(), a.name.clone()))
                    .collect();
                if let Some(id) = changed.get(mime) {
                    programs.sort_by_key(|(p, _)| p != id);
                }
                FileType {
                    mime: mime.to_owned(),
                    endings: mime
                        .rsplit('/')
                        .next()
                        .map(str::to_owned)
                        .into_iter()
                        .collect(),
                    programs,
                }
            }
        }
    }

    /// Open files of one type with program `id`; other types stay as they
    /// are.
    pub fn set_type(&mut self, mime: &str, id: &str, files: &Files) -> Result<(), String> {
        if !self.list.iter().any(|a| a.id == id) {
            return Err(tr!("{id} ist nicht installiert", id = id));
        }
        match &mut self.store {
            Store::Real(real) => real
                .mimeapps
                .set_default(mime, id)
                .map_err(|e| tr!("mimeapps.list nicht gespeichert: {e}", e = e))?,
            Store::Memory(changed) => {
                changed.insert(mime.to_owned(), id.to_owned());
            }
        }
        // The type may be the one that stands for a role.
        match Kind::ALL.into_iter().find(|k| k.primary() == Some(mime)) {
            Some(kind) => self.chosen(kind, id, files),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, categories: &[&str], types: &[&str]) -> App {
        App {
            id: id.into(),
            name: id.trim_end_matches(".desktop").into(),
            icon: None,
            categories: categories.iter().map(|s| s.to_string()).collect(),
            mime_types: types.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn one_type_changes_without_the_others() {
        let files = Files::memory();
        let mut apps = Apps::memory(
            vec![
                app(
                    "a.desktop",
                    &[],
                    &["image/png", "image/jpeg", "inode/directory"],
                ),
                app("b.desktop", &[], &["image/png", "image/jpeg", "text/plain"]),
                app("c.desktop", &[], &["x-scheme-handler/http"]),
            ],
            &[(Kind::Images, "a.desktop")],
        );
        let names: Vec<&str> = apps
            .with_file_types()
            .iter()
            .map(|a| a.id.as_str())
            .collect();
        assert_eq!(names, ["a.desktop", "b.desktop"]);
        let first = |apps: &Apps, mime: &str| {
            let types = apps.file_types("a.desktop");
            let t = types.iter().find(|t| t.mime == mime);
            t.and_then(|t| t.programs.first().map(|p| p.0.clone()))
        };
        assert_eq!(apps.file_types("a.desktop").len(), 2);
        apps.set_type("image/jpeg", "b.desktop", &files)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(first(&apps, "image/jpeg").as_deref(), Some("b.desktop"));
        assert_eq!(first(&apps, "image/png").as_deref(), Some("a.desktop"));
        assert_eq!(apps.current(Kind::Images), Some("a.desktop"));
        // PNG stands for pictures, plain text for the editor of the shell.
        apps.set_type("image/png", "b.desktop", &files)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(apps.current(Kind::Images), Some("b.desktop"));
        apps.set_type("text/plain", "b.desktop", &files)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            files.load::<DesktopSettings>().default_apps.editor,
            "b.desktop"
        );
        assert!(apps.set_type("image/png", "fehlt.desktop", &files).is_err());
    }

    #[test]
    fn memory_store_mirrors_the_terminal_into_desktop_toml() {
        let files = Files::memory();
        let mut apps = Apps::memory(
            vec![
                app("foot.desktop", &["TerminalEmulator"], &[]),
                app("term.desktop", &["TerminalEmulator"], &[]),
                app("edit.desktop", &[], &["text/plain"]),
            ],
            &[(Kind::Terminal, "foot.desktop")],
        );
        assert_eq!(apps.current(Kind::Terminal), Some("foot.desktop"));
        assert_eq!(apps.candidates(Kind::Terminal).len(), 2);
        apps.set(Kind::Terminal, "term.desktop", &files)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(apps.current(Kind::Terminal), Some("term.desktop"));
        assert_eq!(
            files.load::<DesktopSettings>().default_apps.terminal,
            "term.desktop"
        );
        apps.set(Kind::Editor, "edit.desktop", &files)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            files.load::<DesktopSettings>().default_apps.editor,
            "edit.desktop"
        );
        assert!(apps.set(Kind::Mail, "fehlt.desktop", &files).is_err());
    }
}
