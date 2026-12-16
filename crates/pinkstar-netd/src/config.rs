// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Where the networks of an interface are kept, and changing them there.
//!
//! A `wpa_supplicant.conf` gets its `network` block replaced or removed. An
//! ifupdown stanza with `wpa-ssid` holds a single network; the first change
//! moves it to a configuration file of its own and points the stanza to it
//! with `wpa-conf`. Everything else in the files stays as it was.

use std::{
    fs, io,
    io::Write,
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

use crate::{
    enterprise::{Enterprise, Files},
    parse,
    state::Security,
    Error, Paths, Result,
};

/// The place networks of an interface are read from at the next start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// A configuration file of wpa_supplicant.
    Conf(PathBuf),
    /// `wpa-ssid` and `wpa-psk` in this file of ifupdown.
    Stanza(PathBuf),
    /// Generated or unknown; changes last until the next start.
    Volatile,
}

/// A network to keep.
#[derive(Clone, PartialEq, Eq)]
pub struct Network {
    pub ssid: Vec<u8>,
    pub security: Security,
    pub password: Option<String>,
    /// The login of a [`Security::Enterprise`] network.
    pub enterprise: Option<Enterprise>,
}

impl Network {
    /// Checks what goes into commands and files: no value may end its line
    /// or its quotes.
    pub fn check(&self) -> Result<()> {
        let bad = |m: &str| Err(Error::Invalid(m.into()));
        if self.ssid.is_empty() || self.ssid.len() > 32 {
            return bad("the network name must have 1 to 32 bytes");
        }
        let Some(p) = &self.password else {
            return Ok(());
        };
        if !p.bytes().all(|b| (0x20..0x7f).contains(&b)) {
            return bad("the password has characters Wi-Fi does not allow");
        }
        match self.security {
            Security::Wpa | Security::Sae if !is_psk(p) && !(8..=63).contains(&p.len()) => {
                bad("the password must have 8 to 63 characters")
            }
            _ => Ok(()),
        }
    }

    /// The settings as wpa_supplicant takes them, in `SET_NETWORK` and in
    /// its configuration file. Stores the certificates they name.
    pub fn settings(&self, paths: &Paths) -> Result<Vec<(&'static str, String)>> {
        let mut out = vec![("ssid", parse::hex(&self.ssid)), ("scan_ssid", "1".into())];
        let quoted = |p: &str| format!("\"{p}\"");
        let password = self.password.as_deref();
        match self.security {
            Security::Open => out.push(("key_mgmt", "NONE".into())),
            Security::Enterprise => match &self.enterprise {
                Some(e) => out.extend(e.settings(paths, &self.ssid)?),
                None => return Err(Error::Invalid("the login is missing".into())),
            },
            Security::Owe => {
                out.push(("key_mgmt", "OWE".into()));
                out.push(("ieee80211w", "2".into()));
            }
            Security::Wep => {
                out.push(("key_mgmt", "NONE".into()));
                if let Some(p) = password {
                    let hex =
                        matches!(p.len(), 10 | 26) && p.bytes().all(|b| b.is_ascii_hexdigit());
                    out.push(("wep_key0", if hex { p.to_owned() } else { quoted(p) }));
                }
            }
            Security::Wpa | Security::Sae => {
                out.push((
                    "key_mgmt",
                    if self.security == Security::Sae {
                        // Also reaches access points that fall back to WPA2.
                        "WPA-PSK WPA-PSK-SHA256 SAE".into()
                    } else {
                        "WPA-PSK WPA-PSK-SHA256".into()
                    },
                ));
                out.push(("ieee80211w", "1".into()));
                if let Some(p) = password {
                    out.push(("psk", if is_psk(p) { p.to_owned() } else { quoted(p) }));
                }
            }
        }
        Ok(out)
    }

