// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The control socket of a wpa_supplicant interface.

use std::{
    io,
    os::linux::net::SocketAddrExt,
    os::unix::net::{SocketAddr, UnixDatagram},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

use crate::{
    parse::{self, Network},
    state::AccessPoint,
    Error, Result,
};

const REPLY_TIMEOUT: Duration = Duration::from_secs(5);
/// Id, BSSID, frequency, level, flags and SSID of a `BSS` reply.
const BSS_MASK: u32 = 0x1887;
/// More access points than anyone sees; ends a list that never does.
const BSS_MAX: usize = 1024;

pub struct Ctrl {
    socket: UnixDatagram,
}

impl Ctrl {
    pub fn open(dir: &Path, interface: &str) -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        // The supplicant answers to the address of the sender. An abstract
        // one leaves no file behind.
        let name = format!(
            "pinkstar-netd-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let socket = UnixDatagram::bind_addr(&SocketAddr::from_abstract_name(name)?)?;
        socket.connect(dir.join(interface))?;
        Ok(Self { socket })
    }

    fn receive(&self, deadline: Instant) -> io::Result<Option<String>> {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(None);
        }
        self.socket.set_read_timeout(Some(left))?;
        let mut buf = vec![0; 8192];
        match self.socket.recv(&mut buf) {
            Ok(n) => Ok(Some(String::from_utf8_lossy(&buf[..n]).into_owned())),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                Ok(None)
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => Ok(Some("<".into())),
            Err(e) => Err(e),
        }
    }

    /// Sends a command and returns the reply. The command may hold a
    /// password and appears in no message.
    pub fn request(&self, command: &str) -> Result<String> {
        self.socket.send(command.as_bytes())?;
        let deadline = Instant::now() + REPLY_TIMEOUT;
        while let Some(reply) = self.receive(deadline)? {
            // Events of an attached socket start with their level: `<3>…`.
            if !reply.starts_with('<') {
                return Ok(reply);
            }
        }
        Err(Error::Failed("wpa_supplicant does not answer".into()))
    }

    /// Like [`Ctrl::request`] for commands answered with `OK`; `what` names
    /// the command in the error.
    pub fn order(&self, what: &str, command: &str) -> Result<()> {
        match self.request(command)?.trim() {
            "OK" => Ok(()),
            _ => Err(Error::Failed(format!("wpa_supplicant refused: {what}"))),
        }
    }

    /// Receive events on this socket from now on.
    pub fn attach(&self) -> Result<()> {
        self.order("attach", "ATTACH")
    }

    /// The next event without its level, `None` when `deadline` passed.
    pub fn event(&self, deadline: Instant) -> io::Result<Option<String>> {
        while let Some(text) = self.receive(deadline)? {
            if let Some((_, event)) = text.split_once('>') {
                return Ok(Some(event.to_owned()));
            }
        }
        Ok(None)
    }

    pub fn networks(&self) -> Result<Vec<Network>> {
        let mut all = parse::networks(&self.request("LIST_NETWORKS")?);
        // A reply holds about 4 KiB; the rest follows after the last id.
        while let Some(last) = all.last().map(|n| n.id) {
            let more = parse::networks(&self.request(&format!("LIST_NETWORKS LAST_ID={last}"))?);
            let more: Vec<Network> = more.into_iter().filter(|n| n.id > last).collect();
            if more.is_empty() {
                break;
            }
            all.extend(more);
        }
        Ok(all)
    }

    pub fn access_points(&self) -> Result<Vec<AccessPoint>> {
        let mut out = Vec::new();
        let mut next = "FIRST".to_owned();
        while out.len() < BSS_MAX {
            let reply = self.request(&format!("BSS {next} MASK={BSS_MASK:#x}"))?;
            let Some((id, ap)) = parse::bss(&reply) else {
                break;
            };
            out.push(ap);
            next = format!("NEXT-{id}");
        }
        Ok(out)
    }
}
