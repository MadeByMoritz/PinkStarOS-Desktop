// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! XDG Base Directory Specification 0.8 and the `user-dirs.dirs` file.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

/// A snapshot of environment variables.
///
/// The library never reads `std::env` deep inside its logic. Callers take a
/// snapshot once, which keeps tests free of global state and lets a sandbox
/// or a test instance supply its own values.
#[derive(Debug, Clone, Default)]
pub struct Env {
    vars: HashMap<OsString, OsString>,
}

impl Env {
    /// Snapshot of the current process environment.
    pub fn from_process() -> Self {
        Self {
            vars: std::env::vars_os().collect(),
        }
    }

    /// Environment built from explicit pairs.
    pub fn from_pairs<K, V, I>(pairs: I) -> Self
    where
        K: Into<OsString>,
        V: Into<OsString>,
        I: IntoIterator<Item = (K, V)>,
    {
        Self {
            vars: pairs
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
        }
    }

    /// Value of a variable, `None` if unset.
    pub fn get(&self, key: &str) -> Option<&OsStr> {
        self.vars.get(OsStr::new(key)).map(OsString::as_os_str)
    }

    /// Value of a variable, `None` if unset or empty.
    pub fn get_nonempty(&self, key: &str) -> Option<&OsStr> {
        self.get(key).filter(|v| !v.is_empty())
    }

    /// Value as UTF-8 string, `None` if unset, empty or not UTF-8.
    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.get_nonempty(key).and_then(OsStr::to_str)
    }

    /// Sets or replaces a variable.
    pub fn set(&mut self, key: impl Into<OsString>, value: impl Into<OsString>) {
        self.vars.insert(key.into(), value.into());
    }

    /// Removes a variable.
    pub fn remove(&mut self, key: &str) {
        self.vars.remove(OsStr::new(key));
    }

    /// The desktop names from `XDG_CURRENT_DESKTOP`, in order.
    pub fn current_desktops(&self) -> Vec<String> {
        self.get_str("XDG_CURRENT_DESKTOP")
            .map(|v| {
                v.split(':')
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Iterates over all variables.
    pub fn iter(&self) -> impl Iterator<Item = (&OsStr, &OsStr)> {
        self.vars
            .iter()
            .map(|(k, v)| (k.as_os_str(), v.as_os_str()))
    }
}

/// The resolved XDG base directories.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseDirs {
    /// The home directory.
    pub home: PathBuf,
    /// `$XDG_DATA_HOME`, default `~/.local/share`.
    pub data_home: PathBuf,
    /// `$XDG_CONFIG_HOME`, default `~/.config`.
    pub config_home: PathBuf,
    /// `$XDG_STATE_HOME`, default `~/.local/state`.
    pub state_home: PathBuf,
    /// `$XDG_CACHE_HOME`, default `~/.cache`.
    pub cache_home: PathBuf,
    /// `$XDG_RUNTIME_DIR`; the spec defines no default.
    pub runtime_dir: Option<PathBuf>,
    /// `$XDG_DATA_DIRS`, default `/usr/local/share:/usr/share`.
    pub data_dirs: Vec<PathBuf>,
    /// `$XDG_CONFIG_DIRS`, default `/etc/xdg`.
    pub config_dirs: Vec<PathBuf>,
}

impl BaseDirs {
    /// Resolves the directories from the process environment.
    pub fn from_process() -> Self {
        Self::from_env(&Env::from_process())
    }

    /// Resolves the directories from an environment snapshot.
    ///
    /// The spec demands that relative paths in the variables are ignored, so
    /// they fall back to the defaults just like unset variables.
    pub fn from_env(env: &Env) -> Self {
        let home = env
            .get_nonempty("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/"));
        let single = |key: &str, default: &str| {
            env.get_nonempty(key)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .unwrap_or_else(|| home.join(default))
        };
        let list = |key: &str, default: &[&str]| {
            let parsed: Vec<PathBuf> = env
                .get_nonempty(key)
                .map(split_path_list)
                .unwrap_or_default();
            if parsed.is_empty() {
                default.iter().map(PathBuf::from).collect()
            } else {
                parsed
            }
        };
        Self {
            data_home: single("XDG_DATA_HOME", ".local/share"),
            config_home: single("XDG_CONFIG_HOME", ".config"),
            state_home: single("XDG_STATE_HOME", ".local/state"),
            cache_home: single("XDG_CACHE_HOME", ".cache"),
            runtime_dir: env
                .get_nonempty("XDG_RUNTIME_DIR")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute()),
            data_dirs: list("XDG_DATA_DIRS", &["/usr/local/share", "/usr/share"]),
            config_dirs: list("XDG_CONFIG_DIRS", &["/etc/xdg"]),
            home,
        }
    }

    /// Data directories by decreasing priority: `data_home` first.
    pub fn all_data_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = vec![self.data_home.clone()];
        for d in &self.data_dirs {
            if !dirs.contains(d) {
                dirs.push(d.clone());
            }
        }
        dirs
    }

    /// Config directories by decreasing priority: `config_home` first.
    pub fn all_config_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = vec![self.config_home.clone()];
        for d in &self.config_dirs {
            if !dirs.contains(d) {
                dirs.push(d.clone());
            }
        }
        dirs
    }

    /// Existing files `relative` in all data dirs, highest priority first.
    pub fn find_data_files(&self, relative: impl AsRef<Path>) -> Vec<PathBuf> {
        self.all_data_dirs()
            .into_iter()
            .map(|d| d.join(relative.as_ref()))
            .filter(|p| p.exists())
            .collect()
    }

    /// Existing files `relative` in all config dirs, highest priority first.
    pub fn find_config_files(&self, relative: impl AsRef<Path>) -> Vec<PathBuf> {
        self.all_config_dirs()
            .into_iter()
            .map(|d| d.join(relative.as_ref()))
            .filter(|p| p.exists())
            .collect()
    }

    /// Directory for the desktop's own state files, `$XDG_STATE_HOME/pinkstaros`.
    pub fn pinkstar_state_dir(&self) -> PathBuf {
        self.state_home.join("pinkstaros")
    }
}

