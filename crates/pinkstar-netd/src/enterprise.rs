// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Networks with a login of their own (802.1X), as in schools and
//! companies: method, identity, password and the certificate that proves
//! the server is the right one.

use std::{
    collections::HashMap,
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

use crate::{config, parse, Error, Paths, Result};

/// Certificates of the system, for servers with a public one.
const SYSTEM_CA: &str = "/etc/ssl/certs/ca-certificates.crt";
const PEM_MAX: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Peap,
    Ttls,
    Pwd,
    Tls,
}

/// Which certificates the login server may show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ca {
    /// Any: the password can reach a stranger's access point.
    Unchecked,
    System,
    Pem(String),
}

#[derive(Clone, PartialEq, Eq)]
pub struct Enterprise {
    pub method: Method,
    /// Login inside the tunnel: `MSCHAPV2`, `PAP`, `GTC`, `MD5` …
    pub phase2: String,
    pub identity: String,
    pub anonymous: String,
    /// Also the password of the key for TLS.
    pub password: String,
    pub ca: Ca,
    /// End of the server name in its certificate.
    pub domain: String,
    /// PKCS#12 file with certificate and key for TLS.
    pub key: Option<Vec<u8>>,
}

impl Enterprise {
    /// From the options of the bus call.
    pub fn from_options(o: &HashMap<String, String>) -> Result<Self> {
        let get = |k: &str| o.get(k).cloned().unwrap_or_default();
        let bad = |m: &str| Error::Invalid(m.to_owned());
        let method = match get("eap").as_str() {
            "peap" => Method::Peap,
            "ttls" => Method::Ttls,
            "pwd" => Method::Pwd,
            "tls" => Method::Tls,
            _ => return Err(bad("unknown login method")),
        };
        let phase2 = get("phase2").to_ascii_uppercase();
        let known = ["MSCHAPV2", "PAP", "MSCHAP", "CHAP", "GTC", "MD5"];
        if matches!(method, Method::Peap | Method::Ttls) && !known.contains(&phase2.as_str()) {
            return Err(bad("unknown inner login method"));
        }
        let key = match get("key").as_str() {
            "" => None,
            hex => Some(parse::unhex(hex).ok_or_else(|| bad("the key is damaged"))?),
        };
        if method == Method::Tls && key.is_none() {
            return Err(bad("this method needs a certificate with its key"));
        }
        let out = Self {
            method,
            phase2,
            identity: get("identity"),
            anonymous: get("anonymous"),
            password: get("password"),
            ca: match get("ca").as_str() {
                "" => Ca::Unchecked,
                "system" => Ca::System,
                pem => Ca::Pem(pem.to_owned()),
            },
            domain: get("domain"),
            key,
        };
        out.check()?;
        Ok(out)
    }

    /// No value may end its line; the last quote of a line ends a value, so
    /// quotes inside are fine.
    fn check(&self) -> Result<()> {
        let bad = |m: &str| Err(Error::Invalid(m.into()));
        for v in [
            &self.identity,
            &self.anonymous,
            &self.password,
            &self.domain,
        ] {
            if v.len() > 512 || v.chars().any(char::is_control) {
                return bad("a field has characters that are not allowed");
            }
        }
        if self.identity.is_empty() {
            return bad("the identity is missing");
        }
        // With a public certificate anyone can have one.
        if self.ca == Ca::System && self.domain.is_empty() {
            return bad("certificates of the system need the domain of the server");
        }
        if let Ca::Pem(p) = &self.ca {
            if p.len() > PEM_MAX || !p.contains("-----BEGIN CERTIFICATE-----") {
                return bad("the certificate is not in PEM format");
            }
        }
        Ok(())
    }

    /// Store certificate and key of the network and return the settings
    /// for wpa_supplicant that name them.
    pub fn settings(&self, paths: &Paths, ssid: &[u8]) -> Result<Vec<(&'static str, String)>> {
        let files = Files::new(paths, ssid);
        files.write(self)?;
        let quoted = |v: &str| format!("\"{v}\"");
        let mut out = vec![
            ("key_mgmt", "WPA-EAP WPA-EAP-SHA256".to_owned()),
            ("ieee80211w", "1".into()),
            (
                "eap",
                match self.method {
                    Method::Peap => "PEAP",
                    Method::Ttls => "TTLS",
                    Method::Pwd => "PWD",
                    Method::Tls => "TLS",
                }
                .into(),
            ),
            ("identity", quoted(&self.identity)),
        ];
        if !self.anonymous.is_empty() {
            out.push(("anonymous_identity", quoted(&self.anonymous)));
        }
        match self.method {
            Method::Tls => {
                out.push(("private_key", quoted(&files.key.display().to_string())));
                out.push(("private_key_passwd", quoted(&self.password)));
            }
            _ => out.push(("password", quoted(&self.password))),
        }
        if matches!(self.method, Method::Peap | Method::Ttls) {
            out.push(("phase2", quoted(&format!("auth={}", self.phase2))));
        }
        if self.method != Method::Pwd {
            match &self.ca {
                Ca::Unchecked => {}
                Ca::System => out.push(("ca_cert", quoted(SYSTEM_CA))),
                Ca::Pem(_) => out.push(("ca_cert", quoted(&files.ca.display().to_string()))),
            }
            if !self.domain.is_empty() {
                out.push(("domain_suffix_match", quoted(&self.domain)));
            }
        }
        Ok(out)
    }

