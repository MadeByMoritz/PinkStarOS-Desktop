// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Finding displays with multicast DNS (RFC 6762), as a one-shot querier:
//! the questions leave from an ordinary port, so the answers come straight
//! back and no mDNS service has to run or share its port.

use std::collections::BTreeMap;
use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant};

const GROUP: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(224, 0, 0, 251), 5353);
const SERVICE: &str = "_googlecast._tcp.local";
const SERVICES: [&str; 2] = [SERVICE, crate::mice::SERVICE];

const TYPE_A: u16 = 1;
const TYPE_PTR: u16 = 12;
const TYPE_TXT: u16 = 16;
const TYPE_SRV: u16 = 33;

/// Names refer back into the packet; nobody needs more steps than this.
const MAX_JUMPS: usize = 32;

/// How a display takes pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Cast,
    Miracast,
}

/// A display in the network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Display {
    pub way: Way,
    /// Stays the same when the display is renamed or gets a new address.
    pub id: String,
    /// The name its owner gave it.
    pub name: String,
    pub model: String,
    pub address: SocketAddr,
    /// It can show pictures; loudspeakers cannot.
    pub video: bool,
}

/// The bit of the `ca` entry for showing pictures.
const CAN_SHOW: u32 = 1;

/// The question for all displays.
pub fn question() -> Vec<u8> {
    let mut out = vec![0, 0, 0, 0, 0, SERVICES.len() as u8, 0, 0, 0, 0, 0, 0];
    for service in SERVICES {
        for label in service.split('.') {
            out.push(label.len() as u8);
            out.extend_from_slice(label.as_bytes());
        }
        out.push(0);
        out.extend_from_slice(&TYPE_PTR.to_be_bytes());
        // Class IN with the wish for an answer to us alone.
        out.extend_from_slice(&0x8001u16.to_be_bytes());
    }
    out
}

fn u16_at(p: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*p.get(at)?, *p.get(at + 1)?]))
}

/// The name at `at` and where the data after it starts.
fn name_at(p: &[u8], mut at: usize) -> Option<(String, usize)> {
    let mut out = String::new();
    let mut end = None;
    for _ in 0..MAX_JUMPS {
        let len = *p.get(at)? as usize;
        if len == 0 {
            return Some((out, end.unwrap_or(at + 1)));
        }
        if len & 0xC0 == 0xC0 {
            end.get_or_insert(at + 2);
            at = usize::from(u16_at(p, at)? & 0x3FFF);
            continue;
        }
        if !out.is_empty() {
            out.push('.');
        }
        out.push_str(&String::from_utf8_lossy(p.get(at + 1..at + 1 + len)?));
        at += 1 + len;
    }
    None
}

/// The displays an answer describes.
pub fn displays(p: &[u8], from: SocketAddr) -> Vec<Display> {
    read(p, from).unwrap_or_default()
}