fn split_path_list(value: &OsStr) -> Vec<PathBuf> {
    value
        .as_bytes()
        .split(|b| *b == b':')
        .filter(|s| !s.is_empty())
        .map(|s| PathBuf::from(OsString::from_vec(s.to_vec())))
        .filter(|p| p.is_absolute())
        .collect()
}

/// The well-known user directories of `user-dirs.dirs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum UserDir {
    /// `XDG_DESKTOP_DIR`
    Desktop,
    /// `XDG_DOCUMENTS_DIR`
    Documents,
    /// `XDG_DOWNLOAD_DIR`
    Download,
    /// `XDG_MUSIC_DIR`
    Music,
    /// `XDG_PICTURES_DIR`
    Pictures,
    /// `XDG_PUBLICSHARE_DIR`
    PublicShare,
    /// `XDG_TEMPLATES_DIR`
    Templates,
    /// `XDG_VIDEOS_DIR`
    Videos,
}

impl UserDir {
    /// All kinds in the order a sidebar usually shows them.
    pub const ALL: [UserDir; 8] = [
        UserDir::Desktop,
        UserDir::Documents,
        UserDir::Download,
        UserDir::Music,
        UserDir::Pictures,
        UserDir::Videos,
        UserDir::Templates,
        UserDir::PublicShare,
    ];

    /// The variable name used in `user-dirs.dirs`.
    pub fn key(self) -> &'static str {
        match self {
            UserDir::Desktop => "XDG_DESKTOP_DIR",
            UserDir::Documents => "XDG_DOCUMENTS_DIR",
            UserDir::Download => "XDG_DOWNLOAD_DIR",
            UserDir::Music => "XDG_MUSIC_DIR",
            UserDir::Pictures => "XDG_PICTURES_DIR",
            UserDir::PublicShare => "XDG_PUBLICSHARE_DIR",
            UserDir::Templates => "XDG_TEMPLATES_DIR",
            UserDir::Videos => "XDG_VIDEOS_DIR",
        }
    }

    /// The standard icon name of the folder.
    pub fn icon_name(self) -> &'static str {
        match self {
            UserDir::Desktop => "user-desktop",
            UserDir::Documents => "folder-documents",
            UserDir::Download => "folder-download",
            UserDir::Music => "folder-music",
            UserDir::Pictures => "folder-pictures",
            UserDir::PublicShare => "folder-publicshare",
            UserDir::Templates => "folder-templates",
            UserDir::Videos => "folder-videos",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|d| d.key() == key)
    }
}

