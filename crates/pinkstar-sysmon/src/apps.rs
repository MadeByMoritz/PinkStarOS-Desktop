// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Maps processes to applications (name and icon) through the desktop
//! entries of `pinkstar-xdg`.
//!
//! Order of evidence, strongest first:
//! 1. the application ID in the systemd unit of the process's cgroup
//!    (set by every launcher that follows the systemd conventions),
//! 2. the program name matched against `Exec` and `TryExec` of all entries,
//! 3. the kernel name matched against `StartupWMClass` or the file ID.

use std::{collections::HashMap, sync::Arc};

use pinkstar_xdg::{AppIndex, DesktopEntry};

use crate::{cgroup::Group, process::Process};

/// What the UI shows for an application.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppInfo {
    /// Desktop file ID (`org.gnome.Nautilus.desktop`).
    pub desktop_id: String,
    /// Localized name.
    pub name: String,
    /// Icon name or absolute path, as in the desktop entry.
    pub icon: Option<String>,
}

/// Lookup tables built once from an [`AppIndex`].
#[derive(Debug, Default)]
pub struct AppResolver {
    apps: Vec<Arc<AppInfo>>,
    by_id: HashMap<String, usize>,
    by_program: HashMap<String, usize>,
}

fn base_name(s: &str) -> &str {
    s.rsplit('/').next().unwrap_or(s)
}

/// The program of a command line: the first word, skipping `env` with its
/// options and variable assignments, which launchers commonly put in front.
fn exec_program(argv: &[String]) -> Option<String> {
    let mut words = argv.iter().map(String::as_str);
    let mut first = words.next()?;
    if base_name(first) == "env" {
        loop {
            first = words.next()?;
            if matches!(first, "-u" | "-C" | "--unset" | "--chdir") {
                words.next()?;
            } else if !first.starts_with('-') && !first.contains('=') {
                break;
            }
        }
    }
    let prog = base_name(first);
    (!prog.is_empty()).then(|| prog.to_owned())
}

/// Splits an `Exec` or `TryExec` value into words with the quoting rules
/// of the Desktop Entry Specification.
fn exec_words(e: &DesktopEntry, try_exec: bool) -> Option<Vec<String>> {
    if try_exec {
        return e.try_exec.clone().map(|t| vec![t]);
    }
    e.expand(&[]).ok()?.into_iter().next()
}

impl AppResolver {
    /// Builds the tables from all entries of the index, including hidden
    /// ones (`NoDisplay` helpers still deserve their icon).
    pub fn new(index: &AppIndex) -> Self {
        Self::from_entries(index.all())
    }

    /// Builds the tables from explicit entries.
    pub fn from_entries(entries: &[DesktopEntry]) -> Self {
        let mut r = Self::default();
        // Visible entries first, so they win over NoDisplay helpers that
        // start the same program.
        let ordered = entries
            .iter()
            .filter(|e| !e.hidden && !e.no_display)
            .chain(entries.iter().filter(|e| !e.hidden && e.no_display));
        for e in ordered {
            let Some(id) = e.id.clone() else { continue };
            let slot = r.apps.len();
            let stem = id.strip_suffix(".desktop").unwrap_or(&id).to_lowercase();
            r.by_id.entry(stem).or_insert(slot);
            if let Some(class) = &e.startup_wm_class {
                r.by_id.entry(class.to_lowercase()).or_insert(slot);
            }
            for prog in [false, true]
                .into_iter()
                .filter_map(|t| exec_words(e, t))
                .filter_map(|argv| exec_program(&argv))
            {
                r.by_program.entry(prog.to_lowercase()).or_insert(slot);
            }
            r.apps.push(Arc::new(AppInfo {
                desktop_id: id,
                name: e.name.clone(),
                icon: e.icon.clone(),
            }));
        }
        r
    }

    /// Looks up an application by ID (with or without `.desktop`) or
    /// `StartupWMClass`, case-insensitive.
    pub fn by_app_id(&self, app_id: &str) -> Option<Arc<AppInfo>> {
        let key = app_id
            .strip_suffix(".desktop")
            .unwrap_or(app_id)
            .to_lowercase();
        self.by_id.get(&key).map(|&i| self.apps[i].clone())
    }

