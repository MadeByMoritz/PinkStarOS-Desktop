// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! What other computers may do here: sign in with SSH and open shared
//! folders. Reading needs no rights; every change goes through
//! [`super::admin`]. Blocks; runs on the worker.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use orbit_admin::share::{self, Share};
use orbit_i18n::tr;

use super::admin;

/// A service of the system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Service {
    #[default]
    Missing,
    Off,
    On,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Sharing {
    pub ssh: Service,
    pub files: Service,
    /// The folders of this user.
    pub folders: Vec<Share>,
}

#[derive(Debug, Clone)]
pub enum Order {
    Load,
    Ssh(bool),
    Files(bool),
    Password(String),
    /// Let the user pick a folder and share it, for reading at first.
    Add,
    Share(Share),
    Unshare(String),
}

/// A unit from what `systemctl show` says about it. One that runs counts
/// as on even if it does not start by itself: it can be reached.
fn read_service(text: &str) -> Service {
    let value = |key: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
            .unwrap_or_default()
    };
    if value("LoadState") != "loaded" {
        Service::Missing
    } else if value("ActiveState") == "active" || value("UnitFileState") == "enabled" {
        Service::On
    } else {
        Service::Off
    }
}

fn service(unit: &str) -> Service {
    let out = Command::new("systemctl")
        .args(["show", "-p", "LoadState,ActiveState,UnitFileState", unit])
        .stdin(Stdio::null())
        .output();
    match out {
        Ok(o) => read_service(&String::from_utf8_lossy(&o.stdout)),
        Err(e) => {
            tracing::info!("systemctl: {e}");
            Service::Missing
        }
    }
}

fn load(user: &str) -> Sharing {
    let ssh = match (service("ssh.service"), service("ssh.socket")) {
        (Service::Off, Service::On) => Service::On,
        (service, _) => service,
    };
    let text = std::fs::read_to_string(share::FILE).unwrap_or_default();
    let mut folders = share::read(&text);
    folders.retain(|s| s.user == user);
    Sharing {
        ssh,
        files: service("smbd.service"),
        folders,
    }
}

/// A name for a folder that is not taken yet.
pub fn name_for(path: &Path, taken: &[Share]) -> String {
    let own = path.file_name().unwrap_or_default().to_string_lossy();
    let mut base: String = own
        .chars()
        .filter(|c| share::good_name(&format!("a{c}a")))
        .collect();
    base = base
        .trim()
        .chars()
        .take(40)
        .collect::<String>()
        .trim()
        .to_owned();
    if !share::good_name(&base) {
        base = tr("Freigabe").to_owned();
    }
    let free = |n: &str| {
        !taken
            .iter()
            .any(|s| s.name.to_lowercase() == n.to_lowercase())
    };
    if free(&base) {
        return base;
    }
    (2..)
        .map(|i| format!("{base} {i}"))
        .find(|n| free(n))
        .unwrap_or(base)
}

fn store(s: &Share) -> Result<(), String> {
    let access = if s.writable { "write" } else { "read" };
    let path = s.path.to_string_lossy();
    admin::run(&["share", access, &s.name, &path])
}

fn add(user: &str) -> Result<(), String> {
    let Some(path) = super::pick::folder(tr("Ordner zum Freigeben auswählen"))? else {
        return Ok(());
    };
    let path: PathBuf = path.canonicalize().map_err(|e| e.to_string())?;
    if !share::good_path(&path) {
        return Err(tr("Der Pfad des Ordners enthält Zeichen, die Samba nicht kennt.").into());
    }
    let all = share::read(&std::fs::read_to_string(share::FILE).unwrap_or_default());
    if all.iter().any(|s| s.user == user && s.path == path) {
        return Err(tr("Der Ordner ist schon freigegeben.").into());
    }
    store(&Share {
        name: name_for(&path, &all),
        path,
        user: user.to_owned(),
        writable: false,
    })
}

/// Carries out an order; the state afterwards comes with it.
pub fn run(order: Order, user: &str) -> (Result<(), String>, Sharing) {
    let word = |on: bool| if on { "on" } else { "off" };
    let result = match order {
        Order::Load => Ok(()),
        Order::Ssh(on) => admin::run(&["ssh", word(on)]),
        Order::Files(on) => admin::run(&["files", word(on)]),
        Order::Password(p) => admin::run_with(&["files", "password"], &p),
        Order::Add => add(user),
        Order::Share(s) => store(&s),
        Order::Unshare(name) => admin::run(&["unshare", &name]),
    };
    (result, load(user))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn services_are_read() {
        let on = "LoadState=loaded\nActiveState=active\nUnitFileState=enabled\n";
        assert_eq!(read_service(on), Service::On);
        let by_hand = "LoadState=loaded\nActiveState=active\nUnitFileState=disabled\n";
        assert_eq!(read_service(by_hand), Service::On);
        let off = "LoadState=loaded\nActiveState=inactive\nUnitFileState=disabled\n";
        assert_eq!(read_service(off), Service::Off);
        let missing = "LoadState=not-found\nActiveState=inactive\nUnitFileState=\n";
        assert_eq!(read_service(missing), Service::Missing);
        assert_eq!(read_service(""), Service::Missing);
    }

    #[test]
    fn names_fit_and_are_free() {
        let share = |name: &str| Share {
            name: name.into(),
            path: "/x".into(),
            user: "kim".into(),
            writable: false,
        };
        assert_eq!(name_for(Path::new("/h/Bilder"), &[]), "Bilder");
        let taken = [share("bilder"), share("Bilder 2")];
        assert_eq!(name_for(Path::new("/h/Bilder"), &taken), "Bilder 3");
        assert_eq!(name_for(Path::new("/h/a[b]: c"), &[]), "ab c");
        assert_eq!(name_for(Path::new("/"), &[]), "Freigabe");
        assert_eq!(name_for(Path::new("/h/homes"), &[]), "Freigabe");
        assert!(share::good_name(&name_for(
            Path::new(&format!("/{}", "ü ".repeat(80))),
            &taken
        )));
    }
}