/// Parsed `user-dirs.dirs`.
///
/// Only directories that the file names and that are not the home directory
/// itself are reported: xdg-user-dirs sets a disabled directory to `$HOME`,
/// and such an entry must not show up as an extra place.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserDirs {
    dirs: HashMap<UserDir, PathBuf>,
}

impl UserDirs {
    /// Reads `$XDG_CONFIG_HOME/user-dirs.dirs`. A missing or unreadable file
    /// yields an empty set, except that the desktop falls back to `~/Desktop`
    /// as the spec of xdg-user-dirs prescribes.
    pub fn load(base: &BaseDirs) -> Self {
        let text = std::fs::read(base.config_home.join("user-dirs.dirs")).unwrap_or_default();
        let mut dirs = Self::parse(&text, &base.home);
        dirs.dirs
            .entry(UserDir::Desktop)
            .or_insert_with(|| base.home.join("Desktop"));
        dirs
    }

    /// Parses the shell-like file content. Values must be `"$HOME/sub"` or an
    /// absolute path in double quotes; anything else is ignored.
    pub fn parse(content: &[u8], home: &Path) -> Self {
        let mut dirs = HashMap::new();
        for line in content.split(|b| *b == b'\n') {
            let line = trim_ascii(line);
            if line.is_empty() || line.starts_with(b"#") {
                continue;
            }
            let Some(eq) = line.iter().position(|b| *b == b'=') else {
                continue;
            };
            let Ok(key) = std::str::from_utf8(&line[..eq]) else {
                continue;
            };
            let Some(kind) = UserDir::from_key(key.trim()) else {
                continue;
            };
            let value = trim_ascii(&line[eq + 1..]);
            let Some(inner) = value
                .strip_prefix(b"\"")
                .and_then(|v| v.strip_suffix(b"\""))
            else {
                continue;
            };
            let unescaped = unescape_shell_double_quoted(inner);
            let path = if let Some(rest) = unescaped.strip_prefix(b"$HOME") {
                let rest = rest.strip_prefix(b"/").unwrap_or(rest);
                if !unescaped[5..].is_empty() && !unescaped[5..].starts_with(b"/") {
                    continue;
                }
                home.join(OsStr::from_bytes(rest))
            } else if unescaped.starts_with(b"/") {
                PathBuf::from(OsStr::from_bytes(&unescaped))
            } else {
                continue;
            };
            if normalize(&path) == normalize(home) {
                continue;
            }
            dirs.insert(kind, path);
        }
        Self { dirs }
    }

    /// Path of a user directory, if configured.
    pub fn get(&self, kind: UserDir) -> Option<&Path> {
        self.dirs.get(&kind).map(PathBuf::as_path)
    }

    /// All configured directories in sidebar order.
    pub fn iter(&self) -> impl Iterator<Item = (UserDir, &Path)> {
        UserDir::ALL
            .into_iter()
            .filter_map(|k| self.get(k).map(|p| (k, p)))
    }
}

fn normalize(p: &Path) -> PathBuf {
    p.components().collect()
}

pub(crate) fn trim_ascii(mut s: &[u8]) -> &[u8] {
    while let [first, rest @ ..] = s {
        if first.is_ascii_whitespace() {
            s = rest;
        } else {
            break;
        }
    }
    while let [rest @ .., last] = s {
        if last.is_ascii_whitespace() {
            s = rest;
        } else {
            break;
        }
    }
    s
}

