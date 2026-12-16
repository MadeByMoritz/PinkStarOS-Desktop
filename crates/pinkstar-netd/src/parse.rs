// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The text replies of wpa_supplicant's control interface.

use std::collections::HashMap;

use crate::state::{AccessPoint, Link, Security};

/// `key=value` lines (`STATUS`, `BSS`).
pub fn pairs(text: &str) -> HashMap<&str, &str> {
    text.lines().filter_map(|l| l.split_once('=')).collect()
}

/// Undo `printf_encode` of wpa_supplicant.
pub fn unescape(text: &str) -> Vec<u8> {
    let b = text.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'\\' || i + 1 >= b.len() {
            out.push(b[i]);
            i += 1;
            continue;
        }
        i += 2;
        match b[i - 1] {
            b'n' => out.push(b'\n'),
            b'r' => out.push(b'\r'),
            b't' => out.push(b'\t'),
            b'e' => out.push(0x1b),
            b'x' => {
                let hex = b.get(i..i + 2).and_then(|h| std::str::from_utf8(h).ok());
                if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    out.push(v);
                    i += 2;
                }
            }
            c => out.push(c),
        }
    }
    out
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

pub fn security(flags: &str) -> Security {
    let has = |s| flags.contains(s);
    if has("EAP") {
        Security::Enterprise
    } else if has("SAE") {
        Security::Sae
    } else if has("PSK") {
        Security::Wpa
    } else if has("OWE") {
        Security::Owe
    } else if has("WEP") {
        Security::Wep
    } else {
        Security::Open
    }
}

/// Signal level in dBm as percent. Some drivers report percent already.
pub fn strength(level: i32) -> u8 {
    let percent = if level > 0 { level } else { 2 * (level + 100) };
    u8::try_from(percent.clamp(0, 100)).unwrap_or(0)
}

/// One `BSS` reply with its id; `None` at the end of the list.
pub fn bss(text: &str) -> Option<(u32, AccessPoint)> {
    let p = pairs(text);
    let id = p.get("id")?.parse().ok()?;
    let ssid = unescape(p.get("ssid").unwrap_or(&""));
    Some((
        id,
        AccessPoint {
            bssid: (*p.get("bssid")?).to_owned(),
            // Hidden networks send nothing or zeros.
            ssid: if ssid.iter().all(|b| *b == 0) {
                Vec::new()
            } else {
                ssid
            },
            frequency: p.get("freq").and_then(|f| f.parse().ok()).unwrap_or(0),
            strength: strength(p.get("level").and_then(|l| l.parse().ok()).unwrap_or(-100)),
            security: security(p.get("flags").unwrap_or(&"")),
        },
    ))
}

/// A line of `LIST_NETWORKS`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Network {
    pub id: u32,
    pub ssid: Vec<u8>,
    pub current: bool,
    pub disabled: bool,
}

pub fn networks(text: &str) -> Vec<Network> {
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let mut f = l.split('\t');
            let id = f.next()?.parse().ok()?;
            let ssid = unescape(f.next()?);
            let flags = f.nth(1).unwrap_or("");
            Some(Network {
                id,
                ssid,
                current: flags.contains("[CURRENT]"),
                disabled: flags.contains("[DISABLED]"),
            })
        })
        .collect()
}

pub fn link(state: &str) -> Link {
    match state {
        "COMPLETED" => Link::Connected,
        "AUTHENTICATING" | "ASSOCIATING" | "ASSOCIATED" | "4WAY_HANDSHAKE" | "GROUP_HANDSHAKE" => {
            Link::Connecting
        }
        "INTERFACE_DISABLED" => Link::Off,
        _ => Link::Disconnected,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaped_names() {
        assert_eq!(unescape(r"Caf\xc3\xa9"), "Café".as_bytes());
        assert_eq!(unescape(r#"a\"b\\c\x"#), br#"a"b\c"#);
        assert_eq!(unhex(&hex(b"a\0b")), Some(b"a\0b".to_vec()));
        assert_eq!(unhex("abc"), None);
        assert_eq!(unhex("zz"), None);
    }

    #[test]
    fn security_of_flags() {
        assert_eq!(security("[WPA2-PSK-CCMP][ESS]"), Security::Wpa);
        assert_eq!(security("[WPA2-PSK+SAE-CCMP][ESS]"), Security::Sae);
        assert_eq!(security("[WPA2-EAP-CCMP][ESS]"), Security::Enterprise);
        assert_eq!(security("[WEP][ESS]"), Security::Wep);
        assert_eq!(security("[RSN-OWE-CCMP][ESS]"), Security::Owe);
        assert_eq!(security("[WPS][ESS]"), Security::Open);
    }

    #[test]
    fn access_points_and_networks() {
        let (id, ap) = bss("id=3\nbssid=02:00:00:00:00:01\nfreq=2412\nlevel=-60\nflags=[WPA2-PSK-CCMP][ESS]\nssid=a=b\n")
            .unwrap_or_else(|| panic!("bss"));
        assert_eq!((id, ap.strength, ap.frequency), (3, 80, 2412));
        assert_eq!(ap.ssid, b"a=b");
        assert!(bss("").is_none());
        let n = networks("network id / ssid / bssid / flags\n0\tHome\tany\t[CURRENT]\n1\tCaf\\xc3\\xa9\tany\t[DISABLED]\n2\tX\tany\t\n");
        assert_eq!(n.len(), 3);
        assert!(n[0].current && n[1].disabled && !n[2].disabled);
        assert_eq!(n[1].ssid, "Café".as_bytes());
    }
}
