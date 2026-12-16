// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `/etc/pinkstaros/greeter.toml`.
//!
//! Every key is read on its own: a broken value falls back to its default
//! with a warning and leaves the other keys alone. A missing or unreadable
//! file means all defaults. The daemon never refuses to start over its
//! config, because that would leave the machine without a login.

use std::path::{Path, PathBuf};

/// Current config version.
pub const CONFIG_VERSION: i64 = 1;
/// System config path.
pub const DEFAULT_PATH: &str = "/etc/pinkstaros/greeter.toml";

/// Daemon settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Virtual terminal for greeter and sessions.
    pub vt: u32,
    /// Unprivileged account that runs the greeter.
    pub greeter_user: String,
    /// Command that starts the greeter (compositor plus login UI).
    pub greeter_command: Vec<String>,
    /// Command of the default session.
    pub session_command: Vec<String>,
    /// PAM service for user logins.
    pub login_service: String,
    /// PAM service for the greeter session.
    pub greeter_service: String,
    /// Directories with Wayland session `.desktop` files.
    pub session_dirs: Vec<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            vt: 7,
            greeter_user: "pinkstar-greeter".into(),
            greeter_command: vec!["pinkstar-comp".into(), "--greeter".into()],
            session_command: vec!["pinkstar-session".into()],
            login_service: "pinkstar-login".into(),
            greeter_service: "pinkstar-greeter".into(),
            session_dirs: vec![
                PathBuf::from("/usr/local/share/wayland-sessions"),
                PathBuf::from("/usr/share/wayland-sessions"),
            ],
        }
    }
}

fn command(value: &toml::Value) -> Option<Vec<String>> {
    match value {
        // A plain string is split on whitespace for convenience; quoting
        // needs the array form.
        toml::Value::String(s) => {
            let v: Vec<String> = s.split_whitespace().map(str::to_owned).collect();
            (!v.is_empty()).then_some(v)
        }
        toml::Value::Array(items) => {
            let v: Option<Vec<String>> = items
                .iter()
                .map(|i| i.as_str().map(str::to_owned))
                .collect();
            v.filter(|v| !v.is_empty() && !v[0].is_empty())
        }
        _ => None,
    }
}

fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && !s.starts_with('-')
        && !s.starts_with('.')
}

impl Config {
    /// Parses config text. Returns the config and the warnings to log.
    pub fn parse(text: &str) -> (Self, Vec<String>) {
        let mut cfg = Self::default();
        let mut warnings = Vec::new();
        let table: toml::Table = match text.parse() {
            Ok(t) => t,
            Err(e) => {
                warnings.push(format!("config is not valid TOML, using defaults: {e}"));
                return (cfg, warnings);
            }
        };
        match table.get("version").map(toml::Value::as_integer) {
            None => warnings.push("config has no version, reading it as version 1".into()),
            Some(Some(CONFIG_VERSION)) => {}
            Some(v) => warnings.push(format!(
                "unsupported config version {v:?}, reading known keys anyway"
            )),
        }
        for (key, value) in &table {
            let ok = match key.as_str() {
                "version" => true,
                "vt" => match value.as_integer() {
                    // VT 1 keeps its text login as the way back in.
                    Some(n @ 2..=63) => {
                        cfg.vt = n as u32;
                        true
                    }
                    _ => false,
                },
                "greeter_user" => match value.as_str() {
                    Some(s) if valid_name(s) && s != "root" => {
                        cfg.greeter_user = s.to_owned();
                        true
                    }
                    _ => false,
                },
                "login_service" | "greeter_service" => match value.as_str() {
                    Some(s) if valid_name(s) => {
                        if key == "login_service" {
                            cfg.login_service = s.to_owned();
                        } else {
                            cfg.greeter_service = s.to_owned();
                        }
                        true
                    }
                    _ => false,
                },
                "greeter_command" => command(value).map(|c| cfg.greeter_command = c).is_some(),
                "session_command" => command(value).map(|c| cfg.session_command = c).is_some(),
                "session_dirs" => match value.as_array() {
                    Some(items) => {
                        let dirs: Option<Vec<PathBuf>> = items
                            .iter()
                            .map(|i| i.as_str().map(PathBuf::from).filter(|p| p.is_absolute()))
                            .collect();
                        dirs.map(|d| cfg.session_dirs = d).is_some()
                    }
                    None => false,
                },
                _ => {
                    warnings.push(format!("unknown config key {key}"));
                    true
                }
            };
            if !ok {
                warnings.push(format!("invalid value for {key}, using the default"));
            }
        }
        (cfg, warnings)
    }