fn unescape_shell_double_quoted(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    let mut iter = s.iter().copied().peekable();
    while let Some(b) = iter.next() {
        if b == b'\\' {
            if let Some(&next) = iter.peek() {
                if matches!(next, b'"' | b'\\' | b'$' | b'`') {
                    out.push(next);
                    iter.next();
                    continue;
                }
            }
        }
        out.push(b);
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn defaults_without_variables() {
        let env = Env::from_pairs([("HOME", "/home/u")]);
        let b = BaseDirs::from_env(&env);
        assert_eq!(b.data_home, PathBuf::from("/home/u/.local/share"));
        assert_eq!(b.config_home, PathBuf::from("/home/u/.config"));
        assert_eq!(b.state_home, PathBuf::from("/home/u/.local/state"));
        assert_eq!(b.cache_home, PathBuf::from("/home/u/.cache"));
        assert_eq!(b.runtime_dir, None);
        assert_eq!(
            b.data_dirs,
            vec![
                PathBuf::from("/usr/local/share"),
                PathBuf::from("/usr/share")
            ]
        );
        assert_eq!(b.config_dirs, vec![PathBuf::from("/etc/xdg")]);
    }

    #[test]
    fn relative_values_are_ignored() {
        let env = Env::from_pairs([
            ("HOME", "/h"),
            ("XDG_DATA_HOME", "rel/data"),
            ("XDG_CONFIG_HOME", "/abs/conf"),
            ("XDG_DATA_DIRS", "relative:/opt/share::"),
            ("XDG_CONFIG_DIRS", "only/relative"),
            ("XDG_RUNTIME_DIR", "run"),
        ]);
        let b = BaseDirs::from_env(&env);
        assert_eq!(b.data_home, PathBuf::from("/h/.local/share"));
        assert_eq!(b.config_home, PathBuf::from("/abs/conf"));
        assert_eq!(b.data_dirs, vec![PathBuf::from("/opt/share")]);
        assert_eq!(b.config_dirs, vec![PathBuf::from("/etc/xdg")]);
        assert_eq!(b.runtime_dir, None);
        assert_eq!(b.all_data_dirs()[0], PathBuf::from("/h/.local/share"));
    }

    #[test]
    fn current_desktops_split() {
        let env = Env::from_pairs([("XDG_CURRENT_DESKTOP", "PinkStarOS:GNOME:")]);
        assert_eq!(env.current_desktops(), vec!["PinkStarOS", "GNOME"]);
    }

    #[test]
    fn user_dirs_parse() {
        let text = br#"
# comment
XDG_DESKTOP_DIR="$HOME/Schreibtisch"
XDG_DOWNLOAD_DIR="$HOME/Down\"loads"
XDG_MUSIC_DIR="/srv/music"
XDG_VIDEOS_DIR="$HOME/"
XDG_PICTURES_DIR=$HOME/unquoted
XDG_TEMPLATES_DIR="relative"
XDG_DOCUMENTS_DIR="$HOMEX/bad"
BROKEN LINE
"#;
        let d = UserDirs::parse(text, Path::new("/home/u"));
        assert_eq!(
            d.get(UserDir::Desktop),
            Some(Path::new("/home/u/Schreibtisch"))
        );
        assert_eq!(
            d.get(UserDir::Download),
            Some(Path::new("/home/u/Down\"loads"))
        );
        assert_eq!(d.get(UserDir::Music), Some(Path::new("/srv/music")));
        assert_eq!(d.get(UserDir::Videos), None, "home itself means disabled");
        assert_eq!(d.get(UserDir::Pictures), None);
        assert_eq!(d.get(UserDir::Templates), None);
        assert_eq!(d.get(UserDir::Documents), None);
        let order: Vec<_> = d.iter().map(|(k, _)| k).collect();
        assert_eq!(
            order,
            vec![UserDir::Desktop, UserDir::Download, UserDir::Music]
        );
    }

    #[test]
    fn user_dirs_load_missing_file_has_desktop() {
        let tmp = tempfile::tempdir().unwrap();
        let env = Env::from_pairs([("HOME", tmp.path().as_os_str())]);
        let d = UserDirs::load(&BaseDirs::from_env(&env));
        assert_eq!(
            d.get(UserDir::Desktop),
            Some(tmp.path().join("Desktop").as_path())
        );
    }
}
