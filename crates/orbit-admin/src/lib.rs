// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The few system files the settings change. Each command takes only
//! values from a fixed list, or a name of an account that exists, so there
//! is nothing to smuggle in.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

pub mod share;

use share::Share;

/// What was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Order {
    /// Signs this account in without a password after switching on; `None`
    /// ends that.
    Autologin(Option<String>),
    /// What logind does with the lid and the buttons, by its own keys.
    Logind(BTreeMap<String, String>),
    /// Signing in from other computers with SSH.
    Ssh(bool),
    /// Samba, which shows folders to other computers.
    Files(bool),
    /// Password for that, read from the standard input.
    FilesPassword(String),
    /// Show a folder of the caller, or change how.
    Share(Share),
    /// Stop showing the folder with this name.
    Unshare { name: String, user: String },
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

/// The people in `passwd`, without the accounts of the system.
fn people(passwd: &str) -> impl Iterator<Item = (&str, u32)> {
    passwd.lines().filter_map(|line| {
        let mut fields = line.split(':');
        let name = fields.next()?;
        let uid = fields.nth(1)?.parse::<u32>().ok()?;
        (FIRST_USER..65534).contains(&uid).then_some((name, uid))
    })
}

/// Whether `passwd` has a person called `name`.
fn person(passwd: &str, name: &str) -> bool {
    people(passwd).any(|(n, _)| n == name)
}