    /// The network for iwd (`/var/lib/iwd/<name>.8021x`).
    pub fn iwd_profile(&self, paths: &Paths, ssid: &[u8]) -> Result<String> {
        let files = Files::new(paths, ssid);
        files.write(self)?;
        let outer = if self.anonymous.is_empty() {
            &self.identity
        } else {
            &self.anonymous
        };
        let method = match self.method {
            Method::Peap => "PEAP",
            Method::Ttls => "TTLS",
            Method::Pwd => "PWD",
            Method::Tls => "TLS",
        };
        let mut out = format!("[Security]\nEAP-Method={method}\n");
        let mut line = |k: &str, v: &str| out.push_str(&format!("EAP-{k}={}\n", ini(v)));
        match self.method {
            Method::Pwd => {
                line("Identity", &self.identity);
                line("Password", &self.password);
            }
            Method::Tls => {
                line("Identity", &self.identity);
                line("TLS-ClientKeyBundle", &files.key.display().to_string());
                line("TLS-ClientKeyPassphrase", &self.password);
            }
            Method::Peap | Method::Ttls => {
                line("Identity", outer);
                // The tunnel of TTLS carries plain logins, PEAP only EAP.
                let inner = match (self.method, self.phase2.as_str()) {
                    (Method::Ttls, "PAP" | "CHAP" | "MSCHAP" | "MSCHAPV2") => {
                        format!("Tunneled-{}", self.phase2.replace("V2", "v2"))
                    }
                    _ => self.phase2.clone(),
                };
                line(&format!("{method}-Phase2-Method"), &inner);
                line(&format!("{method}-Phase2-Identity"), &self.identity);
                line(&format!("{method}-Phase2-Password"), &self.password);
            }
        }
        if self.method != Method::Pwd {
            match &self.ca {
                Ca::Unchecked => {}
                Ca::System => line(&format!("{method}-CACert"), SYSTEM_CA),
                Ca::Pem(_) => line(&format!("{method}-CACert"), &files.ca.display().to_string()),
            }
            if !self.domain.is_empty() {
                // iwd compares whole names; the pattern covers hosts below.
                let mask = format!("{0};*.{0}", self.domain);
                out.push_str(&format!("EAP-{method}-ServerDomainMask={mask}\n"));
            }
        }
        out.push_str("\n[Settings]\nAutoConnect=true\n");
        Ok(out)
    }

    /// The network for ConnMan (`/var/lib/connman/pinkstar-<name>.config`).
    pub fn connman_profile(&self, paths: &Paths, ssid: &[u8]) -> Result<String> {
        let files = Files::new(paths, ssid);
        files.write(self)?;
        let hex = parse::hex(ssid);
        let mut out =
            format!("[service_pinkstar_{hex}]\nType=wifi\nSSID={hex}\nSecurity=ieee8021x\n");
        let mut line = |k: &str, v: &str| out.push_str(&format!("{k}={}\n", ini(v)));
        line(
            "EAP",
            match self.method {
                Method::Peap => "peap",
                Method::Ttls => "ttls",
                Method::Tls => "tls",
                Method::Pwd => {
                    return Err(Error::Invalid("ConnMan does not know this method".into()))
                }
            },
        );
        line("Identity", &self.identity);
        if !self.anonymous.is_empty() {
            line("AnonymousIdentity", &self.anonymous);
        }
        if self.method == Method::Tls {
            line("PrivateKeyFile", &files.key.display().to_string());
            line("PrivateKeyPassphrase", &self.password);
            line("ClientCertFile", &files.key.display().to_string());
        } else {
            line("Phase2", &self.phase2);
            line("Passphrase", &self.password);
        }
        match &self.ca {
            Ca::Unchecked => {}
            Ca::System => line("CACertFile", SYSTEM_CA),
            Ca::Pem(_) => line("CACertFile", &files.ca.display().to_string()),
        }
        if !self.domain.is_empty() {
            line("DomainSuffixMatch", &self.domain);
        }
        Ok(out)
    }
}

/// A value in the key files of iwd and ConnMan: both read backslashes and
/// leading blanks in a special way.
fn ini(v: &str) -> String {
    let escaped = v.replace('\\', "\\\\");
    match escaped.strip_prefix(' ') {
        Some(rest) => format!("\\s{rest}"),
        None => escaped,
    }
}

