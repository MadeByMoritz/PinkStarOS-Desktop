// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Name servers, set through systemd-resolved: it is the part of the system
//! that can ask them encrypted (DNS over TLS).
//!
//! The choice is one drop-in of resolved. Its first line holds it as JSON to
//! read it back; without the file the default of the distribution applies. A
//! change after which names no longer resolve is taken back.

use std::{net::IpAddr, path::PathBuf, time::Duration};

use serde::{Deserialize, Serialize};
use zbus::Connection;

use crate::{config, Error, Paths, Result};

const FILE: &str = "systemd/resolved.conf.d/90-pinkstaros.conf";
const MARK: &str = "# pinkstaros: ";
const RESOLVED: &str = "org.freedesktop.resolve1";
/// Asked after a change; both are the distribution's own servers.
const PROBES: [&str; 2] = ["deb.debian.org", "www.debian.org"];
const PROBE_TIMEOUT: Duration = Duration::from_secs(6);

/// The servers of PinkStarOS with the names in their certificates.
const DEFAULT: [&str; 4] = [
    "85.121.53.68#1.dns.frankfurt.moritzlabs.de",
    "2a06:a880:4:85c0::1#1.dns.frankfurt.moritzlabs.de",
    "46.34.3.46#2.dns.amsterdam.moritzlabs.de",
    "2a12:bec4:1821:13::a#2.dns.amsterdam.moritzlabs.de",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    /// dns.moritzlabs.de
    #[default]
    Default,
    /// Whatever the network says.
    Network,
    Own,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dns {
    pub mode: Mode,
    /// Addresses for [`Mode::Own`], each with an optional `#name` for its
    /// certificate.
    #[serde(default)]
    pub servers: Vec<String>,
    /// Asked when the others do not answer.
    #[serde(default)]
    pub fallback: Vec<String>,
    /// DNS over TLS for [`Mode::Own`].
    #[serde(default)]
    pub encrypted: bool,
}

impl Default for Dns {
    fn default() -> Self {
        Self {
            mode: Mode::Default,
            servers: Vec::new(),
            fallback: vec!["1.1.1.1".into()],
            encrypted: true,
        }
    }
}

/// An address with an optional name, nothing that could end a line.
fn valid(server: &str) -> bool {
    let (address, name) = server.split_once('#').unwrap_or((server, "x"));
    address.parse::<IpAddr>().is_ok()
        && !name.is_empty()
        && name.len() <= 253
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-.".contains(&b))
}

impl Dns {
    pub fn check(&self) -> Result<()> {
        if let Some(bad) = self
            .servers
            .iter()
            .chain(&self.fallback)
            .find(|s| !valid(s))
        {
            return Err(Error::Invalid(format!("not an address: {bad:?}")));
        }
        if self.mode == Mode::Own && self.servers.is_empty() {
            return Err(Error::Invalid("no server given".into()));
        }
        if self.servers.len() + self.fallback.len() > 16 {
            return Err(Error::Invalid("too many servers".into()));
        }
        Ok(())
    }

    /// The drop-in, or `None` when the default of the distribution says the
    /// same.
    fn drop_in(&self) -> Option<String> {
        if *self == Self::default() {
            return None;
        }
        let json = serde_json::to_string(self).unwrap_or_default();
        let mut out =
            format!("{MARK}{json}\n# Written by the settings of PinkStarOS.\n[Resolve]\n");
        // Empty values first: they clear what other drop-ins set.
        out.push_str("DNS=\nDomains=\nFallbackDNS=\n");
        if self.mode == Mode::Network {
            // resolved asks these only when the network names no server.
            out.push_str(&format!("FallbackDNS={}\n", self.fallback.join(" ")));
            out.push_str("DNSOverTLS=no\n");
            return Some(out);
        }
        let first: Vec<&str> = match self.mode {
            Mode::Own => self.servers.iter().map(String::as_str).collect(),
            _ => DEFAULT.to_vec(),
        };
        // One list: resolved moves on when a server does not answer.
        for s in first
            .into_iter()
            .chain(self.fallback.iter().map(String::as_str))
        {
            out.push_str(&format!("DNS={s}\n"));
        }
        let encrypted = self.mode != Mode::Own || self.encrypted;
        out.push_str(&format!(
            "DNSOverTLS={}\nDomains=~.\n",
            if encrypted { "yes" } else { "no" }
        ));
        Some(out)
    }
}

fn file(paths: &Paths) -> PathBuf {
    paths.etc.join(FILE)
}

pub fn read(paths: &Paths) -> Dns {
    std::fs::read_to_string(file(paths))
        .ok()
        .and_then(|t| serde_json::from_str(t.lines().next()?.strip_prefix(MARK)?).ok())
        .unwrap_or_default()
}

fn write(paths: &Paths, text: Option<&str>) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let path = file(paths);
    match text {
        Some(t) => {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            config::replace(&path, t.as_bytes())?;
            // resolved reads it as its own user.
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644))?;
            Ok(())
        }
        None => match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        },
    }
}