/// Reads the command line; `passwd` is the text of `/etc/passwd`, `caller`
/// the user pkexec was started by. Folders and their password are always
/// those of the caller.
pub fn parse(args: &[String], passwd: &str, caller: Option<u32>) -> Result<Order, String> {
    let me = || {
        people(passwd)
            .find(|(_, uid)| Some(*uid) == caller)
            .map(|(name, _)| name.to_owned())
            .ok_or_else(|| "only for a person, through pkexec".to_owned())
    };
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
        ["ssh", "on"] => Ok(Order::Ssh(true)),
        ["ssh", "off"] => Ok(Order::Ssh(false)),
        ["files", "on"] => Ok(Order::Files(true)),
        ["files", "off"] => Ok(Order::Files(false)),
        ["files", "password"] => Ok(Order::FilesPassword(me()?)),
        ["share", access @ ("read" | "write"), name, path] => {
            if !share::good_name(name) {
                return Err(format!("not a name for a share: {name}"));
            }
            if !share::good_path(Path::new(path)) {
                return Err(format!("not a folder that can be shared: {path}"));
            }
            Ok(Order::Share(Share {
                name: (*name).to_owned(),
                path: PathBuf::from(path),
                user: me()?,
                writable: *access == "write",
            }))
        }
        ["unshare", name] => Ok(Order::Unshare {
            name: (*name).to_owned(),
            user: me()?,
        }),
        _ => {
            Err("commands: autologin | logind <key=value>… | ssh | files | share | unshare".into())
        }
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

    fn shares(&self) -> PathBuf {
        self.0.join(share::FILE.trim_start_matches('/'))
    }

    /// Puts the folders into their file and has `smb.conf` read it.
    fn store_shares(&self, shares: &[Share]) -> io::Result<()> {
        write(&self.shares(), &share::write(shares))?;
        let conf = self.0.join("etc/samba/smb.conf");
        let old = std::fs::read_to_string(&conf)?;
        let new = share::with_include(&old, !shares.is_empty());
        if new == old {
            return Ok(());
        }
        write(&conf, &new)
    }

    /// Only folders of the person who asks: the rights of Samba end there
    /// anyway, and this says so at once.
    fn check(&self, share: &Share, uid: u32) -> io::Result<()> {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::metadata(&share.path)?;
        if !meta.is_dir() {
            return Err(io::Error::other("not a folder"));
        }
        if meta.uid() != uid {
            return Err(io::Error::other("the folder belongs to somebody else"));
        }
        Ok(())
    }

    /// Writes the files of `order`; `caller` is the user who asks.
    pub fn store(&self, order: &Order, caller: Option<u32>) -> io::Result<()> {
        let shares = || {
            let text = std::fs::read_to_string(self.shares()).unwrap_or_default();
            share::read(&text)
        };
        let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
        match order {
            // Nothing to write, see `main`.
            Order::Ssh(_) | Order::Files(_) | Order::FilesPassword(_) => Ok(()),
            Order::Share(new) => {
                let uid = caller.ok_or_else(|| io::Error::other("nobody asked"))?;
                self.check(new, uid)?;
                let mut all = shares();
                match all.iter().position(|s| same(&s.name, &new.name)) {
                    Some(i) if all[i].user == new.user => all[i] = new.clone(),
                    Some(_) => return Err(io::Error::other("the name is taken")),
                    None => all.push(new.clone()),
                }
                self.store_shares(&all)
            }
            Order::Unshare { name, user } => {
                let mut all = shares();
                all.retain(|s| !(same(&s.name, name) && s.user == *user));
                self.store_shares(&all)
            }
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
        parse(&args, PASSWD, Some(1000))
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
        root.store(&order("autologin user kim").unwrap(), None)
            .unwrap();
        assert_eq!(std::fs::read_to_string(root.autologin()).unwrap(), "kim\n");
        root.store(&Order::Autologin(None), None).unwrap();
        root.store(&Order::Autologin(None), None).unwrap();
        assert!(!root.autologin().exists());

        let lid = "logind HandleLidSwitch=suspend HandlePowerKey=poweroff";
        root.store(&order(lid).unwrap(), None).unwrap();
        root.store(&order("logind HandleLidSwitch=lock").unwrap(), None)
            .unwrap();
        let text = std::fs::read_to_string(root.logind()).unwrap();
        assert!(text.ends_with("[Login]\nHandleLidSwitch=lock\nHandlePowerKey=poweroff\n"));
    }

    #[test]
    fn folders_belong_to_the_caller() {
        let args = |path: &str| {
            ["share", "read", "Bilder", path]
                .map(str::to_owned)
                .to_vec()
        };
        assert!(parse(&args("/srv"), PASSWD, None).is_err());
        assert!(parse(&args("/srv"), PASSWD, Some(0)).is_err());
        assert!(parse(&args("srv"), PASSWD, Some(1000)).is_err());
        assert_eq!(order("files on"), Ok(Order::Files(true)));
        assert_eq!(
            order("files password"),
            Ok(Order::FilesPassword("kim".into()))
        );

        let dir = tempfile::tempdir().unwrap();
        let root = Root(dir.path().to_owned());
        let conf = dir.path().join("etc/samba/smb.conf");
        write(&conf, "[global]\n").unwrap();
        let uid = rustix::process::getuid().as_raw();
        let folder = dir.path().to_str().unwrap();
        let share = parse(&args(folder), PASSWD, Some(1000)).unwrap();
        assert!(root.store(&share, Some(uid + 1)).is_err());
        root.store(&share, Some(uid)).unwrap();
        let text = std::fs::read_to_string(root.shares()).unwrap();
        assert_eq!(share::read(&text).len(), 1);
        assert!(std::fs::read_to_string(&conf).unwrap().contains("include"));

        // The same name again changes it, but not for somebody else.
        root.store(&share, Some(uid)).unwrap();
        let Order::Share(mut other) = share else {
            panic!("no share");
        };
        other.user = "robin".into();
        other.name = "BILDER".into();
        assert!(root.store(&Order::Share(other), Some(uid)).is_err());
        let gone = |user: &str| Order::Unshare {
            name: "bilder".into(),
            user: user.into(),
        };
        root.store(&gone("robin"), Some(uid)).unwrap();
        assert!(std::fs::read_to_string(&conf).unwrap().contains("include"));
        root.store(&gone("kim"), Some(uid)).unwrap();
        assert_eq!(std::fs::read_to_string(&conf).unwrap(), "[global]\n");
    }
}
