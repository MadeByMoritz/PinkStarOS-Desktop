// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `session.toml`: compositor command and the shell parts to supervise.
//!
//! Looked up in `$XDG_CONFIG_HOME/pinkstaros/` and then in the
//! `pinkstaros/` folder of every `$XDG_CONFIG_DIRS` entry; the first file
//! found is used. Without a file the built-in list applies. A broken file
//! means the built-in list and a warning, never a session that fails.

use std::path::{Path, PathBuf};

use orbit_xdg::BaseDirs;
use serde::Deserialize;

use crate::supervise::Restart;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartConfig {
    pub name: String,
    pub command: Vec<String>,
    #[serde(default)]
    pub restart: Restart,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SessionConfig {
    pub version: i64,
    /// The compositor; the session ends with it.
    pub compositor: Vec<String>,
    /// Shell parts, started in this order once the compositor runs.
    #[serde(rename = "part")]
    pub parts: Vec<PartConfig>,
    /// Start the XDG autostart entries.
    pub autostart: bool,
}

impl Default for SessionConfig {
    fn default() -> Self {
        let part = |name: &str, program: &str| PartConfig {
            name: name.into(),
            command: vec![program.into()],
            restart: Restart::OnFailure,
        };
        Self {
            version: 1,
            compositor: vec!["orbit-comp".into()],
            parts: vec![
                part("panel", "orbit-panel"),
                part("notifications", "orbit-notifyd"),
                part("clipboard", "orbit-clipboard"),
                part("passwords", "orbit-polkit-agent"),
                part("drives", "orbit-automount"),
                PartConfig {
                    command: vec!["orbit-obex".into(), "receive".into()],
                    ..part("bluetooth-files", "")
                },
                part("timezone", "orbit-timezone"),
            ],
            autostart: true,
        }
    }
}

/// Parse a file's text; problems give the defaults plus a warning.
pub fn parse(text: &str) -> (SessionConfig, Option<String>) {
    match toml::from_str::<SessionConfig>(text) {
        Ok(c) if c.compositor.is_empty() => (
            SessionConfig {
                compositor: SessionConfig::default().compositor,
                ..c
            },
            Some("compositor is empty, using orbit-comp".into()),
        ),
        Ok(c) => match c
            .parts
            .iter()
            .find(|p| p.command.is_empty() || p.name.is_empty())
        {
            Some(bad) => (
                SessionConfig::default(),
                Some(format!(
                    "part '{}' has no command, using the built-in list",
                    bad.name
                )),
            ),
            None => (c, None),
        },
        Err(e) => (
            SessionConfig::default(),
            Some(format!(
                "cannot read session.toml, using defaults: {}",
                e.to_string().trim()
            )),
        ),
    }
}

/// The file that applies, if any.
pub fn find(base: &BaseDirs) -> Option<PathBuf> {
    std::iter::once(base.config_home.clone())
        .chain(base.config_dirs.iter().cloned())
        .map(|d| d.join("pinkstaros/session.toml"))
        .find(|p| p.is_file())
}

pub fn load(path: Option<&Path>) -> (SessionConfig, Option<String>) {
    match path {
        None => (SessionConfig::default(), None),
        Some(p) => match std::fs::read_to_string(p) {
            Ok(text) => parse(&text),
            Err(e) => (
                SessionConfig::default(),
                Some(format!("cannot read {}: {e}", p.display())),
            ),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_and_policies_are_read() {
        let (c, w) = parse(
            "version = 1\ncompositor = [\"orbit-comp\", \"--x\"]\nautostart = false\n[[part]]\nname = \"bar\"\ncommand = [\"bar\", \"-v\"]\nrestart = \"always\"\n",
        );
        assert_eq!(w, None);
        assert_eq!(
            c.compositor,
            vec!["orbit-comp".to_owned(), "--x".to_owned()]
        );
        assert!(!c.autostart);
        assert_eq!(c.parts.len(), 1);
        assert_eq!(c.parts[0].restart, Restart::Always);
    }

    #[test]
    fn broken_files_fall_back() {
        let (c, w) = parse("[[part]\n");
        assert_eq!(c, SessionConfig::default());
        assert!(w.is_some());
        let (c, w) = parse("[[part]]\nname = \"x\"\ncommand = []\n");
        assert_eq!(c, SessionConfig::default());
        assert!(w.is_some());
        let (c, _) = parse("compositor = []\n");
        assert_eq!(c.compositor, SessionConfig::default().compositor);
    }
}

#[cfg(test)]
mod packaged {
    use super::*;

    #[test]
    fn packaged_file_matches_the_defaults() {
        let (c, w) = parse(include_str!("../../../packaging/session/session.toml"));
        assert_eq!(w, None);
        assert_eq!(c, SessionConfig::default());
    }
}
