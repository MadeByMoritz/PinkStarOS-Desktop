// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `[search]` of `desktop.toml`: what the search of the start menu finds
//! besides programs. Everything it looks at is on this machine.

use std::path::{Path, PathBuf};

use orbit_i18n::mark;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Search {
    /// Pages and rows of the settings.
    pub settings: bool,
    /// Files and folders by their name.
    pub files: bool,
    /// Where files are looked for; `~` is the home folder.
    pub folders: Vec<String>,
}

impl Default for Search {
    fn default() -> Self {
        Self {
            settings: true,
            files: true,
            folders: vec!["~".into()],
        }
    }
}

fn expand(folder: &str, home: &Path) -> Option<PathBuf> {
    let path = match folder.strip_prefix('~') {
        Some("") => home.to_path_buf(),
        Some(rest) => home.join(rest.strip_prefix('/')?),
        None => PathBuf::from(folder),
    };
    path.is_absolute().then_some(path)
}

impl Search {
    /// The folders to look in; one inside another is searched only once.
    pub fn paths(&self, home: &Path) -> Vec<PathBuf> {
        let all: Vec<PathBuf> = self
            .folders
            .iter()
            .filter_map(|f| expand(f.trim(), home))
            .collect();
        let mut out: Vec<PathBuf> = Vec::new();
        for p in &all {
            let inside = all.iter().any(|o| p != o && p.starts_with(o));
            if !inside && !out.contains(p) {
                out.push(p.clone());
            }
        }
        out
    }

    /// How a folder is written down, below the home folder with `~`.
    pub fn spelled(folder: &Path, home: &Path) -> String {
        match folder.strip_prefix(home) {
            Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => folder.display().to_string(),
        }
    }

    pub(crate) fn validate(&mut self, notes: &mut Vec<String>) {
        self.folders.retain(|f| {
            let good = expand(f.trim(), Path::new("/")).is_some();
            if !good {
                notes.push(format!("search.folders: '{f}' is not a full path, ignored"));
            }
            good
        });
    }
}

pub(crate) const SEARCH_DOCS: &[(&str, &str)] = &[
    (
        "settings",
        mark("Die Suche im Startmenü findet auch Einstellungen."),
    ),
    (
        "files",
        mark("Die Suche im Startmenü findet auch Dateien und Ordner nach ihrem Namen."),
    ),
    (
        "folders",
        mark("Ordner, in denen Dateien gesucht werden; ~ ist der persönliche Ordner."),
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn search(folders: &[&str]) -> Search {
        Search {
            folders: folders.iter().map(|f| (*f).to_owned()).collect(),
            ..Search::default()
        }
    }

    #[test]
    fn folders_are_searched_once() {
        let home = Path::new("/home/m");
        assert_eq!(Search::default().paths(home), [home]);
        let s = search(&["~/Bilder", "/srv/data", "~", "/srv/data", "~/Bilder/2026"]);
        assert_eq!(s.paths(home), [Path::new("/srv/data"), home]);
        // Names that only begin alike are no folders inside.
        let s = search(&["/srv/a", "/srv/ab"]);
        assert_eq!(s.paths(home).len(), 2);
    }

    #[test]
    fn folders_are_written_the_way_they_are_read() {
        let home = Path::new("/home/m");
        for p in ["/home/m", "/home/m/Bilder/Neu", "/srv/data"] {
            let text = Search::spelled(Path::new(p), home);
            assert_eq!(search(&[&text]).paths(home), [Path::new(p)], "{text}");
        }
    }

    #[test]
    fn what_is_no_path_is_left_out() {
        let mut s = search(&["Bilder", "~m/x", "", "~/ok"]);
        let mut notes = Vec::new();
        s.validate(&mut notes);
        assert_eq!(s.folders, ["~/ok"]);
        assert_eq!(notes.len(), 3);
    }
}