    fn block(&self, paths: &Paths, priority: u32) -> Result<String> {
        let mut out = String::from("network={\n");
        for (key, value) in self.settings(paths)? {
            out.push_str(&format!("\t{key}={value}\n"));
        }
        out.push_str(&format!("\tpriority={priority}\n}}\n"));
        Ok(out)
    }
}

/// A key instead of a passphrase.
fn is_psk(p: &str) -> bool {
    p.len() == 64 && p.bytes().all(|b| b.is_ascii_hexdigit())
}

// --- finding the source -------------------------------------------------

/// The arguments of the wpa_supplicant started for `interface`. The one
/// NetworkManager and iwd setups use is started without an interface.
fn supplicant(proc: &Path, interface: &str) -> Option<Vec<String>> {
    fs::read_dir(proc).ok()?.flatten().find_map(|e| {
        e.file_name().to_str()?.parse::<u32>().ok()?;
        let raw = fs::read(e.path().join("cmdline")).ok()?;
        let args: Vec<String> = raw
            .split(|b| *b == 0)
            .map(|a| String::from_utf8_lossy(a).into_owned())
            .collect();
        let program = args.first()?.rsplit('/').next()?;
        (program == "wpa_supplicant" && option(&args, 'i').as_deref() == Some(interface))
            .then_some(args)
    })
}

/// Value of a short option, as `-i wlan0` or `-iwlan0`.
fn option(args: &[String], name: char) -> Option<String> {
    let flag = format!("-{name}");
    args.iter().enumerate().skip(1).find_map(|(i, a)| {
        let rest = a.strip_prefix(&flag)?;
        if rest.is_empty() {
            args.get(i + 1).cloned()
        } else {
            Some(rest.to_owned())
        }
    })
}

/// Where `interface` gets its networks from, or `None` if its supplicant is
/// not one started for it alone and something else is in charge.
pub fn source(paths: &Paths, interface: &str) -> Option<Source> {
    let args = supplicant(&paths.proc, interface)?;
    if let Some(conf) = option(&args, 'c') {
        let path = PathBuf::from(conf);
        // netplan and others write theirs to /run at every start.
        return Some(if path.starts_with("/run") || !path.is_absolute() {
            Source::Volatile
        } else {
            Source::Conf(path)
        });
    }
    let found = interface_files(&paths.etc.join("network/interfaces"))
        .into_iter()
        .find_map(|file| {
            let text = fs::read_to_string(&file).ok()?;
            let s = stanza(&text, interface)?;
            match s.option("wpa-conf").or_else(|| s.option("wpa-roam")) {
                Some(conf) => Some(Source::Conf(conf.into())),
                None => s.network().map(|_| Source::Stanza(file)),
            }
        });
    Some(found.unwrap_or(Source::Volatile))
}

/// `/etc/network/interfaces` and the files it sources.
fn interface_files(main: &Path) -> Vec<PathBuf> {
    let mut out = vec![main.to_owned()];
    let dir = main.parent().unwrap_or(Path::new("/"));
    let text = fs::read_to_string(main).unwrap_or_default();
    for line in text.lines() {
        let mut words = line.split_whitespace();
        let folder = match words.next() {
            Some("source") => words.next().and_then(|p| p.strip_suffix("/*")),
            Some("source-directory") => words.next(),
            _ => None,
        };
        let Some(folder) = folder else { continue };
        let mut files: Vec<PathBuf> = fs::read_dir(dir.join(folder))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .collect();
        files.sort();
        out.extend(files);
    }
    out
}

/// The first `iface` stanza of an interface with Wi-Fi options.
struct Stanza {
    /// Line number and text of each option.
    options: Vec<(usize, String, String)>,
}

impl Stanza {
    fn option(&self, name: &str) -> Option<&str> {
        self.options
            .iter()
            .find(|(_, k, _)| k == name)
            .map(|(_, _, v)| v.as_str())
    }

