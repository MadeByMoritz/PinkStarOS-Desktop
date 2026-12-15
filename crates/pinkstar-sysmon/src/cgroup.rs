// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Classifies a process by its cgroup: systemd puts every service, session
//! and launched application into a unit of its own, named after the
//! freedesktop.org/systemd conventions:
//!
//! - `app[-<launcher>]-<app id>[@<random>].service`,
//! - `app[-<launcher>]-<app id>-<random>.scope`,
//! - `session-<id>.scope`, `<name>.service`.
//!
//! Dashes inside the app id are escaped as `\x2d`, so splitting the raw unit
//! name on `-` is unambiguous.

/// Where a process belongs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum Group {
    /// A kernel thread.
    Kernel,
    /// An application launched by the desktop (or a portal-aware launcher).
    App {
        /// Application ID, usually the desktop file ID without `.desktop`.
        app_id: String,
        /// The systemd unit.
        unit: String,
    },
    /// A system or user service.
    Service {
        /// The systemd unit (`NetworkManager.service`).
        unit: String,
        /// Runs in the user's service manager, not the system one.
        user: bool,
    },
    /// A login session scope (programs started from a shell or the
    /// session itself).
    Session {
        /// The unit (`session-4.scope`).
        unit: String,
    },
    /// Any other cgroup (containers, custom slices).
    Other {
        /// The cgroup path.
        path: String,
    },
    /// The cgroup could not be read.
    #[default]
    Unknown,
}

/// Undoes systemd's `\xNN` escaping.
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 4 <= b.len() && b[i + 1] == b'x' {
            if let Ok(v) = u8::from_str_radix(&s[i + 2..i + 4], 16) {
                out.push(v);
                i += 4;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Extracts the application ID from an `app-…` unit name.
pub fn app_id_of_unit(unit: &str) -> Option<String> {
    let rest = unit.strip_prefix("app-")?;
    let mut parts: Vec<&str> = if let Some(stem) = rest.strip_suffix(".scope") {
        let mut p: Vec<&str> = stem.split('-').collect();
        // Scopes always end with a random or numeric suffix.
        if p.len() < 2 {
            return None;
        }
        p.pop();
        p
    } else {
        let stem = rest.strip_suffix(".service")?;
        let stem = stem.split('@').next().unwrap_or(stem);
        stem.split('-').collect()
    };
    // At most "<launcher>-<app id>" remains; the app id is the last part.
    let id = parts.pop().filter(|s| !s.is_empty())?;
    Some(unescape(id))
}

/// Classifies one `/proc/<pid>/cgroup` file. Prefers the unified hierarchy
/// (`0::`), falling back to the systemd named hierarchy of cgroup v1.
pub fn classify(cgroup_file: &str) -> Group {
    let path = cgroup_file
        .lines()
        .find_map(|l| l.strip_prefix("0::"))
        .or_else(|| {
            cgroup_file
                .lines()
                .find_map(|l| l.split_once(":name=systemd:").map(|(_, p)| p))
        });
    let Some(path) = path.map(str::trim) else {
        return Group::Unknown;
    };
    classify_path(path)
}

fn classify_path(path: &str) -> Group {
    let components: Vec<&str> = path.split('/').filter(|c| !c.is_empty()).collect();
    let user = components.iter().any(|c| c.starts_with("user@"));
    // The innermost unit decides; nested cgroups below a unit (for example
    // a service's own sub-cgroups) are skipped.
    for c in components.iter().rev() {
        let is_scope = c.ends_with(".scope");
        if !is_scope && !c.ends_with(".service") {
            continue;
        }
        let unit = (*c).to_owned();
        if c.starts_with("app-") {
            if let Some(app_id) = app_id_of_unit(c) {
                return Group::App { app_id, unit };
            }
        }
        return if !is_scope || *c == "init.scope" {
            // user@1000.service itself is the user's service manager;
            // init.scope holds PID 1.
            Group::Service { unit, user }
        } else if c.starts_with("session-") {
            Group::Session { unit }
        } else {
            Group::Other {
                path: path.to_owned(),
            }
        };
    }
    Group::Other {
        path: path.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_units() {
        assert_eq!(
            app_id_of_unit("app-gnome-org.gnome.Nautilus-4321.scope").as_deref(),
            Some("org.gnome.Nautilus")
        );
        assert_eq!(
            app_id_of_unit("app-firefox@a1b2c3.service").as_deref(),
            Some("firefox")
        );
        assert_eq!(
            app_id_of_unit("app-pinkstar-foot\\x2dserver-77.scope").as_deref(),
            Some("foot-server")
        );
        assert_eq!(
            app_id_of_unit("app-flatpak-org.mozilla.firefox-1234.scope").as_deref(),
            Some("org.mozilla.firefox")
        );
        assert_eq!(app_id_of_unit("app-x.scope"), None);
        assert_eq!(app_id_of_unit("session-3.scope"), None);
    }

    #[test]
    fn classifies_paths() {
        assert_eq!(
            classify("0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-gnome-firefox-99.scope\n"),
            Group::App {
                app_id: "firefox".into(),
                unit: "app-gnome-firefox-99.scope".into()
            }
        );
        assert_eq!(
            classify("0::/system.slice/NetworkManager.service\n"),
            Group::Service {
                unit: "NetworkManager.service".into(),
                user: false
            }
        );
        assert_eq!(
            classify(
                "0::/user.slice/user-1000.slice/user@1000.service/session.slice/pipewire.service\n"
            ),
            Group::Service {
                unit: "pipewire.service".into(),
                user: true
            }
        );
        assert_eq!(
            classify("0::/user.slice/user-1000.slice/session-4.scope\n"),
            Group::Session {
                unit: "session-4.scope".into()
            }
        );
        assert_eq!(
            classify("0::/system.slice/docker.service/abc/def\n"),
            Group::Service {
                unit: "docker.service".into(),
                user: false
            }
        );
        assert_eq!(
            classify("12:cpu:/\n1:name=systemd:/system.slice/cron.service\n"),
            Group::Service {
                unit: "cron.service".into(),
                user: false
            }
        );
        assert_eq!(classify(""), Group::Unknown);
        assert_eq!(classify("0::/\n"), Group::Other { path: "/".into() });
        assert_eq!(
            classify("0::/machine.slice/libpod-123.scope\n"),
            Group::Other {
                path: "/machine.slice/libpod-123.scope".into()
            }
        );
    }
}
