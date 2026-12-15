// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Wayland sessions from `wayland-sessions/*.desktop`.

use std::collections::BTreeMap;
use std::path::Path;

use pinkstar_auth::protocol::SessionEntry;
use pinkstar_xdg::desktop_entry::{expand_exec, ExecContext};
use pinkstar_xdg::keyfile::KeyFile;

/// A startable session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    /// Desktop file name without `.desktop`.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Comment.
    pub comment: String,
    /// Command line.
    pub command: Vec<String>,
    /// `DesktopNames`, joined with `:` for `XDG_CURRENT_DESKTOP`.
    pub desktop_names: Option<String>,
}

impl Session {
    /// The protocol form.
    pub fn entry(&self) -> SessionEntry {
        SessionEntry {
            id: self.id.clone(),
            name: self.name.clone(),
            comment: self.comment.clone(),
        }
    }
}

/// Parses one session file. `None` for hidden, broken or unusable entries.
pub fn parse_session(id: &str, data: &[u8], path: &Path) -> Option<Session> {
    let kf = KeyFile::parse_bytes(data).ok()?;
    let g = kf.group("Desktop Entry")?;
    if g.boolean("Hidden") == Some(true) || g.boolean("NoDisplay") == Some(true) {
        return None;
    }
    if let Some(t) = g.string("Type") {
        if t != "Application" {
            return None;
        }
    }
    let name = g.string("Name")?;
    let exec = g.string("Exec")?;
    let ctx = ExecContext {
        name: &name,
        icon: None,
        location: Some(path),
    };
    let command = expand_exec(&exec, &ctx, &[]).ok()?.into_iter().next()?;
    if command.is_empty() {
        return None;
    }
    let desktop_names = g
        .list("DesktopNames")
        .filter(|l| !l.is_empty())
        .map(|l| l.join(":"));
    Some(Session {
        id: id.to_owned(),
        name,
        comment: g.string("Comment").unwrap_or_default(),
        command,
        desktop_names,
    })
}

/// Sessions from the given directories; earlier directories win for the
/// same ID. Sorted by name.
pub fn load_sessions(dirs: &[impl AsRef<Path>]) -> Vec<Session> {
    let mut by_id: BTreeMap<String, Session> = BTreeMap::new();
    for dir in dirs {
        let Ok(rd) = std::fs::read_dir(dir.as_ref()) else {
            continue;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            let Some(id) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".desktop"))
            else {
                continue;
            };
            if by_id.contains_key(id) {
                continue;
            }
            let Ok(data) = std::fs::read(&path) else {
                continue;
            };
            match parse_session(id, &data, &path) {
                Some(s) => {
                    by_id.insert(id.to_owned(), s);
                }
                None => tracing::debug!(path = %path.display(), "skipping session file"),
            }
        }
    }
    let mut list: Vec<Session> = by_id.into_values().collect();
    list.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    list
}

/// The session whose command equals the configured default, if listed.
pub fn default_session_id(sessions: &[Session], default_command: &[String]) -> Option<String> {
    sessions
        .iter()
        .find(|s| s.command == default_command)
        .map(|s| s.id.clone())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    const FILE: &str = "[Desktop Entry]\nName=PinkStarOS\nComment=Desktop\nExec=pinkstar-session --x \"a b\"\nType=Application\nDesktopNames=PinkStarOS;Other;\n";

    #[test]
    fn parses_file() {
        let s = parse_session("pinkstar", FILE.as_bytes(), Path::new("/x.desktop")).unwrap();
        assert_eq!(s.command, ["pinkstar-session", "--x", "a b"]);
        assert_eq!(s.desktop_names.as_deref(), Some("PinkStarOS:Other"));
        assert_eq!(s.entry().comment, "Desktop");
    }

    #[test]
    fn skips_hidden_and_broken() {
        let hidden = format!("{FILE}Hidden=true\n");
        assert!(parse_session("x", hidden.as_bytes(), Path::new("/x")).is_none());
        assert!(parse_session("x", b"[Desktop Entry]\nName=X\n", Path::new("/x")).is_none());
        assert!(parse_session("x", b"garbage", Path::new("/x")).is_none());
    }

    #[test]
    fn loads_directories_with_precedence() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        std::fs::write(a.path().join("one.desktop"), FILE).unwrap();
        std::fs::write(
            b.path().join("one.desktop"),
            "[Desktop Entry]\nName=Shadowed\nExec=no\n",
        )
        .unwrap();
        std::fs::write(
            b.path().join("two.desktop"),
            "[Desktop Entry]\nName=Another\nExec=another\n",
        )
        .unwrap();
        std::fs::write(b.path().join("README"), "x").unwrap();
        let list = load_sessions(&[a.path(), b.path(), Path::new("/nonexistent")]);
        let names: Vec<&str> = list.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Another", "PinkStarOS"]);
        assert_eq!(
            default_session_id(&list, &["another".to_owned()]),
            Some("two".into())
        );
        assert_eq!(default_session_id(&list, &["nope".to_owned()]), None);
    }
}