    /// The network of the stanza if it is of the simple kind the installer
    /// writes; options this service does not know stay untouched.
    fn network(&self) -> Option<Network> {
        let known = ["wpa-ssid", "wpa-essid", "wpa-psk", "wpa-driver"];
        if !self
            .options
            .iter()
            .filter(|(_, k, _)| k.starts_with("wpa-"))
            .all(|(_, k, _)| known.contains(&k.as_str()))
        {
            return None;
        }
        let plain = |v: &str| {
            let inner = v.strip_prefix('"').and_then(|v| v.strip_suffix('"'));
            inner.unwrap_or(v).to_owned()
        };
        let ssid = self
            .option("wpa-ssid")
            .or_else(|| self.option("wpa-essid"))?;
        let password = self.option("wpa-psk").map(plain);
        let network = Network {
            // ifupdown hands it on in quotes, where wpa_supplicant takes the
            // bytes as they are.
            ssid: plain(ssid).into_bytes(),
            security: if password.is_some() {
                Security::Wpa
            } else {
                Security::Open
            },
            password,
            enterprise: None,
        };
        network.check().is_ok().then_some(network)
    }
}

fn stanza(text: &str, interface: &str) -> Option<Stanza> {
    let mut current: Option<Stanza> = None;
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let starts = matches!(
            key,
            "iface" | "auto" | "mapping" | "source" | "source-directory" | "template" | "rename"
        ) || key.starts_with("allow-")
            || key.starts_with("no-auto-down")
            || key.starts_with("no-scripts");
        if starts {
            if current
                .as_ref()
                .is_some_and(|s| s.options.iter().any(|(_, k, _)| k.starts_with("wpa-")))
            {
                break;
            }
            current =
                (key == "iface" && value.split_whitespace().next() == Some(interface)).then(|| {
                    Stanza {
                        options: Vec::new(),
                    }
                });
        } else if let Some(s) = &mut current {
            s.options.push((i, key.to_owned(), value.trim().to_owned()));
        }
    }
    current.filter(|s| s.options.iter().any(|(_, k, _)| k.starts_with("wpa-")))
}

// --- changing it ----------------------------------------------------------

/// Keep `network`, with precedence over the others.
pub fn save(paths: &Paths, interface: &str, source: &Source, network: &Network) -> Result<()> {
    edit(paths, interface, source, |text| {
        let (rest, highest) = without(text, &network.ssid);
        let block = network.block(paths, highest.saturating_add(1))?;
        Ok(format!("{rest}\n{block}"))
    })
}

/// Give a known network precedence over the others.
pub fn prefer(paths: &Paths, interface: &str, source: &Source, ssid: &[u8]) -> Result<()> {
    edit(paths, interface, source, |text| {
        let (_, highest) = without(text, ssid);
        Ok(map_blocks(text, |block| {
            if block_ssid(block).as_deref() != Some(ssid) {
                return Some(block.to_owned());
            }
            let mut lines: Vec<&str> = block
                .lines()
                .filter(|l| !l.trim().starts_with("priority="))
                .collect();
            let priority = format!("\tpriority={}", highest.saturating_add(1));
            lines.insert(lines.len().saturating_sub(1), &priority);
            Some(lines.join("\n") + "\n")
        }))
    })
}

pub fn forget(paths: &Paths, interface: &str, source: &Source, ssid: &[u8]) -> Result<()> {
    edit(paths, interface, source, |text| Ok(without(text, ssid).0))?;
    Files::new(paths, ssid).remove()
}

