// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `[proxy]` of `desktop.toml`: the way programs take into the network.
//!
//! Programs learn it through the usual variables ([`Proxy::variables`]) and
//! through GSettings, which browsers and GNOME programs read.

use orbit_i18n::mark;
use orbit_xdg::Env;
use serde::{Deserialize, Serialize};

/// Says that the variables below were set by the desktop, so that they may
/// be taken away again. What somebody set by hand is left alone.
pub const MARK: &str = "ORBIT_PROXY";
const HTTP: [&str; 4] = ["http_proxy", "https_proxy", "HTTP_PROXY", "HTTPS_PROXY"];
const ALL: [&str; 2] = ["all_proxy", "ALL_PROXY"];
const EXCEPT: [&str; 2] = ["no_proxy", "NO_PROXY"];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProxyMode {
    #[default]
    Off,
    /// The servers of this section.
    Manual,
    /// A script of the network decides for each address.
    Script,
}

/// Servers between the programs and the network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Proxy {
    pub mode: ProxyMode,
    /// `host:port` for HTTP and HTTPS.
    pub server: String,
    /// `host:port` of a SOCKS server.
    pub socks: String,
    /// Address of the script (PAC); empty asks the network for it.
    pub script: String,
    /// Names and networks that are reached directly.
    pub except: Vec<String>,
}

impl Default for Proxy {
    fn default() -> Self {
        Self {
            mode: ProxyMode::Off,
            server: String::new(),
            socks: String::new(),
            script: String::new(),
            except: ["localhost", "127.0.0.0/8", "::1"].map(Into::into).into(),
        }
    }
}

/// Host and port.
type Address<'a> = (&'a str, u16);

/// Host and port of `host:port`; IPv6 addresses stand in brackets.
pub fn address(text: &str) -> Option<Address<'_>> {
    let (host, port) = text.trim().rsplit_once(':')?;
    let name = match host.strip_prefix('[') {
        Some(v6) => v6.strip_suffix(']').filter(|h| h.contains(':'))?,
        None => Some(host).filter(|h| !h.contains(':'))?,
    };
    let sound = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._:".contains(c));
    let port = port.parse().ok().filter(|p| *p > 0)?;
    sound.then_some((host, port))
}

impl Proxy {
    pub(crate) fn validate(&mut self, notes: &mut Vec<String>) {
        for (value, name) in [(&mut self.server, "server"), (&mut self.socks, "socks")] {
            if !value.is_empty() && address(value).is_none() {
                notes.push(format!("[proxy] {name} = \"{value}\" is not host:port"));
                value.clear();
            }
        }
    }

    /// The servers in use, HTTP first.
    pub fn servers(&self) -> (Option<Address<'_>>, Option<Address<'_>>) {
        if self.mode != ProxyMode::Manual {
            return (None, None);
        }
        (address(&self.server), address(&self.socks))
    }

    /// Variables for programs. An empty value takes away what an earlier
    /// setting left in the session; scripts cannot be told this way.
    pub fn variables(&self) -> Vec<(&'static str, String)> {
        let (http, socks) = self.servers();
        let http = http.map_or(String::new(), |(h, p)| format!("http://{h}:{p}"));
        let socks = socks.map_or(String::new(), |(h, p)| format!("socks5h://{h}:{p}"));
        let on = !http.is_empty() || !socks.is_empty();
        let except = if on {
            self.except.join(",")
        } else {
            String::new()
        };
        let mark = if on { "1" } else { "" };
        HTTP.iter()
            .map(|n| (*n, http.clone()))
            .chain(ALL.iter().map(|n| (*n, socks.clone())))
            .chain(EXCEPT.iter().map(|n| (*n, except.clone())))
            .chain([(MARK, mark.to_owned())])
            .collect()
    }

    /// Whether there is anything to tell programs that have `env`.
    pub fn concerns(&self, env: &Env) -> bool {
        let (http, socks) = self.servers();
        http.is_some() || socks.is_some() || env.get_nonempty(MARK).is_some()
    }

    /// Puts the variables into the environment of a program.
    pub fn apply(&self, env: &mut Env) {
        if !self.concerns(env) {
            return;
        }
        for (name, value) in self.variables() {
            if value.is_empty() {
                env.remove(name);
            } else {
                env.set(name, value);
            }
        }
    }
}

pub(crate) const PROXY_DOCS: &[(&str, &str)] = &[
    (
        "mode",
        mark("\"off\" (direkt), \"manual\" (server und socks) oder \"script\"."),
    ),
    ("server", mark("Server für HTTP und HTTPS, name:port.")),
    ("socks", mark("SOCKS-Server, name:port.")),
    (
        "script",
        mark("Adresse des Skripts (PAC); leer fragt das Netzwerk danach."),
    ),
    (
        "except",
        mark("Namen und Netze, die ohne Proxy erreicht werden."),
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn manual(server: &str, socks: &str) -> Proxy {
        Proxy {
            mode: ProxyMode::Manual,
            server: server.into(),
            socks: socks.into(),
            ..Proxy::default()
        }
    }

    #[test]
    fn addresses_need_a_port() {
        assert_eq!(
            address("proxy.schule.de:3128"),
            Some(("proxy.schule.de", 3128))
        );
        assert_eq!(address("[fe80::1]:80"), Some(("[fe80::1]", 80)));
        for bad in [
            "proxy",
            "proxy:0",
            "http://proxy:80",
            ":80",
            "fe80::1:80",
            "a b:80",
        ] {
            assert_eq!(address(bad), None, "{bad}");
        }
    }

    #[test]
    fn programs_get_the_variables_and_lose_them_again() {
        let mut env = Env::from_pairs([("PATH", "/bin")]);
        manual("proxy:3128", "").apply(&mut env);
        assert_eq!(env.get_str("https_proxy"), Some("http://proxy:3128"));
        assert_eq!(env.get_str("no_proxy"), Some("localhost,127.0.0.0/8,::1"));
        assert_eq!(env.get("all_proxy"), None);
        manual("", "socks:1080").apply(&mut env);
        assert_eq!(env.get("http_proxy"), None);
        assert_eq!(env.get_str("ALL_PROXY"), Some("socks5h://socks:1080"));
        Proxy::default().apply(&mut env);
        assert_eq!(env.get("all_proxy"), None);
        assert_eq!(env.get(MARK), None);
        assert_eq!(env.get_str("PATH"), Some("/bin"));
    }

    #[test]
    fn a_proxy_set_by_hand_stays() {
        let mut env = Env::from_pairs([("http_proxy", "http://own:1")]);
        Proxy::default().apply(&mut env);
        assert_eq!(env.get_str("http_proxy"), Some("http://own:1"));
    }

    #[test]
    fn broken_servers_are_dropped() {
        let mut p = manual("nonsense", "socks:1080");
        let mut notes = Vec::new();
        p.validate(&mut notes);
        assert_eq!((p.server.as_str(), notes.len()), ("", 1));
        assert_eq!(p.servers(), (None, Some(("socks", 1080))));
    }
}
