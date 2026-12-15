// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The private link between the panel and `pinkstar-notifyd`: the bell in
//! the panel shows the history and the do-not-disturb state the daemon
//! owns, and sends back what the user does with them.
//!
//! JSON, one message per line, over the Unix socket
//! `$XDG_RUNTIME_DIR/pinkstaros/notifyd.sock` (only for the user).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub const SOCKET_NAME: &str = "notifyd.sock";

pub fn socket_path() -> Option<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").filter(|p| !p.is_empty())?;
    Some(PathBuf::from(runtime).join("pinkstaros").join(SOCKET_NAME))
}

/// A notification in the bell's list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryItem {
    pub id: u32,
    pub app: String,
    pub icon: String,
    pub summary: String,
    pub body: String,
    pub received: i64,
    #[serde(default)]
    pub critical: bool,
}

/// What the bell shows.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Summary {
    pub serving: bool,
    pub do_not_disturb: bool,
    /// Newest first.
    pub history: Vec<HistoryItem>,
}

/// From the panel to the daemon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "kebab-case")]
pub enum Request {
    /// Send a summary now and after every change.
    Subscribe,
    Clear,
    DoNotDisturb {
        on: bool,
    },
    Dismiss {
        id: u32,
    },
    Invoke {
        id: u32,
        key: String,
    },
    QuietOsd,
}

/// From the daemon to the panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "msg", rename_all = "kebab-case")]
pub enum Message {
    Summary(Summary),
}

/// One line of JSON with the newline.
pub fn encode<T: Serialize>(value: &T) -> Option<String> {
    let mut s = serde_json::to_string(value).ok()?;
    s.push('\n');
    Some(s)
}

pub fn decode<'a, T: Deserialize<'a>>(line: &'a str) -> Option<T> {
    serde_json::from_str(line.trim_end()).ok()
}

/// Splits a byte stream into lines; keeps an incomplete tail for later
/// and refuses to grow without bound.
#[derive(Debug, Default)]
pub struct LineBuffer {
    buf: Vec<u8>,
}

/// Longest line accepted; a client that sends more is broken.
pub const MAX_LINE: usize = 1 << 20;

impl LineBuffer {
    /// Append bytes and return the complete lines, or `None` when a line
    /// exceeds [`MAX_LINE`].
    pub fn push(&mut self, bytes: &[u8]) -> Option<Vec<String>> {
        self.buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        while let Some(i) = self.buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=i).collect();
            out.push(String::from_utf8_lossy(&line[..line.len() - 1]).into_owned());
        }
        (self.buf.len() <= MAX_LINE).then_some(out)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn messages_round_trip() {
        for r in [
            Request::Subscribe,
            Request::Clear,
            Request::DoNotDisturb { on: true },
            Request::Dismiss { id: 4 },
            Request::Invoke {
                id: 2,
                key: "default".into(),
            },
            Request::QuietOsd,
        ] {
            let line = encode(&r).unwrap();
            assert!(line.ends_with('\n'));
            assert_eq!(decode::<Request>(&line), Some(r));
        }
        let m = Message::Summary(Summary {
            serving: true,
            do_not_disturb: false,
            history: vec![HistoryItem {
                id: 1,
                app: "Mail".into(),
                icon: "mail-unread".into(),
                summary: "Neue Nachricht".into(),
                body: "Hallo".into(),
                received: 5,
                critical: false,
            }],
        });
        assert_eq!(decode::<Message>(&encode(&m).unwrap()), Some(m));
        assert_eq!(decode::<Request>("{\"cmd\":\"nope\"}"), None);
    }

    #[test]
    fn line_buffer_splits_and_limits() {
        let mut b = LineBuffer::default();
        assert_eq!(b.push(b"ab").unwrap(), Vec::<String>::new());
        assert_eq!(b.push(b"c\nde\nf").unwrap(), ["abc", "de"]);
        assert_eq!(b.push(b"\n").unwrap(), ["f"]);
        assert!(b.push(&vec![b'x'; MAX_LINE + 1]).is_none());
    }
}