fn read(p: &[u8], from: SocketAddr) -> Option<Vec<Display>> {
    let questions = u16_at(p, 4)?;
    let records = u16_at(p, 6)? + u16_at(p, 8)? + u16_at(p, 10)?;
    let mut at = 12;
    for _ in 0..questions {
        at = name_at(p, at)?.1 + 4;
    }
    let mut texts: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut services: BTreeMap<String, (u16, String)> = BTreeMap::new();
    let mut hosts: BTreeMap<String, Ipv4Addr> = BTreeMap::new();
    for _ in 0..records {
        let (name, next) = name_at(p, at)?;
        let kind = u16_at(p, next)?;
        let len = usize::from(u16_at(p, next + 8)?);
        let start = next + 10;
        let data = p.get(start..start + len)?;
        at = start + len;
        match kind {
            TYPE_TXT => {
                let entry = texts.entry(name).or_default();
                let mut rest = data;
                while let Some((&n, tail)) = rest.split_first() {
                    let n = usize::from(n).min(tail.len());
                    let text = String::from_utf8_lossy(&tail[..n]);
                    if let Some((k, v)) = text.split_once('=') {
                        entry.insert(k.to_owned(), v.to_owned());
                    }
                    rest = &tail[n..];
                }
            }
            TYPE_SRV => {
                services.insert(name, (u16_at(p, start + 4)?, name_at(p, start + 6)?.0));
            }
            TYPE_A => {
                if let [a, b, c, d] = *data {
                    hosts.insert(name, Ipv4Addr::new(a, b, c, d));
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for (name, (port, host)) in &services {
        let text = texts.get(name).cloned().unwrap_or_default();
        let get = |key: &str| text.get(key).cloned().unwrap_or_default();
        let address = hosts
            .get(host)
            .map_or(from.ip(), |ip| std::net::IpAddr::V4(*ip));
        let address = SocketAddr::new(address, *port);
        let instance = |service: &str| name.strip_suffix(service)?.strip_suffix('.');
        if let Some(called) = instance(crate::mice::SERVICE) {
            let id = get("container_id");
            out.push(Display {
                way: Way::Miracast,
                id: if id.is_empty() { name.clone() } else { id },
                name: called.to_owned(),
                model: "Miracast".into(),
                address,
                video: true,
            });
            continue;
        }
        // Without its description nobody knows what a Cast device can do.
        if instance(SERVICE).is_none() || !texts.contains_key(name) {
            continue;
        }
        let flags: u32 = get("ca").parse().unwrap_or(0);
        let shown = get("fn");
        out.push(Display {
            way: Way::Cast,
            id: get("id"),
            name: if shown.is_empty() { get("md") } else { shown },
            model: get("md"),
            address,
            video: flags & CAN_SHOW != 0,
        });
    }
    Some(out)
}

/// Asks the network for `time` and reports every display once, as soon as
/// it answers. `found` returns false to stop early.
pub fn search(time: Duration, mut found: impl FnMut(Display) -> bool) -> io::Result<()> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    socket.set_multicast_ttl_v4(255)?;
    let question = question();
    let end = Instant::now() + time;
    let mut ask = Instant::now();
    // Packets get lost; the pause between questions doubles as the
    // standard asks for.
    let mut pause = Duration::from_millis(500);
    let mut known: Vec<String> = Vec::new();
    let mut buf = [0u8; 9000];
    loop {
        let now = Instant::now();
        if now >= end {
            return Ok(());
        }
        if now >= ask {
            socket.send_to(&question, GROUP)?;
            ask = now + pause;
            pause *= 2;
        }
        let wait = ask.min(end).saturating_duration_since(now);
        socket.set_read_timeout(Some(wait.max(Duration::from_millis(10))))?;
        let (len, from) = match socket.recv_from(&mut buf) {
            Ok(r) => r,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) =>
            {
                continue
            }
            Err(e) => return Err(e),
        };
        for d in displays(&buf[..len], from) {
            if known.contains(&d.id) {
                continue;
            }
            known.push(d.id.clone());
            if !found(d) {
                return Ok(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(name: &str) -> Vec<u8> {
        let mut out = Vec::new();
        for l in name.split('.') {
            out.push(l.len() as u8);
            out.extend_from_slice(l.as_bytes());
        }
        out
    }

    /// An answer as devices send it: names point back to earlier ones.
    fn answer() -> Vec<u8> {
        let mut p = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 3];
        let service = p.len();
        p.extend(labels(SERVICE));
        p.push(0);
        let instance_name = [labels("TV-123"), vec![0xC0, service as u8]].concat();
        let mut record = |name: &[u8], kind: u16, data: &[u8]| {
            p.extend_from_slice(name);
            p.extend_from_slice(&kind.to_be_bytes());
            p.extend_from_slice(&[0x80, 1, 0, 0, 0, 120]);
            p.extend_from_slice(&(data.len() as u16).to_be_bytes());
            let at = p.len();
            p.extend_from_slice(data);
            at
        };
        let at = record(&[], TYPE_PTR, &instance_name);
        let instance = [0xC0, at as u8];
        let mut text = Vec::new();
        for t in [
            "id=abc",
            "md=Google TV Streamer",
            "fn=Wohnzimmer",
            "ca=462853",
        ] {
            text.push(t.len() as u8);
            text.extend_from_slice(t.as_bytes());
        }
        record(&instance, TYPE_TXT, &text);
        let srv = [vec![0, 0, 0, 0, 0x1F, 0x49], labels("box.local"), vec![0]].concat();
        let host = record(&instance, TYPE_SRV, &srv) + 6;
        record(&[0xC0, host as u8], TYPE_A, &[192, 168, 0, 9]);
        p
    }

    #[test]
    fn answers_are_read_with_compressed_names() {
        let from = "10.0.0.1:5353".parse().unwrap_or(GROUP.into());
        let p = answer();
        let want = Display {
            way: Way::Cast,
            id: "abc".into(),
            name: "Wohnzimmer".into(),
            model: "Google TV Streamer".into(),
            address: SocketAddr::from(([192, 168, 0, 9], 8009)),
            video: true,
        };
        assert_eq!(displays(&p, from), [want]);
        // Cut off anywhere: no panic, no half display.
        for n in 0..p.len() {
            assert!(displays(&p[..n], from).is_empty());
        }
    }

    #[test]
    fn miracast_displays_are_called_by_their_name() {
        let mut p = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 0];
        p.extend(labels("Beamer Aula"));
        p.extend(labels(crate::mice::SERVICE));
        p.extend([0, 0, TYPE_SRV as u8, 0x80, 1, 0, 0, 0, 120, 0, 8]);
        p.extend([0, 0, 0, 0, 0x1C, 0x52, 0, 0]);
        let from = SocketAddr::from(([10, 0, 0, 5], 5353));
        let found = displays(&p, from);
        assert_eq!(found.len(), 1);
        assert_eq!(
            (found[0].way, found[0].name.as_str()),
            (Way::Miracast, "Beamer Aula")
        );
        assert_eq!(found[0].address, SocketAddr::from(([10, 0, 0, 5], 7250)));
    }

    #[test]
    fn circles_of_names_end() {
        assert_eq!(name_at(&[0xC0, 0], 0), None);
    }
}