/// Certificate and key files of a network.
pub struct Files {
    dir: PathBuf,
    pub ca: PathBuf,
    pub key: PathBuf,
}

impl Files {
    pub fn new(paths: &Paths, ssid: &[u8]) -> Self {
        let dir = paths.etc.join("pinkstaros/wifi");
        let name = parse::hex(ssid);
        Self {
            ca: dir.join(format!("{name}-ca.pem")),
            key: dir.join(format!("{name}-key.p12")),
            dir,
        }
    }

    fn write(&self, e: &Enterprise) -> Result<()> {
        let key = e.key.as_deref().filter(|_| e.method == Method::Tls);
        let pem = match &e.ca {
            Ca::Pem(p) => Some(p.as_bytes()),
            _ => None,
        };
        if key.is_some() || pem.is_some() {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o755)
                .create(&self.dir)?;
        }
        for (path, data) in [(&self.ca, pem), (&self.key, key)] {
            match data {
                Some(d) => config::replace(path, d)?,
                None => remove(path)?,
            }
        }
        Ok(())
    }

    /// The files as they are, to put back when a new login fails.
    pub fn load(&self) -> [(&Path, Option<Vec<u8>>); 2] {
        [&self.ca, &self.key].map(|p| (p.as_path(), fs::read(p).ok()))
    }

    pub fn restore(saved: [(&Path, Option<Vec<u8>>); 2]) -> Result<()> {
        for (path, data) in saved {
            match data {
                Some(d) => config::replace(path, &d)?,
                None => remove(path)?,
            }
        }
        Ok(())
    }

    pub fn remove(&self) -> Result<()> {
        remove(&self.ca)?;
        remove(&self.key)
    }
}

fn remove(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// File name iwd uses: plain when it has only letters, digits and a few
/// signs, the bytes as hex after `=` otherwise.
pub fn iwd_name(ssid: &[u8]) -> String {
    let plain = ssid
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || b"-_ ".contains(b));
    if plain {
        String::from_utf8_lossy(ssid).into_owned()
    } else {
        format!("={}", parse::hex(ssid))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        let school = [
            ("eap", "peap"),
            ("phase2", "mschapv2"),
            ("identity", "example.name@edu.pinkstaros.local"),
            ("password", "geheim \"1\""),
            ("domain", "musterschule.schule.paedml"),
            (
                "ca",
                "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n",
            ),
        ];
        school
            .iter()
            .chain(pairs)
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    fn paths(dir: &Path) -> Paths {
        Paths {
            etc: dir.to_owned(),
            ..Paths::default()
        }
    }

    #[test]
    fn a_school_network_in_every_format() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let p = paths(dir.path());
        let e = Enterprise::from_options(&options(&[]))?;
        let s: HashMap<_, _> = e.settings(&p, b"EDU@X")?.into_iter().collect();
        assert_eq!(s["eap"], "PEAP");
        assert_eq!(s["phase2"], "\"auth=MSCHAPV2\"");
        assert_eq!(s["password"], "\"geheim \"1\"\"");
        assert_eq!(s["domain_suffix_match"], "\"musterschule.schule.paedml\"");
        assert!(!s.contains_key("anonymous_identity"));
        let ca = Files::new(&p, b"EDU@X").ca;
        assert_eq!(s["ca_cert"], format!("\"{}\"", ca.display()));
        assert!(fs::read_to_string(&ca)?.contains("BEGIN CERTIFICATE"));

        let iwd = e.iwd_profile(&p, b"EDU@X")?;
        assert!(iwd.contains("EAP-PEAP-Phase2-Method=MSCHAPV2\n"));
        assert!(iwd.contains("EAP-Identity=example.name@edu.pinkstaros.local\n"));
        assert_eq!(iwd_name(b"EDU@X"), "=4544554058");
        assert_eq!(iwd_name(b"Mein Netz"), "Mein Netz");
        let connman = e.connman_profile(&p, b"EDU@X")?;
        assert!(connman.contains("EAP=peap\n") && connman.contains("Phase2=MSCHAPV2\n"));

        Files::new(&p, b"EDU@X").remove()?;
        assert!(!ca.exists());
        Ok(())
    }

    #[test]
    fn unsafe_or_broken_options_are_refused() {
        let bad = |pairs: &[(&str, &str)]| Enterprise::from_options(&options(pairs)).is_err();
        assert!(!bad(&[]));
        assert!(bad(&[("identity", "a\nnetwork={")]));
        assert!(bad(&[("identity", "")]));
        assert!(bad(&[("eap", "leap")]));
        assert!(bad(&[("phase2", "x")]));
        assert!(bad(&[("ca", "/etc/shadow")]));
        assert!(bad(&[("ca", "system"), ("domain", "")]));
        assert!(!bad(&[("ca", "system")]));
        assert!(bad(&[("eap", "tls")]));
        assert!(!bad(&[("eap", "tls"), ("key", "3082")]));
    }
}