    /// Loads a file; missing file means defaults without warning.
    pub fn load(path: &Path) -> (Self, Vec<String>) {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Self::default(), Vec::new()),
            Err(e) => (
                Self::default(),
                vec![format!(
                    "cannot read {}: {e}; using defaults",
                    path.display()
                )],
            ),
        }
    }

    /// `ttyN` for this config.
    pub fn tty_name(&self) -> String {
        format!("tty{}", self.vt)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_gives_defaults_with_version_warning() {
        let (c, w) = Config::parse("");
        assert_eq!(c, Config::default());
        assert_eq!(w.len(), 1);
    }

    #[test]
    fn packaged_greeter_uses_the_restricted_compositor() {
        let (cfg, warnings) = Config::parse(include_str!("../../../packaging/login/greeter.toml"));
        assert!(warnings.is_empty());
        assert_eq!(cfg, Config::default());
        assert_eq!(cfg.greeter_command, ["pinkstar-comp", "--greeter"]);
    }

    #[test]
    fn full_file() {
        let (c, w) = Config::parse(
            r#"
            version = 1
            vt = 8
            greeter_user = "gdm-like"
            greeter_command = ["comp", "--spawn", "ui"]
            session_command = "my-session --flag"
            login_service = "login2"
            session_dirs = ["/opt/sessions"]
            "#,
        );
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(c.vt, 8);
        assert_eq!(c.tty_name(), "tty8");
        assert_eq!(c.greeter_user, "gdm-like");
        assert_eq!(c.greeter_command, ["comp", "--spawn", "ui"]);
        assert_eq!(c.session_command, ["my-session", "--flag"]);
        assert_eq!(c.login_service, "login2");
        assert_eq!(c.session_dirs, [PathBuf::from("/opt/sessions")]);
    }

    #[test]
    fn broken_values_fall_back_one_by_one() {
        let (c, w) = Config::parse(
            r#"
            version = 1
            vt = 1
            greeter_user = "root"
            session_command = []
            greeter_command = ["ok"]
            session_dirs = ["relative"]
            surprise = true
            "#,
        );
        let d = Config::default();
        assert_eq!(c.vt, d.vt);
        assert_eq!(c.greeter_user, d.greeter_user);
        assert_eq!(c.session_command, d.session_command);
        assert_eq!(c.greeter_command, ["ok"]);
        assert_eq!(c.session_dirs, d.session_dirs);
        assert_eq!(w.len(), 5, "{w:?}");
    }

    #[test]
    fn invalid_toml_gives_defaults() {
        let (c, w) = Config::parse("vt = = 3");
        assert_eq!(c, Config::default());
        assert_eq!(w.len(), 1);
    }

    #[test]
    fn other_version_still_reads_keys() {
        let (c, w) = Config::parse("version = 7\nvt = 9");
        assert_eq!(c.vt, 9);
        assert_eq!(w.len(), 1);
    }

    #[test]
    fn missing_file_is_silent() {
        let (c, w) = Config::load(Path::new("/nonexistent/greeter.toml"));
        assert_eq!(c, Config::default());
        assert!(w.is_empty());
    }

    #[test]
    fn packaged_example_matches_defaults() {
        let (c, w) = Config::parse(include_str!("../../../packaging/login/greeter.toml"));
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(c, Config::default());
    }

    #[test]
    fn names_are_checked() {
        assert!(valid_name("pinkstar-greeter"));
        assert!(!valid_name("../etc"));
        assert!(!valid_name("-x"));
        assert!(!valid_name("a b"));
    }
}
