// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Where a tab is: a folder or the trash. Parsing the address bar, the
//! breadcrumb segments, titles and path completion.

use crate::text;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

use pinkstar_xdg::uri::{path_to_uri, uri_to_path};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    Dir(PathBuf),
    Trash,
}

impl Location {
    pub fn dir(&self) -> Option<&Path> {
        match self {
            Location::Dir(p) => Some(p),
            Location::Trash => None,
        }
    }

    pub fn is_trash(&self) -> bool {
        matches!(self, Location::Trash)
    }

    /// Text for the address field.
    pub fn address(&self) -> String {
        match self {
            Location::Dir(p) => p.to_string_lossy().into_owned(),
            Location::Trash => "trash:///".to_owned(),
        }
    }

    /// URI for the state file and other programs.
    pub fn uri(&self) -> Option<String> {
        match self {
            Location::Dir(p) => path_to_uri(p),
            Location::Trash => Some("trash:///".to_owned()),
        }
    }

    /// Short name for the tab and the window title.
    pub fn title(&self, home: &Path) -> String {
        match self {
            Location::Trash => text::trash().to_owned(),
            Location::Dir(p) if p == home => text::home().to_owned(),
            Location::Dir(p) => match p.file_name() {
                Some(n) => n.to_string_lossy().into_owned(),
                None => text::filesystem().to_owned(),
            },
        }
    }

    /// Icon of the location as a whole.
    pub fn icon(&self, home: &Path) -> &'static str {
        match self {
            Location::Trash => "user-trash",
            Location::Dir(p) if p == home => "user-home",
            Location::Dir(p) if p.parent().is_none() => "drive-harddisk",
            Location::Dir(_) => "folder",
        }
    }

    /// The folder above, if there is one.
    pub fn parent(&self) -> Option<Location> {
        match self {
            Location::Dir(p) => p.parent().map(|p| Location::Dir(p.to_path_buf())),
            Location::Trash => None,
        }
    }
}

/// Removes `.` and resolves `..` without touching the disk, so a path the
/// user typed does not depend on symlinks for going up.
pub fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::from("/");
    for c in path.components() {
        match c {
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(n) => out.push(n),
        }
    }
    out
}

/// What the user typed into the address bar, relative to `cwd`.
pub fn parse(input: &str, cwd: &Path, home: &Path) -> Option<Location> {
    let text = input.trim();
    if text.is_empty() {
        return None;
    }
    if matches!(text, "trash:" | "trash:/" | "trash://" | "trash:///") {
        return Some(Location::Trash);
    }
    let path = if text.starts_with("file:") {
        uri_to_path(text)?
    } else if text == "~" {
        home.to_path_buf()
    } else if let Some(rest) = text.strip_prefix("~/") {
        home.join(rest)
    } else if text.starts_with('/') {
        PathBuf::from(text)
    } else if text.contains("://") {
        // Remote locations need a VFS this file manager does not have.
        return None;
    } else {
        cwd.join(text)
    };
    Some(Location::Dir(normalize(&path)))
}

/// One button of the breadcrumb bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crumb {
    pub label: String,
    pub location: Location,
}

/// The segments from the root (or the home folder) to `loc`.
pub fn crumbs(loc: &Location, home: &Path) -> Vec<Crumb> {
    let Location::Dir(path) = loc else {
        return vec![Crumb {
            label: text::trash().to_owned(),
            location: Location::Trash,
        }];
    };
    let (mut cur, rest, first) = match path.strip_prefix(home) {
        Ok(rest) if home != Path::new("/") => (home.to_path_buf(), rest, text::home()),
        _ => (
            PathBuf::from("/"),
            path.strip_prefix("/").unwrap_or(path),
            text::filesystem(),
        ),
    };
    let mut out = vec![Crumb {
        label: first.to_owned(),
        location: Location::Dir(cur.clone()),
    }];
    for c in rest.components() {
        if let Component::Normal(n) = c {
            cur.push(n);
            out.push(Crumb {
                label: n.to_string_lossy().into_owned(),
                location: Location::Dir(cur.clone()),
            });
        }
    }
    out
}

/// Completions of a partly typed folder path: the full texts to offer and
/// the longest common prefix of them. `list` returns the subfolder names
/// of a folder.
pub fn complete(
    input: &str,
    cwd: &Path,
    home: &Path,
    list: impl FnOnce(&Path) -> Vec<OsString>,
) -> (Vec<String>, String) {
    let (dir_text, prefix) = match input.rfind('/') {
        Some(i) => (&input[..=i], &input[i + 1..]),
        None => ("", input),
    };
    let dir = if dir_text.is_empty() {
        cwd.to_path_buf()
    } else {
        match parse(dir_text, cwd, home) {
            Some(Location::Dir(d)) => d,
            _ => return (Vec::new(), input.to_owned()),
        }
    };
    let show_hidden = prefix.starts_with('.');
    let mut names: Vec<String> = list(&dir)
        .into_iter()
        .filter_map(|n| n.into_string().ok())
        .filter(|n| show_hidden || !n.starts_with('.'))
        .collect();
    let exact: Vec<String> = names
        .iter()
        .filter(|n| n.starts_with(prefix))
        .cloned()
        .collect();
    if exact.is_empty() {
        let lower = prefix.to_lowercase();
        names.retain(|n| n.to_lowercase().starts_with(&lower));
    } else {
        names = exact;
    }
    names.sort_by(|a, b| pinkstar_kit::widgets::natural_cmp(a, b));
    let texts: Vec<String> = names.iter().map(|n| format!("{dir_text}{n}/")).collect();
    let common = match texts.split_first() {
        None => input.to_owned(),
        Some((first, rest)) => {
            let mut len = first.len();
            for t in rest {
                len = first
                    .char_indices()
                    .zip(t.chars())
                    .take_while(|((_, a), b)| a == b)
                    .map(|((i, a), _)| i + a.len_utf8())
                    .last()
                    .unwrap_or(0)
                    .min(len);
            }
            first[..len].to_owned()
        }
    };
    // Never shorten what was typed: with a case-insensitive match the
    // common prefix may be shorter than the input.
    let common = if common.len() < input.len() {
        input.to_owned()
    } else {
        common
    };
    (texts, common)
}