fn edit(
    paths: &Paths,
    interface: &str,
    source: &Source,
    change: impl FnOnce(&str) -> Result<String>,
) -> Result<()> {
    match source {
        Source::Volatile => Ok(()),
        Source::Conf(path) => {
            let old = fs::read_to_string(path)?;
            let new = change(&old)?;
            if new != old {
                replace(path, new.as_bytes())?;
            }
            Ok(())
        }
        Source::Stanza(file) => {
            let old = fs::read_to_string(file)?;
            let s = stanza(&old, interface);
            let Some((s, network)) = s.and_then(|s| s.network().map(|n| (s, n))) else {
                return Err(Error::Failed(format!(
                    "{} changed in the meantime",
                    file.display()
                )));
            };
            let conf = paths
                .etc
                .join(format!("wpa_supplicant/pinkstar-{interface}.conf"));
            let text = format!(
                "# Networks of {interface}, kept by pinkstar-netd.\n\
                 ctrl_interface=DIR={} GROUP=netdev\nupdate_config=1\n\n{}",
                paths.ctrl.display(),
                network.block(paths, 0)?
            );
            replace(&conf, change(&text)?.as_bytes())?;
            // Not beside the file: ifupdown reads all of interfaces.d.
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            let backup = paths.etc.join(format!("network/{name}.before-pinkstar"));
            if !backup.exists() {
                write_new(&backup, old.as_bytes(), 0o600)?;
            }
            replace(file, point_to(&old, &s, &conf).as_bytes())
        }
    }
}

/// The text of an interfaces file whose stanza uses `conf` instead of its
/// own network.
fn point_to(text: &str, s: &Stanza, conf: &Path) -> String {
    let moved = |i: usize| {
        s.options
            .iter()
            .any(|(n, k, _)| *n == i && matches!(k.as_str(), "wpa-ssid" | "wpa-essid" | "wpa-psk"))
    };
    let mut out = String::new();
    let mut placed = false;
    for (i, line) in text.lines().enumerate() {
        if !moved(i) {
            out.push_str(line);
            out.push('\n');
        } else if !placed {
            placed = true;
            let indent: String = line.chars().take_while(|c| c.is_whitespace()).collect();
            out.push_str(&format!("{indent}wpa-conf {}\n", conf.display()));
        }
    }
    out
}

/// Replace a file in one step, keeping owner and permissions, except that
/// others never get to read it: it holds passwords.
pub(crate) fn replace(path: &Path, data: &[u8]) -> Result<()> {
    // Follow a link once, so the link itself stays.
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let old = fs::metadata(&path).ok();
    let mode = old.as_ref().map_or(0o600, |m| m.mode() & 0o770);
    let temp = path.with_extension(format!("pinkstar-{}", std::process::id()));
    let _ = fs::remove_file(&temp);
    let done = write_new(&temp, data, 0o600).and_then(|()| {
        if let Some(m) = &old {
            std::os::unix::fs::chown(&temp, Some(m.uid()), Some(m.gid()))?;
        }
        fs::set_permissions(&temp, fs::Permissions::from_mode(mode))?;
        fs::rename(&temp, &path)
    });
    if done.is_err() {
        let _ = fs::remove_file(&temp);
    }
    Ok(done?)
}

fn write_new(path: &Path, data: &[u8], mode: u32) -> io::Result<()> {
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)?;
    f.write_all(data)?;
    f.sync_all()
}

// --- network blocks -------------------------------------------------------

/// Rewrite every `network={ … }` block; `None` drops it. Other lines stay.
fn map_blocks(text: &str, mut f: impl FnMut(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut block: Option<String> = None;
    for line in text.split_inclusive('\n') {
        let word: String = line.chars().filter(|c| !c.is_whitespace()).collect();
        match &mut block {
            None if word.starts_with("network={") => block = Some(line.to_owned()),
            None => out.push_str(line),
            Some(b) => {
                b.push_str(line);
                if word.starts_with('}') {
                    out.push_str(&f(b).unwrap_or_default());
                    block = None;
                }
            }
        }
    }
    // A block without an end is not ours to judge.
    out.push_str(&block.unwrap_or_default());
    out
}

fn value<'a>(block: &'a str, key: &str) -> Option<&'a str> {
    block.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim() == key).then(|| v.trim())
    })
}

