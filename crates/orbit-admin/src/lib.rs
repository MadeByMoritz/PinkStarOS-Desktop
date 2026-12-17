// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The few system files the settings change. Each command takes only
//! values from a fixed list, or a name of an account that exists, so there
//! is nothing to smuggle in.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

/// What was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Order {
    /// Signs this account in without a password after switching on; `None`
    /// ends that.
    Autologin(Option<String>),
    /// What logind does with the lid and the buttons, by its own keys.
    Logind(BTreeMap<String, String>),
}

/// Keys of `logind.conf` that may be changed.
const KEYS: [&str; 5] = [
    "HandleLidSwitch",
    "HandleLidSwitchExternalPower",
    "HandleLidSwitchDocked",
    "HandlePowerKey",
    "HandlePowerKeyLongPress",
];

/// What logind can do.
const VALUES: [&str; 7] = [
    "ignore",
    "lock",
    "suspend",
    "hibernate",
    "suspend-then-hibernate",
    "poweroff",
    "reboot",
];

/// Accounts below this belong to the system.
const FIRST_USER: u32 = 1000;

/// Whether `passwd` has a person called `name`.
fn person(passwd: &str, name: &str) -> bool {
    passwd.lines().any(|line| {
        let mut fields = line.split(':');
        fields.next() == Some(name)
            && fields
                .nth(1)
                .and_then(|uid| uid.parse::<u32>().ok())
                .is_some_and(|uid| (FIRST_USER..65534).contains(&uid))
    })
}

/// Reads the command line; `passwd` is the text of `/etc/passwd`.
pub fn parse(args: &[String], passwd: &str) -> Result<Order, String> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["autologin", "off"] => Ok(Order::Autologin(None)),
        ["autologin", "user", name] if person(passwd, name) => {
            Ok(Order::Autologin(Some((*name).to_owned())))
        }
        ["autologin", ..] => Err("autologin wants: off | user <name>".into()),
        ["logind", pairs @ ..] if !pairs.is_empty() => {
            let mut map = BTreeMap::new();
            for pair in pairs {
                let known = pair
                    .split_once('=')
                    .filter(|(k, v)| KEYS.contains(k) && VALUES.contains(v));
                let Some((key, value)) = known else {
                    return Err(format!("not possible: {pair}"));
                };
                map.insert(key.to_owned(), value.to_owned());
            }
            Ok(Order::Logind(map))
        }
        _ => Err("commands: autologin | logind <key=value>…".into()),
    }
}

/// `Key=value` lines of a `[Login]` section, with `change` on top.
fn merged(old: &str, change: &BTreeMap<String, String>) -> String {
    let mut all: BTreeMap<String, String> = old
        .lines()
        .filter_map(|l| l.trim().split_once('='))
        .filter(|(k, _)| KEYS.contains(k))
        .map(|(k, v)| (k.to_owned(), v.trim().to_owned()))
        .collect();
    all.extend(change.clone());
    let mut text = String::from("# Set in the PinkStarOS settings.\n[Login]\n");
    for (key, value) in all {
        text.push_str(&format!("{key}={value}\n"));
    }
    text
}

fn write(path: &Path, text: &str) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let part = path.with_extension("part");
    std::fs::write(&part, text)?;
    std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o644))?;
    std::fs::rename(&part, path)
}

/// Where the files are; below another directory in tests.
#[derive(Debug, Clone)]
pub struct Root(pub PathBuf);

impl Root {
    fn autologin(&self) -> PathBuf {
        self.0.join("etc/pinkstaros/autologin")
    }

    fn logind(&self) -> PathBuf {
        // Late in the alphabet, so it wins over what came with the system.
        self.0.join("etc/systemd/logind.conf.d/90-pinkstaros.conf")
    }

    /// Writes the files of `order`.
    pub fn store(&self, order: &Order) -> io::Result<()> {
        match order {
            Order::Autologin(Some(name)) => write(&self.autologin(), &format!("{name}\n")),
            Order::Autologin(None) => match std::fs::remove_file(self.autologin()) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            },
            Order::Logind(change) => {
                let path = self.logind();
                let old = std::fs::read_to_string(&path).unwrap_or_default();
                write(&path, &merged(&old, change))
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const PASSWD: &str = "root:x:0:0::/root:/bin/sh\nkim:x:1000:1000:Kim:/home/kim:/bin/bash\n";

    fn order(line: &str) -> Result<Order, String> {
        let args: Vec<String> = line.split(' ').map(str::to_owned).collect();
        parse(&args, PASSWD)
    }

    #[test]
    fn only_known_orders_pass() {
        assert_eq!(
            order("autologin user kim"),
            Ok(Order::Autologin(Some("kim".into())))
        );
        assert_eq!(order("autologin off"), Ok(Order::Autologin(None)));
        for bad in [
            "autologin user root",
            "autologin user robin",
            "autologin",
            "logind",
            "logind HandleLidSwitch=explode",
            "logind IdleAction=ignore",
            "logind HandlePowerKey",
            "shell",
        ] {
            assert!(order(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn files_are_written_and_changed_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let root = Root(dir.path().to_owned());
        root.store(&order("autologin user kim").unwrap()).unwrap();
        assert_eq!(std::fs::read_to_string(root.autologin()).unwrap(), "kim\n");
        root.store(&Order::Autologin(None)).unwrap();
        root.store(&Order::Autologin(None)).unwrap();
        assert!(!root.autologin().exists());

        let lid = "logind HandleLidSwitch=suspend HandlePowerKey=poweroff";
        root.store(&order(lid).unwrap()).unwrap();
        root.store(&order("logind HandleLidSwitch=lock").unwrap())
            .unwrap();
        let text = std::fs::read_to_string(root.logind()).unwrap();
        assert!(text.ends_with("[Login]\nHandleLidSwitch=lock\nHandlePowerKey=poweroff\n"));
    }
}