/// Subfolder names of `dir`, for completion.
pub fn subfolders(dir: &Path) -> Vec<OsString> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    rd.filter_map(Result::ok)
        .filter(|e| std::fs::metadata(e.path()).is_ok_and(|m| m.is_dir()))
        .map(|e| e.file_name())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> PathBuf {
        PathBuf::from("/home/nutzer")
    }

    #[test]
    fn parses_paths_uris_and_tilde() {
        let cwd = Path::new("/home/nutzer/Dokumente");
        let h = home();
        let dir = |s: &str| Some(Location::Dir(PathBuf::from(s)));
        assert_eq!(parse("~", cwd, &h), dir("/home/nutzer"));
        assert_eq!(parse("~/Bilder/", cwd, &h), dir("/home/nutzer/Bilder"));
        assert_eq!(parse("/usr/./share/../lib", cwd, &h), dir("/usr/lib"));
        assert_eq!(
            parse("Briefe", cwd, &h),
            dir("/home/nutzer/Dokumente/Briefe")
        );
        assert_eq!(parse("..", cwd, &h), dir("/home/nutzer"));
        assert_eq!(parse("file:///tmp/a%20b", cwd, &h), dir("/tmp/a b"));
        assert_eq!(parse("trash:///", cwd, &h), Some(Location::Trash));
        assert_eq!(parse("  ", cwd, &h), None);
        assert_eq!(parse("sftp://server/x", cwd, &h), None);
        assert_eq!(parse("/../..", cwd, &h), dir("/"));
    }

    #[test]
    fn titles_and_parents() {
        let h = home();
        assert_eq!(Location::Dir(h.clone()).title(&h), "Persönlicher Ordner");
        assert_eq!(Location::Dir("/".into()).title(&h), "Dateisystem");
        assert_eq!(Location::Dir("/usr/lib".into()).title(&h), "lib");
        assert_eq!(Location::Trash.title(&h), "Papierkorb");
        assert_eq!(
            Location::Dir("/usr/lib".into()).parent(),
            Some(Location::Dir("/usr".into()))
        );
        assert_eq!(Location::Dir("/".into()).parent(), None);
        assert_eq!(Location::Trash.parent(), None);
        assert_eq!(Location::Trash.address(), "trash:///");
        assert_eq!(
            Location::Dir("/tmp/a b".into()).uri().as_deref(),
            Some("file:///tmp/a%20b")
        );
    }

    #[test]
    fn crumbs_start_at_home_or_root() {
        let h = home();
        let labels =
            |l: &Location| -> Vec<String> { crumbs(l, &h).into_iter().map(|c| c.label).collect() };
        assert_eq!(
            labels(&Location::Dir("/home/nutzer/Dokumente/Briefe".into())),
            ["Persönlicher Ordner", "Dokumente", "Briefe"]
        );
        assert_eq!(
            labels(&Location::Dir("/usr/share".into())),
            ["Dateisystem", "usr", "share"]
        );
        assert_eq!(labels(&Location::Dir("/".into())), ["Dateisystem"]);
        let c = crumbs(&Location::Dir("/home/nutzer/Musik".into()), &h);
        assert_eq!(c[1].location, Location::Dir("/home/nutzer/Musik".into()));
        assert_eq!(labels(&Location::Trash), ["Papierkorb"]);
    }

    fn fake(dir: &Path) -> Vec<OsString> {
        match dir.to_str() {
            Some("/home/nutzer") => ["Dokumente", "Downloads", "Bilder", ".config"]
                .map(OsString::from)
                .to_vec(),
            Some("/home/nutzer/Dokumente") => vec![OsString::from("Briefe")],
            _ => Vec::new(),
        }
    }

    #[test]
    fn completes_folders_with_a_common_prefix() {
        let h = home();
        let cwd = Path::new("/home/nutzer/Dokumente");
        let (all, common) = complete("~/Do", cwd, &h, fake);
        assert_eq!(all, ["~/Dokumente/", "~/Downloads/"]);
        assert_eq!(common, "~/Do");
        let (one, common) = complete("~/bi", cwd, &h, fake);
        assert_eq!(one, ["~/Bilder/"]);
        assert_eq!(common, "~/Bilder/");
        let (hidden, _) = complete("~/.c", cwd, &h, fake);
        assert_eq!(hidden, ["~/.config/"]);
        let (rel, common) = complete("Br", cwd, &h, fake);
        assert_eq!(rel, ["Briefe/"]);
        assert_eq!(common, "Briefe/");
        let (none, common) = complete("~/xyz", cwd, &h, fake);
        assert!(none.is_empty());
        assert_eq!(common, "~/xyz");
    }

    #[test]
    fn lists_real_subfolders() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        std::fs::create_dir(dir.path().join("eins")).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(dir.path().join("datei"), b"").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(subfolders(dir.path()), [OsString::from("eins")]);
    }
}
