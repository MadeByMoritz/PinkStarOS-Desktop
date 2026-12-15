// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The run dialog: history and completion from the programs in `PATH` and
//! the names of installed applications.

use std::collections::BTreeSet;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// Entries kept in the history.
pub const HISTORY_MAX: usize = 50;

/// Executable file names in the directories of a `PATH` value.
pub fn path_programs(path: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for dir in std::env::split_paths(path) {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let executable = e
                .metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
            if executable {
                if let Some(name) = e.file_name().to_str() {
                    out.insert(name.to_owned());
                }
            }
        }
    }
    out
}

#[derive(Debug, Clone, Default)]
pub struct RunModel {
    history: Vec<String>,
    programs: BTreeSet<String>,
    /// Lower-case application name to desktop file ID.
    apps: Vec<(String, String)>,
    /// History browsing with Up and Down: index into `history`.
    cursor: Option<usize>,
}

/// What Enter in the dialog starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunTarget {
    /// An installed application by its name.
    App(String),
    /// A command line, split into words.
    Command(Vec<String>),
}

impl RunModel {
    pub fn new(
        history: Vec<String>,
        programs: BTreeSet<String>,
        apps: Vec<(String, String)>,
    ) -> Self {
        Self {
            history,
            programs,
            apps: apps
                .into_iter()
                .map(|(name, id)| (name.to_lowercase(), id))
                .collect(),
            cursor: None,
        }
    }

    pub fn history(&self) -> &[String] {
        &self.history
    }

    /// Candidates completing `input`: history first (newest first), then
    /// application names, then programs, without duplicates.
    pub fn completions(&self, input: &str, limit: usize) -> Vec<String> {
        let needle = input.trim_start().to_lowercase();
        if needle.is_empty() {
            return self.history.iter().take(limit).cloned().collect();
        }
        let mut out: Vec<String> = Vec::new();
        let mut add = |s: &str| {
            if s.to_lowercase().starts_with(&needle) && !out.iter().any(|o| o == s) {
                out.push(s.to_owned());
            }
        };
        for h in &self.history {
            add(h);
        }
        for (name, _) in &self.apps {
            add(name);
        }
        // Programs only complete the first word.
        if !needle.contains(' ') {
            for p in self.programs.range(needle.clone()..) {
                if !p.starts_with(&needle) {
                    break;
                }
                add(p);
            }
        }
        out.truncate(limit);
        out
    }

    /// Tab: the longest common prefix of all completions, or the input.
    pub fn complete(&self, input: &str) -> String {
        let all = self.completions(input, usize::MAX);
        let Some(first) = all.first() else {
            return input.to_owned();
        };
        let mut prefix = first.clone();
        for c in &all[1..] {
            let common = prefix
                .chars()
                .zip(c.chars())
                .take_while(|(a, b)| a.to_lowercase().eq(b.to_lowercase()))
                .count();
            prefix = prefix.chars().take(common).collect();
        }
        if prefix.chars().count() > input.chars().count() {
            prefix
        } else {
            input.to_owned()
        }
    }

    /// Up (`older = true`) and Down through the history.
    pub fn browse(&mut self, older: bool) -> Option<String> {
        if self.history.is_empty() {
            return None;
        }
        let next = match (self.cursor, older) {
            (None, true) => Some(0),
            (None, false) => None,
            (Some(i), true) => Some((i + 1).min(self.history.len() - 1)),
            (Some(0), false) => None,
            (Some(i), false) => Some(i - 1),
        };
        self.cursor = next;
        Some(next.map_or_else(String::new, |i| self.history[i].clone()))
    }

    /// Decide what Enter starts; `None` for empty or unparsable input.
    pub fn target(&self, input: &str) -> Option<RunTarget> {
        let text = input.trim();
        if text.is_empty() {
            return None;
        }
        let lower = text.to_lowercase();
        if let Some((_, id)) = self.apps.iter().find(|(n, _)| *n == lower) {
            if !self.programs.contains(text) {
                return Some(RunTarget::App(id.clone()));
            }
        }
        let words = pinkstar_ipc::split_words(text).ok()?;
        (!words.is_empty()).then_some(RunTarget::Command(words))
    }

    /// Remember a started command, newest first.
    pub fn remember(&mut self, input: &str) {
        let text = input.trim();
        if text.is_empty() {
            return;
        }
        self.history.retain(|h| h != text);
        self.history.insert(0, text.to_owned());
        self.history.truncate(HISTORY_MAX);
        self.cursor = None;
    }
}

pub fn history_path(state_dir: &Path) -> PathBuf {
    state_dir.join("run-history")
}

/// One command per line, newest first.
pub fn load_history(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .map(|t| {
            t.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .take(HISTORY_MAX)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

pub fn save_history(path: &Path, history: &[String]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut text = history.join("\n");
    text.push('\n');
    pinkstar_settings::atomic::write_atomic(path, text.as_bytes())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn model() -> RunModel {
        let programs: BTreeSet<String> = ["firefox", "foot", "footclient", "free", "gimp"]
            .map(String::from)
            .into();
        RunModel::new(
            vec!["foot -e htop".into()],
            programs,
            vec![
                ("Firefox".into(), "firefox-esr.desktop".into()),
                ("Texteditor".into(), "gedit.desktop".into()),
            ],
        )
    }

    #[test]
    fn completes_from_history_apps_and_path() {
        let m = model();
        assert_eq!(
            m.completions("fo", 10),
            ["foot -e htop", "foot", "footclient"]
        );
        assert_eq!(m.completions("", 10), ["foot -e htop"]);
        assert_eq!(m.complete("foo"), "foot");
        assert_eq!(m.complete("gi"), "gimp");
        assert_eq!(m.complete("xyz"), "xyz");
        assert_eq!(m.completions("tex", 5), ["texteditor"]);
    }

    #[test]
    fn targets_prefer_programs_over_app_names() {
        let m = model();
        assert_eq!(
            m.target("texteditor"),
            Some(RunTarget::App("gedit.desktop".into()))
        );
        assert_eq!(
            m.target("firefox"),
            Some(RunTarget::Command(vec!["firefox".into()]))
        );
        assert_eq!(
            m.target("foot -e 'htop -d 5'"),
            Some(RunTarget::Command(vec![
                "foot".into(),
                "-e".into(),
                "htop -d 5".into()
            ]))
        );
        assert_eq!(m.target("   "), None);
        assert_eq!(m.target("echo 'offen"), None);
    }

    #[test]
    fn history_browses_and_persists() {
        let mut m = model();
        m.remember("gimp");
        m.remember("foot -e htop");
        assert_eq!(m.history(), ["foot -e htop", "gimp"]);
        assert_eq!(m.browse(true).as_deref(), Some("foot -e htop"));
        assert_eq!(m.browse(true).as_deref(), Some("gimp"));
        assert_eq!(m.browse(true).as_deref(), Some("gimp"));
        assert_eq!(m.browse(false).as_deref(), Some("foot -e htop"));
        assert_eq!(m.browse(false).as_deref(), Some(""));
        let dir = tempfile::tempdir().unwrap();
        let p = history_path(dir.path());
        save_history(&p, m.history()).unwrap();
        assert_eq!(load_history(&p), m.history());
    }

    #[test]
    fn finds_executables_in_path() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("hallo");
        std::fs::write(&exe, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(dir.path().join("daten"), "x").unwrap();
        let found = path_programs(&dir.path().to_string_lossy());
        assert!(found.contains("hallo"));
        assert!(!found.contains("daten"));
    }
}