fn block_ssid(block: &str) -> Option<Vec<u8>> {
    let v = value(block, "ssid")?;
    if let Some(rest) = v.strip_prefix('"') {
        return Some(rest.as_bytes()[..rest.rfind('"')?].to_vec());
    }
    if let Some(rest) = v.strip_prefix("P\"") {
        return Some(parse::unescape(&rest[..rest.rfind('"')?]));
    }
    parse::unhex(v.split_whitespace().next()?)
}

/// The text without the blocks of `ssid`, and the highest priority of the
/// remaining ones.
fn without(text: &str, ssid: &[u8]) -> (String, u32) {
    let mut highest = 0;
    let rest = map_blocks(text, |b| {
        if block_ssid(b).as_deref() == Some(ssid) {
            return None;
        }
        let p = value(b, "priority").and_then(|p| p.parse().ok());
        highest = highest.max(p.unwrap_or(0));
        Some(b.to_owned())
    });
    (rest.trim_end().to_owned() + "\n", highest)
}

#[cfg(test)]
mod tests {
    use super::*;

    const INSTALLER: &str = "source /etc/network/interfaces.d/*\n\n# The loopback network interface\nauto lo\niface lo inet loopback\n\n# The primary network interface\nallow-hotplug wlan0\niface wlan0 inet dhcp\n\twpa-ssid Mein Netz\n\twpa-psk  geheim123\n\tmetric 5\n";

    struct Rig {
        dir: tempfile::TempDir,
        paths: Paths,
    }

    fn rig(cmdline: &[&str], interfaces: &str) -> Rig {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let paths = Paths {
            ctrl: "/run/wpa_supplicant".into(),
            proc: dir.path().join("proc"),
            etc: dir.path().join("etc"),
            lib: dir.path().join("lib"),
        };
        for d in ["proc/42", "proc/self", "etc/network", "etc/wpa_supplicant"] {
            fs::create_dir_all(dir.path().join(d)).unwrap_or_else(|e| panic!("{e}"));
        }
        let args = cmdline.join("\0") + "\0";
        fs::write(paths.proc.join("42/cmdline"), args).unwrap_or_else(|e| panic!("{e}"));
        let file = paths.etc.join("network/interfaces");
        write_new(&file, interfaces.as_bytes(), 0o600).unwrap_or_else(|e| panic!("{e}"));
        Rig { dir, paths }
    }

    fn net(ssid: &str, password: &str) -> Network {
        Network {
            ssid: ssid.into(),
            security: Security::Wpa,
            password: Some(password.into()),
            enterprise: None,
        }
    }

    #[test]
    fn the_installers_wifi_moves_to_a_file_of_its_own() -> Result<()> {
        let r = rig(
            &["/usr/sbin/wpa_supplicant", "-s", "-i", "wlan0"],
            INSTALLER,
        );
        let file = r.paths.etc.join("network/interfaces");
        let src = source(&r.paths, "wlan0");
        assert_eq!(src, Some(Source::Stanza(file.clone())));
        let src = src.unwrap_or(Source::Volatile);
        save(&r.paths, "wlan0", &src, &net("Café", "passwort\"1"))?;

        let conf = r.paths.etc.join("wpa_supplicant/pinkstar-wlan0.conf");
        let text = fs::read_to_string(&file)?;
        let expected = INSTALLER
            .replace(
                "\twpa-ssid Mein Netz\n",
                &format!("\twpa-conf {}\n", conf.display()),
            )
            .replace("\twpa-psk  geheim123\n", "");
        assert_eq!(text, expected);
        assert_eq!(
            fs::read_to_string(file.with_extension("before-pinkstar"))?,
            INSTALLER
        );
        for f in [&file, &conf] {
            assert_eq!(fs::metadata(f)?.mode() & 0o777, 0o600, "{f:?}");
        }
        let text = fs::read_to_string(&conf)?;
        assert!(text.contains(&format!("ssid={}", parse::hex(b"Mein Netz"))));
        assert!(text.contains("psk=\"geheim123\""));
        assert!(text.contains(&format!("ssid={}", parse::hex("Café".as_bytes()))));
        assert!(text.contains("psk=\"passwort\"1\""));
        assert!(text.contains("priority=0") && text.contains("priority=1"));

        // The running supplicant still has its old arguments.
        assert_eq!(source(&r.paths, "wlan0"), Some(Source::Conf(conf.clone())));
        assert!(r.dir.path().exists());
        Ok(())
    }

