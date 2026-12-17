// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The session environment.
//!
//! Fixed values name the desktop; theme variables (docs/THEMES.md) are set
//! only if neither the login nor environment.d set them. environment.d
//! reaches the session through the systemd user manager: its environment
//! is merged in for every variable the process does not have yet.

use std::collections::BTreeMap;

/// Always set: the desktop identifies itself.
pub const FIXED: &[(&str, &str)] = &[
    ("XDG_CURRENT_DESKTOP", "PinkStarOS"),
    ("XDG_SESSION_DESKTOP", "pinkstaros"),
    ("XDG_SESSION_TYPE", "wayland"),
];

/// Set only when missing (docs/THEMES.md). They belong to this session and
/// not into `/usr/lib/environment.d`, which would hand them to GNOME or KDE
/// on the same computer as well.
pub const DEFAULTS: &[(&str, &str)] = &[
    ("XCURSOR_THEME", "PinkStarOS"),
    ("XCURSOR_SIZE", "24"),
    ("QT_QPA_PLATFORMTHEME", "gtk3"),
    ("QT_STYLE_OVERRIDE", "kvantum"),
    ("QT_QPA_PLATFORM", "wayland;xcb"),
];

/// Never taken from the user manager: they belong to one running
/// compositor, or follow the settings, and would be stale from an earlier
/// session.
pub const SESSION_ONLY: &[&str] = &["WAYLAND_DISPLAY", "DISPLAY", "ORBIT_SOCKET", "LANGUAGE"];

/// Variables handed to systemd --user and to D-Bus activation once the
/// compositor runs, and taken back from systemd --user at the end: the user
/// manager may live on and serve another desktop next.
pub const EXPORTED: &[&str] = &[
    "WAYLAND_DISPLAY",
    "DISPLAY",
    "XDG_CURRENT_DESKTOP",
    "XDG_SESSION_DESKTOP",
    "XDG_SESSION_TYPE",
    "XCURSOR_THEME",
    "XCURSOR_SIZE",
    "QT_QPA_PLATFORMTHEME",
    "QT_STYLE_OVERRIDE",
    "QT_QPA_PLATFORM",
    "ORBIT_SOCKET",
    "LANGUAGE",
    "EDITOR",
    "VISUAL",
];

/// What to set, given the current environment and `KEY=VALUE` lines of
/// the systemd user manager.
pub fn changes(current: &BTreeMap<String, String>, manager: &[String]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for line in manager {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if !current.contains_key(key) && !SESSION_ONLY.contains(&key) {
            out.insert(key.to_owned(), value.to_owned());
        }
    }
    for (key, value) in DEFAULTS {
        if !current.contains_key(*key) && !out.contains_key(*key) {
            out.insert((*key).to_owned(), (*value).to_owned());
        }
    }
    for (key, value) in FIXED {
        out.insert((*key).to_owned(), (*value).to_owned());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_set_for_this_desktop_is_exported_and_taken_back() {
        for (key, _) in FIXED.iter().chain(DEFAULTS) {
            assert!(EXPORTED.contains(key), "{key}");
        }
        for key in SESSION_ONLY {
            assert!(EXPORTED.contains(key), "{key}");
        }
    }

    #[test]
    fn login_and_environment_d_win_over_defaults() {
        let mut current = BTreeMap::new();
        current.insert("XCURSOR_SIZE".to_owned(), "32".to_owned());
        current.insert("XDG_CURRENT_DESKTOP".to_owned(), "Other".to_owned());
        let manager = vec![
            "QT_STYLE_OVERRIDE=fusion".to_owned(),
            "WAYLAND_DISPLAY=wayland-9".to_owned(),
            "LANG=de_DE.UTF-8".to_owned(),
            "broken".to_owned(),
        ];
        let set = changes(&current, &manager);
        assert_eq!(set.get("XCURSOR_SIZE"), None);
        assert_eq!(
            set.get("XCURSOR_THEME").map(String::as_str),
            Some("PinkStarOS")
        );
        assert_eq!(
            set.get("QT_STYLE_OVERRIDE").map(String::as_str),
            Some("fusion")
        );
        assert_eq!(set.get("LANG").map(String::as_str), Some("de_DE.UTF-8"));
        assert_eq!(set.get("WAYLAND_DISPLAY"), None);
        assert_eq!(
            set.get("XDG_CURRENT_DESKTOP").map(String::as_str),
            Some("PinkStarOS")
        );
    }
}
