// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Folders shown to other computers through Samba. They stand in a file of
//! their own, which `smb.conf` reads; everything else in there belongs to
//! the administrator. Nobody gets in without the name and password of the
//! person who shares the folder, and Samba works with that person's rights.

use std::path::{Path, PathBuf};

/// Where the folders are written down.
pub const FILE: &str = "/etc/samba/pinkstaros.conf";
/// The line in `smb.conf` that brings them in.
const INCLUDE: &str = "include = /etc/samba/pinkstaros.conf";
/// Sections with a meaning of their own to Samba.
const TAKEN: [&str; 4] = ["global", "homes", "printers", "print$"];
const LONGEST: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Share {
    /// What other computers see.
    pub name: String,
    pub path: PathBuf,
    /// Who may sign in, and whose rights count.
    pub user: String,
    /// Others may change files, too.
    pub writable: bool,
}

/// Whether Samba and Windows accept a name, and the file stays readable.
pub fn good_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= LONGEST
        && name.trim() == name
        && !name
            .chars()
            .any(|c| c.is_control() || "%<>*?|/\\+=;:\",[]#$".contains(c))
        && !TAKEN.iter().any(|t| name.eq_ignore_ascii_case(t))
}

/// Whether a path can be written into the file: one line, without the signs
/// Samba replaces.
pub fn good_path(path: &Path) -> bool {
    path.is_absolute()
        && path.to_str().is_some_and(|p| {
            p.trim() == p
                && !p.ends_with('\\')
                && !p.chars().any(|c| c.is_control() || "%\"".contains(c))
        })
}

/// The folders in the text of [`FILE`].
pub fn read(text: &str) -> Vec<Share> {
    let mut out: Vec<Share> = Vec::new();
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            out.push(Share {
                name: name.to_owned(),
                path: PathBuf::new(),
                user: String::new(),
                writable: false,
            });
            continue;
        }
        let (Some(share), Some((key, value))) = (out.last_mut(), line.split_once('=')) else {
            continue;
        };
        match (key.trim(), value.trim()) {
            ("path", v) => share.path = PathBuf::from(v),
            ("valid users", v) => share.user = v.to_owned(),
            ("read only", v) => share.writable = v == "no",
            _ => {}
        }
    }
    out.retain(|s| !s.path.as_os_str().is_empty() && !s.user.is_empty());
    out
}

pub fn write(shares: &[Share]) -> String {
    let mut text = String::from("# Folders shared in the PinkStarOS settings.\n");
    for s in shares {
        text.push_str(&format!(
            "\n[{}]\npath = {}\nvalid users = {}\nread only = {}\nguest ok = no\n",
            s.name,
            s.path.display(),
            s.user,
            if s.writable { "no" } else { "yes" }
        ));
    }
    text
}

/// `smb.conf` with the file of the folders read in, or not. The line goes
/// to the end, since the sections in the file would swallow what follows.
pub fn with_include(conf: &str, wanted: bool) -> String {
    let mut text: String = conf
        .lines()
        .filter(|l| l.trim() != INCLUDE)
        .flat_map(|l| [l, "\n"])
        .collect();
    if wanted {
        text.push_str(INCLUDE);
        text.push('\n');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn share(name: &str, path: &str, writable: bool) -> Share {
        Share {
            name: name.into(),
            path: path.into(),
            user: "kim".into(),
            writable,
        }
    }

    #[test]
    fn folders_survive_the_file() {
        let all = [
            share("Bilder", "/home/kim/Meine Bilder", false),
            share("Übergabe", "/srv/a = b", true),
        ];
        assert_eq!(read(&write(&all)), all);
        assert!(read("").is_empty());
        assert!(read("path = /x\n[a]\nguest ok = yes\n").is_empty());
    }

    #[test]
    fn names_and_paths_cannot_break_out() {
        for good in ["Bilder", "Meine Bilder", "Übergabe-2"] {
            assert!(good_name(good), "{good}");
        }
        let long = "x".repeat(65);
        for bad in [
            "", " a", "a/b", "a]", "Homes", "print$", "a\nb", "%u", &long,
        ] {
            assert!(!good_name(bad), "{bad:?}");
        }
        assert!(good_path(Path::new("/home/kim/Meine Bilder")));
        for bad in ["bilder", "/a\nguest ok = yes", "/%H", "/a ", "/a\\"] {
            assert!(!good_path(Path::new(bad)), "{bad:?}");
        }
    }

    #[test]
    fn the_rest_of_the_configuration_stays() {
        let conf = "[global]\n  workgroup = HOME\n[print$]\n  path = /x";
        let on = with_include(conf, true);
        assert_eq!(on, format!("{conf}\n{INCLUDE}\n"));
        assert_eq!(with_include(&on, true), on);
        assert_eq!(with_include(&on, false), format!("{conf}\n"));
    }
}