    #[test]
    fn blocks_are_replaced_preferred_and_removed() -> Result<()> {
        let r = rig(&["wpa_supplicant", "-iwlan0", "-c/x"], "");
        let conf = r.paths.etc.join("w.conf");
        let text = "ctrl_interface=/run/wpa_supplicant\n# mine\nnetwork={\n\tssid=\"A\"\n\tpsk=\"altaltalt\"\n\tpriority=4\n}\n\nnetwork = {\n  ssid=42\n  key_mgmt=NONE\n}\n";
        fs::write(&conf, text)?;
        let src = Source::Conf(conf.clone());
        save(&r.paths, "wlan0", &src, &net("A", "neuneuneu"))?;
        let t = fs::read_to_string(&conf)?;
        assert!(!t.contains("altaltalt") && t.contains("neuneuneu") && t.contains("# mine"));
        assert_eq!(t.matches("network").count(), 2, "{t}");
        prefer(&r.paths, "wlan0", &src, b"B")?;
        let t = fs::read_to_string(&conf)?;
        assert!(t.contains("key_mgmt=NONE\n\tpriority=2\n}"), "{t}");
        forget(&r.paths, "wlan0", &src, b"A")?;
        forget(&r.paths, "wlan0", &src, b"unknown")?;
        let t = fs::read_to_string(&conf)?;
        assert!(!t.contains("neuneuneu") && t.contains("ssid=42") && t.contains("# mine"));
        Ok(())
    }

    #[test]
    fn other_setups_are_recognised() {
        let src = |args: &[&str], text: &str| source(&rig(args, text).paths, "wlan0");
        // NetworkManager's supplicant has no interface.
        assert_eq!(
            src(&["/usr/sbin/wpa_supplicant", "-u", "-s"], INSTALLER),
            None
        );
        assert_eq!(src(&["wpa_supplicant", "-i", "wlan1"], INSTALLER), None);
        assert_eq!(
            src(&["wpa_supplicant", "-c/etc/w.conf", "-iwlan0"], ""),
            Some(Source::Conf("/etc/w.conf".into()))
        );
        assert_eq!(
            src(
                &["wpa_supplicant", "-c", "/run/netplan/w.conf", "-iwlan0"],
                ""
            ),
            Some(Source::Volatile)
        );
        let roam = "iface wlan0 inet manual\n wpa-roam /etc/r.conf\niface x inet dhcp\n";
        assert_eq!(
            src(&["wpa_supplicant", "-iwlan0"], roam),
            Some(Source::Conf("/etc/r.conf".into()))
        );
        // Options beyond name and password are not moved.
        let eap = "iface wlan0 inet dhcp\n wpa-ssid A\n wpa-eap PEAP\n";
        assert_eq!(
            src(&["wpa_supplicant", "-iwlan0"], eap),
            Some(Source::Volatile)
        );
    }

    #[test]
    fn values_cannot_leave_their_line() {
        assert!(net("A", "gut genug").check().is_ok());
        assert!(net("A", "kurz").check().is_err());
        assert!(net("A", "zeile\nzwei zwei").check().is_err());
        assert!(net("", "gut genug").check().is_err());
        assert!(net(&"x".repeat(33), "gut genug").check().is_err());
        let key = "0123456789abcdef".repeat(4);
        let n = net("A", &key);
        assert!(n.check().is_ok());
        let settings = n.settings(&Paths::default()).unwrap_or_default();
        assert!(settings.contains(&("psk", key)));
    }
}
