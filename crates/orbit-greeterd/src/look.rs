// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The login screen looks like the desktop that was used last: the same
//! arrangement and scale of the screens, the same colours and aids.
//!
//! The account of the login screen cannot read the home of a user. So the
//! settings are read with the rights of the user, reduced here to a short
//! list of harmless values and put where the login screen finds them.

use std::io;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

use orbit_auth::users::Passwd;
use toml::{Table, Value};

/// Where the login screen looks (`orbit-comp --greeter`).
pub const DIR: &str = "/var/lib/orbit-greeterd";
/// More than any sound settings file has.
const LARGEST: usize = 128 * 1024;
const MOST_SCREENS: usize = 16;

const SCREEN: &[&str] = &[
    "name", "edid", "mode", "scale", "x", "y", "enabled", "mirror", "rotation", "primary", "hdr",
    "white",
];
const APPEARANCE: &[&str] = &["theme", "accent", "animations", "font_scale"];
const ACCESS: &[&str] = &[
    "zoom",
    "colour_filter",
    "high_contrast",
    "sticky_keys",
    "slow_keys_ms",
    "bounce_keys_ms",
    "mouse_keys",
    "screen_keyboard",
];

/// Keeps the keys in `known` that hold plain values.
fn plain(table: &Table, known: &[&str]) -> Table {
    let sound = |v: &Value| match v {
        Value::Boolean(_) | Value::Integer(_) => true,
        Value::Float(f) => f.is_finite(),
        Value::String(s) => s.len() <= 200 && !s.chars().any(char::is_control),
        _ => false,
    };
    table
        .iter()
        .filter(|(k, v)| known.contains(&k.as_str()) && sound(v))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

fn with_version(doc: &Table) -> Table {
    doc.get("version")
        .filter(|v| v.is_integer())
        .map(|v| ("version".to_owned(), v.clone()))
        .into_iter()
        .collect()
}

/// What the login screen gets to know of `compositor.toml`.
fn screens(text: &str) -> Option<String> {
    let doc: Table = toml::from_str(text).ok()?;
    let list: Vec<Value> = doc
        .get("output")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_table)
        .map(|t| Value::Table(plain(t, SCREEN)))
        .take(MOST_SCREENS)
        .collect();
    let mut out = with_version(&doc);
    out.insert("output".into(), Value::Array(list));
    toml::to_string(&out).ok()
}

/// What the login screen gets to know of `desktop.toml`.
fn desktop(text: &str) -> Option<String> {
    let doc: Table = toml::from_str(text).ok()?;
    let mut out = with_version(&doc);
    for (name, known) in [("appearance", APPEARANCE), ("accessibility", ACCESS)] {
        if let Some(section) = doc.get(name).and_then(Value::as_table) {
            out.insert(name.to_owned(), Value::Table(plain(section, known)));
        }
    }
    toml::to_string(&out).ok()
}

/// Reads a file with the rights of the user, so that a link in the home
/// leads nowhere the user could not go. Stops at pipes that never end.
fn read_as(pw: &Passwd, path: &Path) -> Option<String> {
    let limit = LARGEST.to_string();
    let out = Command::new("/usr/bin/timeout")
        .args(["2", "/usr/bin/head", "-c", &limit, "--"])
        .arg(path)
        .env_clear()
        .current_dir("/")
        .uid(pw.uid)
        .gid(pw.gid)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() || out.stdout.len() >= LARGEST {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

fn write(dir: &Path, name: &str, text: &str) -> io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o755)
        .create(dir)?;
    let new = dir.join(format!(".{name}.new"));
    std::fs::write(&new, text)?;
    std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o644))?;
    std::fs::rename(&new, dir.join(name))
}

/// Takes over the settings of `pw` for the next login screen.
pub fn take_over(pw: &Passwd) {
    let dir = Path::new(DIR);
    let config = pw.home.join(".config/pinkstaros");
    type Reduce = fn(&str) -> Option<String>;
    for (name, reduce) in [
        ("compositor.toml", screens as Reduce),
        ("desktop.toml", desktop as Reduce),
    ] {
        let Some(text) = read_as(pw, &config.join(name)).and_then(|t| reduce(&t)) else {
            continue;
        };
        if let Err(e) = write(dir, name, &text) {
            tracing::warn!(error = %e, "the login screen keeps its look");
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn only_screens_are_passed_on() {
        let text = "version = 3\n[cursor]\ntheme = \"x\"\n\
                    [[output]]\nname = \"eDP-1\"\nscale = 1.5\nprofile = \"/home/kim/x.icc\"\n\
                    mode = [1]\nmirror = \"a\\nb\"\n\
                    [keys]\n\"Super+T\" = \"spawn rm\"\n";
        let out = screens(text).unwrap();
        let doc: Table = toml::from_str(&out).unwrap();
        assert_eq!(doc.len(), 2);
        let screen = doc["output"][0].as_table().unwrap();
        let keys: Vec<&str> = screen.keys().map(String::as_str).collect();
        assert_eq!(keys, ["name", "scale"]);
        assert_eq!(screens("not [toml"), None);
    }

    #[test]
    fn only_the_look_is_passed_on() {
        let text = "version = 2\n[appearance]\ntheme = \"oled\"\naccent = \"#ff2d78\"\n\
                    secret = 1\n[proxy]\nserver = \"a:1\"\n[accessibility]\nzoom = 2.0\n\
                    screen_reader = true\n";
        let out = desktop(text).unwrap();
        assert!(out.contains("theme = \"oled\"") && out.contains("zoom = 2.0"));
        for gone in ["secret", "proxy", "screen_reader"] {
            assert!(!out.contains(gone), "{out}");
        }
    }

    #[test]
    fn files_are_replaced_as_a_whole() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().join("look");
        write(&dir, "desktop.toml", "a = 1\n").unwrap();
        write(&dir, "desktop.toml", "a = 2\n").unwrap();
        let text = std::fs::read_to_string(dir.join("desktop.toml")).unwrap();
        assert_eq!(text, "a = 2\n");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    }

    /// Needs root, and is skipped without.
    #[test]
    fn files_are_read_with_the_rights_of_the_user() {
        // SAFETY: getuid cannot fail.
        if unsafe { libc::getuid() } != 0 {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let open = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(dir.path(), open).unwrap();
        let nobody = Passwd {
            name: "nobody".into(),
            uid: 65534,
            gid: 65534,
            gecos: String::new(),
            home: dir.path().into(),
            shell: "/bin/sh".into(),
        };
        let (public, secret) = (dir.path().join("public"), dir.path().join("secret"));
        std::fs::write(&public, "a = 1").unwrap();
        std::fs::write(&secret, "b = 2").unwrap();
        std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o600)).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&secret, &link).unwrap();
        assert_eq!(read_as(&nobody, &public).as_deref(), Some("a = 1"));
        assert_eq!(read_as(&nobody, &secret), None);
        assert_eq!(read_as(&nobody, &link), None);
        assert_eq!(read_as(&nobody, &dir.path().join("none")), None);
    }
}
