// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Miracast over a network both sides are already in (MS-MICE): computers
//! with Windows and many projectors take it. We knock at the display and say
//! where we are; it then connects to us, see [`crate::wfd`].

use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::time::{Duration, Instant};

use crate::control::Error;

/// How these displays announce themselves.
pub const SERVICE: &str = "_display._tcp.local";

const VERSION: u8 = 1;
const SOURCE_READY: u8 = 1;
const STOP_PROJECTION: u8 = 2;

const FRIENDLY_NAME: u8 = 0;
const RTSP_PORT: u8 = 2;
const SOURCE_ID: u8 = 3;

const CONNECT: Duration = Duration::from_secs(5);
/// A person may have to allow it at the display first.
const KNOCK: Duration = Duration::from_secs(30);
const TICK: Duration = Duration::from_millis(100);

/// Who we are, as the display shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub name: String,
    pub id: [u8; 16],
}

fn message(command: u8, parts: &[(u8, Vec<u8>)]) -> Vec<u8> {
    let mut out = vec![0, 0, VERSION, command];
    for (kind, value) in parts {
        out.push(*kind);
        out.extend_from_slice(&(value.len() as u16).to_be_bytes());
        out.extend_from_slice(value);
    }
    let size = (out.len() as u16).to_be_bytes();
    out[..2].copy_from_slice(&size);
    out
}

impl Source {
    fn name_part(&self) -> (u8, Vec<u8>) {
        // Long names only fill the screen of the display.
        let name = self.name.encode_utf16().take(128);
        (FRIENDLY_NAME, name.flat_map(u16::to_le_bytes).collect())
    }

    fn ready(&self, port: u16) -> Vec<u8> {
        let parts = [
            self.name_part(),
            (RTSP_PORT, port.to_be_bytes().to_vec()),
            (SOURCE_ID, self.id.to_vec()),
        ];
        message(SOURCE_READY, &parts)
    }

    fn stop(&self) -> Vec<u8> {
        message(
            STOP_PROJECTION,
            &[self.name_part(), (SOURCE_ID, self.id.to_vec())],
        )
    }
}

/// The port a [`SOURCE_READY`] names, for displays of our own in tests.
pub fn ready_port(message: &[u8]) -> Option<u16> {
    if message.get(3) != Some(&SOURCE_READY) {
        return None;
    }
    let mut rest = message.get(4..)?;
    loop {
        let (kind, length) = (*rest.first()?, [*rest.get(1)?, *rest.get(2)?]);
        let end = 3 + usize::from(u16::from_be_bytes(length));
        let value = rest.get(3..end)?;
        if kind == RTSP_PORT {
            return Some(u16::from_be_bytes(value.try_into().ok()?));
        }
        rest = rest.get(end..)?;
    }
}

/// The open door at the display; it stays open while the picture runs.
pub struct Knock {
    link: TcpStream,
    source: Source,
}

impl Knock {
    /// Asks the display to connect to us and waits until it does. Ends early
    /// when `stop` says so.
    pub fn wait(
        address: SocketAddr,
        source: Source,
        port: u16,
        stop: impl Fn() -> bool,
    ) -> Result<(Self, TcpStream), Error> {
        let unreachable = |e: std::io::Error| Error::Unreachable(e.to_string());
        let mut link = TcpStream::connect_timeout(&address, CONNECT).map_err(unreachable)?;
        let here = link.local_addr().map_err(unreachable)?.ip();
        // The usual port may be taken, for one by another program for this.
        let listener = TcpListener::bind((here, port))
            .or_else(|_| TcpListener::bind((here, 0)))
            .map_err(unreachable)?;
        let port = listener.local_addr().map_err(unreachable)?.port();
        listener.set_nonblocking(true).map_err(unreachable)?;
        link.set_read_timeout(Some(TICK)).map_err(unreachable)?;
        link.write_all(&source.ready(port)).map_err(unreachable)?;
        let me = Self { link, source };
        let end = Instant::now() + KNOCK;
        while Instant::now() < end && !stop() {
            match listener.accept() {
                // Others in the network have no business here.
                Ok((tv, from)) if same(from.ip(), address.ip()) => {
                    tv.set_nonblocking(false).map_err(unreachable)?;
                    tv.set_read_timeout(Some(TICK)).map_err(unreachable)?;
                    let _ = tv.set_nodelay(true);
                    return Ok((me, tv));
                }
                Ok(_) => continue,
                Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                Err(e) => return Err(unreachable(e)),
            }
            if me.closed() {
                return Err(Error::Refused("the display said no".into()));
            }
        }
        Err(Error::Timeout)
    }

    /// Waits a moment; whether the display closed the door.
    fn closed(&self) -> bool {
        let mut buf = [0u8; 256];
        match (&self.link).read(&mut buf) {
            Ok(0) => true,
            Ok(_) => false,
            Err(e) => !matches!(
                e.kind(),
                ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
            ),
        }
    }

    /// Tells the display that it is over.
    pub fn stop(mut self) {
        let _ = self.link.write_all(&self.source.stop());
    }
}

fn same(a: IpAddr, b: IpAddr) -> bool {
    a.to_canonical() == b.to_canonical()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source() -> Source {
        Source {
            name: "Büro".into(),
            id: [7; 16],
        }
    }

    #[test]
    fn the_greeting_says_who_and_where() {
        let m = source().ready(7236);
        assert_eq!(usize::from(u16::from_be_bytes([m[0], m[1]])), m.len());
        assert_eq!(&m[2..7], &[1, 1, 0, 0, 8]);
        assert_eq!(
            &m[7..15],
            "B\0\u{fc}\0r\0o\0"
                .chars()
                .map(|c| c as u8)
                .collect::<Vec<_>>()
        );
        assert_eq!(ready_port(&m), Some(7236));
        assert_eq!(ready_port(&source().stop()), None);
        assert_eq!(ready_port(&m[..9]), None);
    }

    #[test]
    fn the_display_comes_back() {
        let door = TcpListener::bind(("127.0.0.1", 0)).unwrap_or_else(|e| panic!("{e}"));
        let address = door.local_addr().unwrap_or_else(|e| panic!("{e}"));
        let tv = std::thread::spawn(move || {
            let (mut link, _) = door.accept().unwrap_or_else(|e| panic!("{e}"));
            let mut buf = [0u8; 256];
            let n = link.read(&mut buf).unwrap_or_default();
            let port = ready_port(&buf[..n]).unwrap_or_default();
            let back = TcpStream::connect(("127.0.0.1", port)).unwrap_or_else(|e| panic!("{e}"));
            let n = link.read(&mut buf).unwrap_or_default();
            drop(back);
            buf[..n].to_vec()
        });
        let (knock, _link) =
            Knock::wait(address, source(), 0, || false).unwrap_or_else(|e| panic!("{e}"));
        knock.stop();
        assert_eq!(tv.join().ok(), Some(source().stop()));
    }

    #[test]
    fn a_closed_door_is_a_no() {
        let door = TcpListener::bind(("127.0.0.1", 0)).unwrap_or_else(|e| panic!("{e}"));
        let address = door.local_addr().unwrap_or_else(|e| panic!("{e}"));
        std::thread::spawn(move || drop(door.accept()));
        let result = Knock::wait(address, source(), 0, || false).map(|_| ());
        assert!(matches!(
            result,
            Err(Error::Refused(_) | Error::Unreachable(_))
        ));
    }
}