    /// The application a process belongs to, if any.
    pub fn resolve(&self, p: &Process) -> Option<Arc<AppInfo>> {
        if p.kernel_thread {
            return None;
        }
        if let Group::App { app_id, .. } = &p.group {
            if let Some(app) = self.by_app_id(app_id) {
                return Some(app);
            }
        }
        let prog = p.program().to_lowercase();
        if let Some(&i) = self.by_program.get(&prog) {
            return Some(self.apps[i].clone());
        }
        self.by_id
            .get(&p.name.to_lowercase())
            .map(|&i| self.apps[i].clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn entry(id: &str, text: &str) -> DesktopEntry {
        let mut e = DesktopEntry::parse(text.as_bytes(), Path::new(id), None)
            .unwrap_or_else(|e| panic!("parse {id}: {e:?}"));
        e.id = Some(id.into());
        e
    }

    fn resolver() -> AppResolver {
        AppResolver::from_entries(&[
            entry(
                "org.gnome.Nautilus.desktop",
                "[Desktop Entry]\nType=Application\nName=Files\nIcon=org.gnome.Nautilus\nExec=nautilus --new-window %U\n",
            ),
            entry(
                "firefox-esr.desktop",
                "[Desktop Entry]\nType=Application\nName=Firefox ESR\nIcon=firefox-esr\nExec=/usr/lib/firefox-esr/firefox-esr %u\nStartupWMClass=Firefox-esr\n",
            ),
            entry(
                "foot-server.desktop",
                "[Desktop Entry]\nType=Application\nName=Foot Server\nIcon=foot\nExec=env FOO=1 foot --server\nNoDisplay=true\n",
            ),
            entry(
                "foot.desktop",
                "[Desktop Entry]\nType=Application\nName=Foot\nIcon=foot\nExec=foot\n",
            ),
        ])
    }

    #[test]
    fn exec_programs() {
        let w = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(
            exec_program(&w(&["/usr/bin/gedit"])).as_deref(),
            Some("gedit")
        );
        assert_eq!(
            exec_program(&w(&["env", "A=b", "-u", "X", "prog", "--x"])).as_deref(),
            Some("prog")
        );
        assert_eq!(exec_program(&w(&["env", "A=b"])), None);
        assert_eq!(exec_program(&[]), None);
        let e = entry(
            "my.desktop",
            "[Desktop Entry]\nType=Application\nName=My\nExec=\"/opt/My App/app\" %f\n",
        );
        let argv = exec_words(&e, false).unwrap_or_default();
        assert_eq!(exec_program(&argv).as_deref(), Some("app"));
    }

    #[test]
    fn resolves_by_cgroup_program_and_class() {
        let r = resolver();
        let mut p = Process {
            pid: 5,
            name: "pool-org.gnome".into(),
            group: Group::App {
                app_id: "org.gnome.Nautilus".into(),
                unit: "app-gnome-org.gnome.Nautilus-5.scope".into(),
            },
            ..Default::default()
        };
        assert_eq!(
            r.resolve(&p).map(|a| a.name.clone()).as_deref(),
            Some("Files")
        );

        p.group = Group::Session {
            unit: "session-2.scope".into(),
        };
        p.name = "nautilus".into();
        assert_eq!(
            r.resolve(&p).map(|a| a.name.clone()).as_deref(),
            Some("Files")
        );

        p.name = "Firefox-esr".into();
        assert_eq!(
            r.resolve(&p).map(|a| a.desktop_id.clone()).as_deref(),
            Some("firefox-esr.desktop")
        );

        p.name = "foot".into();
        assert_eq!(
            r.resolve(&p).map(|a| a.name.clone()).as_deref(),
            Some("Foot")
        );

        p.name = "unknown".into();
        assert_eq!(r.resolve(&p), None);
        p.kernel_thread = true;
        p.name = "foot".into();
        assert_eq!(r.resolve(&p), None);
        assert!(r.by_app_id("FOOT.desktop").is_some());
    }
}
