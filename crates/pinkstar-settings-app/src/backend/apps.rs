// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Installed applications and the current default for each role.
//!
//! Defaults go to the user's `mimeapps.list`; the terminal, which no MIME
//! type describes, goes to `desktop.toml`. File manager and editor are
//! written to both, so the shell's "open folder" and "edit" use the same
//! application as a double click in the file manager.

use std::collections::HashMap;

use pinkstar_i18n::tr;
use pinkstar_settings::{language, DesktopSettings};
use pinkstar_xdg::{AppIndex, BaseDirs, MimeApps, MimeDb};

use crate::files::Files;
use crate::model::defaults::{App, Kind};

enum Store {
    Real(MimeApps),
    Memory,
}

pub struct Apps {
    pub list: Vec<App>,
    current: HashMap<Kind, String>,
    store: Store,
}

fn from_entry(e: &pinkstar_xdg::DesktopEntry) -> Option<App> {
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
        let env = language::environment(&pinkstar_settings::Store::from_base(&base));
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
            store: Store::Real(mimeapps),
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
            store: Store::Memory,
        }
    }

    /// Desktop file ID of the current default.
    pub fn current(&self, kind: Kind) -> Option<&str> {
        self.current.get(&kind).map(String::as_str)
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
        if let Store::Real(mimeapps) = &mut self.store {
            for t in kind.types_for(app) {
                mimeapps
                    .set_default(t, id)
                    .map_err(|e| tr!("mimeapps.list nicht gespeichert: {e}", e = e))?;
            }
        }
        let mirror = matches!(kind, Kind::Terminal | Kind::Files | Kind::Editor);
        if mirror {
            files.update::<DesktopSettings>(|d| match kind {
                Kind::Terminal => d.default_apps.terminal = id.to_owned(),
                Kind::Files => d.default_apps.file_manager = id.to_owned(),
                _ => d.default_apps.editor = id.to_owned(),
            })?;
        }
        self.current.insert(kind, id.to_owned());
        Ok(())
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