/// Whether systemd-resolved runs.
pub async fn available(conn: &Connection) -> bool {
    conn.call_method(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        Some("org.freedesktop.DBus"),
        "NameHasOwner",
        &RESOLVED,
    )
    .await
    .is_ok_and(|r| r.body().deserialize::<bool>().unwrap_or(false))
}

async fn reload(conn: &Connection) -> Result<()> {
    conn.call_method(
        Some("org.freedesktop.systemd1"),
        "/org/freedesktop/systemd1",
        Some("org.freedesktop.systemd1.Manager"),
        "ReloadOrRestartUnit",
        &("systemd-resolved.service", "replace"),
    )
    .await
    .map(|_| ())
    .map_err(|e| Error::Failed(e.to_string()))
}

/// Let resolved ask the server of the network itself without encryption. It
/// only gets names of the local domain while other servers are set, and
/// home routers and offices rarely know DNS over TLS.
pub async fn plain_link(conn: &Connection, interface: &str) {
    if !available(conn).await {
        return;
    }
    let index = std::fs::read_to_string(format!("/sys/class/net/{interface}/ifindex"));
    let Some(index) = index.ok().and_then(|i| i.trim().parse::<i32>().ok()) else {
        return;
    };
    let done = conn
        .call_method(
            Some(RESOLVED),
            "/org/freedesktop/resolve1",
            Some("org.freedesktop.resolve1.Manager"),
            "SetLinkDNSOverTLS",
            &(index, "no"),
        )
        .await;
    if let Err(e) = done {
        tracing::info!(interface, error = %e, "local names may not resolve");
    }
}

/// Whether names resolve now, without an answer from a cache.
async fn resolves(conn: &Connection) -> bool {
    const NO_CACHE: u64 = 1 << 12;
    let Ok(rt) = zruntime::SharedRuntime::current() else {
        return false;
    };
    for name in PROBES {
        let body = (0i32, name, 0i32, NO_CACHE);
        let ask = conn.call_method(
            Some(RESOLVED),
            "/org/freedesktop/resolve1",
            Some("org.freedesktop.resolve1.Manager"),
            "ResolveHostname",
            &body,
        );
        if rt
            .timeout(PROBE_TIMEOUT, ask)
            .await
            .is_ok_and(|r| r.is_ok())
        {
            return true;
        }
    }
    false
}

/// Use `dns` from now on. Goes back to what was there if names resolved
/// before and do not any more.
pub async fn set(conn: &Connection, paths: &Paths, dns: &Dns) -> Result<()> {
    dns.check()?;
    if !available(conn).await {
        return Err(Error::Failed("systemd-resolved is not running".into()));
    }
    let worked = resolves(conn).await;
    let old = std::fs::read_to_string(file(paths)).ok();
    write(paths, dns.drop_in().as_deref())?;
    let mut result = reload(conn).await;
    if result.is_ok() && worked && !resolves(conn).await {
        result = Err(Error::Timeout);
    }
    if result.is_err() {
        write(paths, old.as_deref())?;
        reload(conn).await?;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_needs_no_file_and_others_come_back() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let paths = Paths {
            etc: dir.path().to_owned(),
            ..Paths::default()
        };
        assert_eq!(read(&paths), Dns::default());
        assert_eq!(Dns::default().drop_in(), None);
        let own = Dns {
            mode: Mode::Own,
            servers: vec!["9.9.9.9#dns.quad9.net".into()],
            ..Dns::default()
        };
        let text = own.drop_in().unwrap_or_default();
        assert!(text.contains("\nDNS=9.9.9.9#dns.quad9.net\nDNS=1.1.1.1\nDNSOverTLS=yes\n"));
        write(&paths, Some(&text))?;
        assert_eq!(read(&paths), own);
        write(&paths, None)?;
        write(&paths, None)?;
        assert_eq!(read(&paths), Dns::default());
        Ok(())
    }

    #[test]
    fn the_network_decides_alone() {
        let d = Dns {
            mode: Mode::Network,
            ..Dns::default()
        };
        let text = d.drop_in().unwrap_or_default();
        assert!(text.contains("FallbackDNS=1.1.1.1\n") && !text.contains("DNS=85."));
        assert!(!text.contains("Domains=~."));
    }

    #[test]
    fn only_addresses_are_taken() {
        for good in ["1.1.1.1", "2a06::1", "9.9.9.9#dns.quad9.net"] {
            assert!(valid(good), "{good}");
        }
        for bad in [
            "",
            "dns.x.de",
            "1.1.1.1 2.2.2.2",
            "1.1.1.1#",
            "1.1.1.1#a\nDNS=2.2.2.2",
        ] {
            assert!(!valid(bad), "{bad}");
        }
    }
}
