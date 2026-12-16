// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The greeter protocol between `pinkstar-greeterd` and a login front end.
//!
//! Unix stream socket, one JSON object per line (UTF-8, `\n`-terminated,
//! at most [`MAX_LINE`] bytes). Every message carries `"v": 1` and a
//! `"type"`. See `docs/LOGIN.md` for the sequence.
//!
//! Requests are decoded through a flat struct instead of serde's tagged
//! enums: those buffer the whole object in an internal copy first, which
//! would leave a password in memory that nobody wipes. The answer field is
//! borrowed as raw JSON text and unescaped by [`Secret::from_json_literal`]
//! straight into the secret, because `serde_json` would unescape into a
//! scratch buffer it never wipes. [`decode_request`] wipes the input line.

use std::fmt;
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;

use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use crate::flow::FailureReason;
use crate::secret::Secret;
use crate::transaction::Event;

/// Protocol version spoken by this library.
pub const PROTOCOL_VERSION: u32 = 1;
/// Longest accepted line in bytes, newline excluded.
pub const MAX_LINE: usize = 64 * 1024;
/// Environment variable that tells the greeter where the socket is.
pub const SOCKET_ENV: &str = "PINKSTAR_GREETER_SOCKET";
/// Socket path of the system daemon.
pub const DEFAULT_SOCKET: &str = "/run/pinkstar-greeterd/greeter.sock";

/// Front end to daemon.
#[derive(Debug, PartialEq, Eq)]
pub enum Request {
    /// First message; the daemon answers with [`Reply::Hello`].
    Hello {
        /// Free-form client name for the log.
        client: String,
    },
    /// Ask for [`Reply::Users`].
    ListUsers,
    /// Ask for [`Reply::Sessions`].
    ListSessions,
    /// Start authenticating; `None` lets PAM ask for the user name.
    Begin {
        /// Login name.
        user: Option<String>,
    },
    /// Answer to the open [`Reply::Prompt`].
    Answer {
        /// The typed text.
        response: Secret,
    },
    /// Abort the running authentication.
    Cancel,
    /// After [`Reply::AuthSucceeded`]: start the session. `None` uses the
    /// configured default command.
    StartSession {
        /// Session ID from [`Reply::Sessions`].
        session: Option<String>,
    },
    /// Shut the machine down (through logind).
    PowerOff,
    /// Reboot the machine (through logind).
    Reboot,
}

/// A user as the login screen shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserEntry {
    /// Login name.
    pub name: String,
    /// Real name or the login name.
    pub display_name: String,
    /// Path of the profile picture, if the user chose one.
    pub icon: Option<String>,
    /// Name of the default avatar (see `users::AVATARS`).
    pub avatar: String,
}

/// A selectable session (from `wayland-sessions`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionEntry {
    /// Desktop file ID without `.desktop`.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Comment, may be empty.
    pub comment: String,
}

/// Daemon to front end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Reply {
    /// Handshake answer.
    Hello {
        /// Server name and version.
        server: String,
        /// The daemon runs in test mode with mock authentication.
        test_mode: bool,
    },
    /// User list.
    Users {
        /// Users, sorted by name.
        users: Vec<UserEntry>,
    },
    /// Session list.
    Sessions {
        /// Sessions, sorted by name.
        sessions: Vec<SessionEntry>,
        /// ID of the default session, if it is one of the list.
        default: Option<String>,
    },
    /// A question from PAM; answer with [`Request::Answer`].
    Prompt {
        /// Show typed text.
        echo: bool,
        /// Question text.
        text: String,
    },
    /// Informational text from PAM.
    Info {
        /// Text.
        text: String,
    },
    /// Error text from PAM.
    Error {
        /// Text.
        text: String,
    },
    /// The password has expired; the next prompts ask for a new one.
    PasswordExpired,
    /// Authentication succeeded; send [`Request::StartSession`] or
    /// [`Request::Cancel`].
    AuthSucceeded {
        /// The user PAM authenticated.
        user: String,
    },
    /// Authentication failed; a new [`Request::Begin`] may follow.
    AuthFailed {
        /// Reason for the front end to localise.
        reason: FailureReason,
        /// Default English text.
        message: String,
    },
    /// The session is being started; the greeter will be stopped.
    SessionStarting,
    /// Generic acknowledgement (cancel, power requests).
    Ok,
    /// A request could not be handled.
    Failed {
        /// Why.
        error: String,
    },
}

impl Reply {
    /// Maps a conversation event of an in-process [`crate::Transaction`],
    /// so lock screen and greeter front ends share one presentation layer.
    pub fn from_event(event: Event) -> Self {
        match event {
            Event::Prompt { echo, text } => Self::Prompt { echo, text },
            Event::Info(text) => Self::Info { text },
            Event::Error(text) => Self::Error { text },
            Event::PasswordExpired => Self::PasswordExpired,
            Event::Finished(Ok(user)) => Self::AuthSucceeded { user },
            Event::Finished(Err(f)) => Self::AuthFailed {
                reason: f.reason,
                message: f.reason.message().to_owned(),
            },
        }
    }
}

/// Errors while reading or decoding messages.
#[derive(Debug)]
pub enum ProtocolError {
    /// Socket error.
    Io(io::Error),
    /// The peer closed the connection.
    Closed,
    /// Not a valid message.
    Malformed(String),
    /// Unsupported protocol version.
    Version(u32),
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "i/o error: {e}"),
            Self::Closed => f.write_str("connection closed"),
            Self::Malformed(m) => write!(f, "malformed message: {m}"),
            Self::Version(v) => write!(f, "unsupported protocol version {v}"),
        }
    }
}

impl std::error::Error for ProtocolError {}

impl From<io::Error> for ProtocolError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// Flat wire form of a request for encoding.
#[derive(Default, Serialize)]
struct WireRequestOut<'a> {
    v: u32,
    #[serde(rename = "type")]
    kind: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    client: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    user: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    response: Option<&'a Secret>,
    #[serde(skip_serializing_if = "Option::is_none")]
    session: Option<&'a str>,
}

/// Flat wire form of a request for decoding; see the module docs.
#[derive(Deserialize)]
struct WireRequestIn<'a> {
    v: u32,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    client: Option<String>,
    #[serde(default)]
    user: Option<String>,
    #[serde(default, borrow)]
    response: Option<&'a serde_json::value::RawValue>,
    #[serde(default)]
    session: Option<String>,
}

/// Serialises a request as one line. The buffer is wiped on drop because
/// it may contain an answer.
pub fn encode_request(request: &Request) -> Result<Zeroizing<Vec<u8>>, ProtocolError> {
    let mut w = WireRequestOut {
        v: PROTOCOL_VERSION,
        ..Default::default()
    };
    w.kind = match request {
        Request::Hello { client } => {
            w.client = Some(client);
            "hello"
        }
        Request::ListUsers => "list-users",
        Request::ListSessions => "list-sessions",
        Request::Begin { user } => {
            w.user = user.as_deref();
            "begin"
        }
        Request::Answer { response } => {
            w.response = Some(response);
            "answer"
        }
        Request::Cancel => "cancel",
        Request::StartSession { session } => {
            w.session = session.as_deref();
            "start-session"
        }
        Request::PowerOff => "power-off",
        Request::Reboot => "reboot",
    };
    // Reserve for the largest escaped answer up front. Vec growth
    // would free an unwiped allocation containing a password prefix.
    let mut out = Zeroizing::new(Vec::with_capacity(256 + 6 * crate::secret::MAX_SECRET_LEN));
    serde_json::to_writer(&mut *out, &w).map_err(|e| ProtocolError::Malformed(e.to_string()))?;
    out.push(b'\n');
    Ok(out)
}

/// Parses one request line (without the newline) and overwrites the line
/// with zeros afterwards, successful or not.
pub fn decode_request(line: &mut [u8]) -> Result<Request, ProtocolError> {
    let result = decode_request_inner(line);
    line.zeroize();
    result
}

fn decode_request_inner(line: &[u8]) -> Result<Request, ProtocolError> {
    let w: WireRequestIn<'_> =
        serde_json::from_slice(line).map_err(|e| ProtocolError::Malformed(e.to_string()))?;
    if w.v != PROTOCOL_VERSION {
        return Err(ProtocolError::Version(w.v));
    }
    let missing = |f: &str| ProtocolError::Malformed(format!("missing field {f}"));
    Ok(match w.kind.as_str() {
        "hello" => Request::Hello {
            client: w.client.unwrap_or_default(),
        },
        "list-users" => Request::ListUsers,
        "list-sessions" => Request::ListSessions,
        "begin" => Request::Begin {
            user: w.user.filter(|u| !u.is_empty()),
        },
        "answer" => {
            let raw = w.response.ok_or_else(|| missing("response"))?;
            Request::Answer {
                response: Secret::from_json_literal(raw.get().as_bytes())
                    .map_err(|e| ProtocolError::Malformed(e.to_string()))?,
            }
        }
        "cancel" => Request::Cancel,
        "start-session" => Request::StartSession { session: w.session },
        "power-off" => Request::PowerOff,
        "reboot" => Request::Reboot,
        other => return Err(ProtocolError::Malformed(format!("unknown type {other}"))),
    })
}

#[derive(Serialize)]
struct ReplyOut<'a> {
    v: u32,
    #[serde(flatten)]
    reply: &'a Reply,
}

#[derive(Deserialize)]
struct ReplyIn {
    v: u32,
    #[serde(flatten)]
    reply: Reply,
}

/// Serialises a reply as one line.
pub fn encode_reply(reply: &Reply) -> Vec<u8> {
    let mut out = serde_json::to_vec(&ReplyOut {
        v: PROTOCOL_VERSION,
        reply,
    })
    // Serialising these plain data types cannot fail; an empty object
    // would be rejected by the peer instead of crashing the daemon.
    .unwrap_or_else(|_| b"{}".to_vec());
    out.push(b'\n');
    out
}

/// Parses one reply line.
pub fn decode_reply(line: &[u8]) -> Result<Reply, ProtocolError> {
    let r: ReplyIn =
        serde_json::from_slice(line).map_err(|e| ProtocolError::Malformed(e.to_string()))?;
    if r.v != PROTOCOL_VERSION {
        return Err(ProtocolError::Version(r.v));
    }
    Ok(r.reply)
}

/// Reads `\n`-terminated lines into a fixed, wiped buffer. Each line is
/// handed out in its own wiped buffer, so answers never linger in memory.
pub struct LineReader<R> {
    inner: R,
    buf: Zeroizing<Vec<u8>>,
    start: usize,
    end: usize,
}

impl<R: Read> LineReader<R> {
    /// Wraps a reader.
    pub fn new(inner: R) -> Self {
        Self {
            inner,
            buf: Zeroizing::new(vec![0; MAX_LINE + 1]),
            start: 0,
            end: 0,
        }
    }

    /// The wrapped reader.
    pub fn get_ref(&self) -> &R {
        &self.inner
    }

    /// Next line without the newline; `Ok(None)` at a clean end of stream.
    /// Lines longer than [`MAX_LINE`] fail with `InvalidData`.
    pub fn read_line(&mut self) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        loop {
            if let Some(pos) = self.buf[self.start..self.end]
                .iter()
                .position(|&b| b == b'\n')
            {
                let line_end = self.start + pos;
                let mut line = Zeroizing::new(Vec::with_capacity(pos));
                line.extend_from_slice(&self.buf[self.start..line_end]);
                self.start = line_end + 1;
                if self.start == self.end {
                    self.wipe_all();
                }
                return Ok(Some(line));
            }
            if self.end - self.start > MAX_LINE {
                self.wipe_all();
                return Err(io::Error::new(io::ErrorKind::InvalidData, "line too long"));
            }
            if self.end == self.buf.len() {
                // Move the partial line to the front and wipe the rest.
                self.buf.copy_within(self.start..self.end, 0);
                let len = self.end - self.start;
                for b in &mut self.buf[len..] {
                    *b = 0;
                }
                self.start = 0;
                self.end = len;
            }
            let n = match self.inner.read(&mut self.buf[self.end..]) {
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            if n == 0 {
                let partial = self.end > self.start;
                self.wipe_all();
                return if partial {
                    Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "connection closed mid-line",
                    ))
                } else {
                    Ok(None)
                };
            }
            self.end += n;
        }
    }

    fn wipe_all(&mut self) {
        for b in &mut self.buf[..self.end] {
            *b = 0;
        }
        self.start = 0;
        self.end = 0;
    }
}

/// A front end connection to the daemon.
pub struct GreeterClient {
    writer: UnixStream,
    reader: LineReader<UnixStream>,
    test_mode: bool,
}

impl GreeterClient {
    /// Connects and performs the handshake.
    pub fn connect(path: &Path, client_name: &str) -> Result<Self, ProtocolError> {
        let stream = UnixStream::connect(path)?;
        let reader = LineReader::new(stream.try_clone()?);
        let mut client = Self {
            writer: stream,
            reader,
            test_mode: false,
        };
        client.send(&Request::Hello {
            client: client_name.to_owned(),
        })?;
        match client.recv()? {
            Reply::Hello { test_mode, .. } => client.test_mode = test_mode,
            Reply::Failed { error } => return Err(ProtocolError::Malformed(error)),
            other => {
                return Err(ProtocolError::Malformed(format!(
                    "expected hello, got {other:?}"
                )))
            }
        }
        Ok(client)
    }

    /// The daemon announced its test mode.
    pub fn test_mode(&self) -> bool {
        self.test_mode
    }

    /// Sends a request.
    pub fn send(&mut self, request: &Request) -> Result<(), ProtocolError> {
        let line = encode_request(request)?;
        self.writer.write_all(&line)?;
        Ok(())
    }

    /// Waits for the next reply.
    pub fn recv(&mut self) -> Result<Reply, ProtocolError> {
        match self.reader.read_line()? {
            Some(line) => decode_reply(&line),
            None => Err(ProtocolError::Closed),
        }
    }

    /// Requests the user list.
    pub fn users(&mut self) -> Result<Vec<UserEntry>, ProtocolError> {
        self.send(&Request::ListUsers)?;
        match self.recv()? {
            Reply::Users { users } => Ok(users),
            other => Err(ProtocolError::Malformed(format!(
                "expected users, got {other:?}"
            ))),
        }
    }

    /// Requests the session list and the default session.
    pub fn sessions(&mut self) -> Result<(Vec<SessionEntry>, Option<String>), ProtocolError> {
        self.send(&Request::ListSessions)?;
        match self.recv()? {
            Reply::Sessions { sessions, default } => Ok((sessions, default)),
            other => Err(ProtocolError::Malformed(format!(
                "expected sessions, got {other:?}"
            ))),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::flow::AuthFailure;

    fn round_trip(r: Request) {
        let mut line = encode_request(&r).unwrap();
        assert_eq!(line.last(), Some(&b'\n'));
        let n = line.len() - 1;
        let back = decode_request(&mut line[..n]).unwrap();
        assert_eq!(back, r);
        assert!(line[..n].iter().all(|&b| b == 0));
    }

    #[test]
    fn requests_round_trip() {
        round_trip(Request::Hello {
            client: "test".into(),
        });
        round_trip(Request::ListUsers);
        round_trip(Request::ListSessions);
        round_trip(Request::Begin {
            user: Some("anna".into()),
        });
        round_trip(Request::Begin { user: None });
        round_trip(Request::Answer {
            response: Secret::from("p\"w\\ä"),
        });
        round_trip(Request::Cancel);
        round_trip(Request::StartSession {
            session: Some("pinkstar".into()),
        });
        round_trip(Request::StartSession { session: None });
        round_trip(Request::PowerOff);
        round_trip(Request::Reboot);
    }

    #[test]
    fn wire_format_is_flat() {
        let line = encode_request(&Request::Begin {
            user: Some("anna".into()),
        })
        .unwrap();
        assert_eq!(
            std::str::from_utf8(&line).unwrap(),
            "{\"v\":1,\"type\":\"begin\",\"user\":\"anna\"}\n"
        );
        let reply = encode_reply(&Reply::Prompt {
            echo: false,
            text: "Password: ".into(),
        });
        assert_eq!(
            std::str::from_utf8(&reply).unwrap(),
            "{\"v\":1,\"type\":\"prompt\",\"echo\":false,\"text\":\"Password: \"}\n"
        );
    }

    fn dec(line: &[u8]) -> Result<Request, ProtocolError> {
        decode_request(&mut line.to_vec())
    }

    #[test]
    fn escaped_answers_decode_without_serde_scratch() {
        let req = dec(br#"{"v":1,"type":"answer","response":"q\"b\\s\u00e4"}"#).unwrap();
        match req {
            Request::Answer { response } => {
                assert_eq!(response.expose_str(), Some("q\"b\\s\u{e4}"))
            }
            other => panic!("{other:?}"),
        }
        // Whitespace around the value is fine, non-strings are not.
        assert!(dec(br#"{"v":1,"type":"answer","response" : "x" }"#).is_ok());
        assert!(matches!(
            dec(br#"{"v":1,"type":"answer","response":12}"#),
            Err(ProtocolError::Malformed(_))
        ));
        // The line is wiped even when decoding fails.
        let mut line = br#"{"v":1,"type":"answer","response":"pw"#.to_vec();
        assert!(decode_request(&mut line).is_err());
        assert!(line.iter().all(|&b| b == 0));
    }

    #[test]
    fn bad_requests_are_rejected() {
        assert!(matches!(
            dec(b"{\"v\":2,\"type\":\"cancel\"}"),
            Err(ProtocolError::Version(2))
        ));
        assert!(matches!(
            dec(b"{\"type\":\"cancel\"}"),
            Err(ProtocolError::Malformed(_))
        ));
        assert!(matches!(
            dec(b"{\"v\":1,\"type\":\"answer\"}"),
            Err(ProtocolError::Malformed(_))
        ));
        assert!(matches!(
            dec(b"{\"v\":1,\"type\":\"explode\"}"),
            Err(ProtocolError::Malformed(_))
        ));
        assert!(dec(b"not json").is_err());
        // An empty user name means "ask".
        assert_eq!(
            dec(b"{\"v\":1,\"type\":\"begin\",\"user\":\"\"}").unwrap(),
            Request::Begin { user: None }
        );
    }

    #[test]
    fn replies_round_trip() {
        let replies = [
            Reply::Hello {
                server: "x".into(),
                test_mode: true,
            },
            Reply::Users {
                users: vec![UserEntry {
                    name: "a".into(),
                    display_name: "A".into(),
                    icon: None,
                    avatar: "cat".into(),
                }],
            },
            Reply::Sessions {
                sessions: vec![SessionEntry {
                    id: "s".into(),
                    name: "S".into(),
                    comment: String::new(),
                }],
                default: Some("s".into()),
            },
            Reply::PasswordExpired,
            Reply::AuthFailed {
                reason: FailureReason::BadCredentials,
                message: "m".into(),
            },
            Reply::Ok,
            Reply::Failed { error: "e".into() },
        ];
        for r in replies {
            let line = encode_reply(&r);
            assert_eq!(decode_reply(&line[..line.len() - 1]).unwrap(), r);
        }
        assert!(matches!(
            decode_reply(b"{\"v\":9,\"type\":\"ok\"}"),
            Err(ProtocolError::Version(9))
        ));
    }

    #[test]
    fn events_map_to_replies() {
        assert_eq!(
            Reply::from_event(Event::Finished(Ok("u".into()))),
            Reply::AuthSucceeded { user: "u".into() }
        );
        let r = Reply::from_event(Event::Finished(Err(AuthFailure {
            reason: FailureReason::Cancelled,
            detail: "secret module detail".into(),
        })));
        match r {
            Reply::AuthFailed { reason, message } => {
                assert_eq!(reason, FailureReason::Cancelled);
                assert!(!message.contains("module"));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            Reply::from_event(Event::PasswordExpired),
            Reply::PasswordExpired
        );
        assert_eq!(
            Reply::from_event(Event::Info("i".into())),
            Reply::Info { text: "i".into() }
        );
    }

    /// Hands out data in small chunks to exercise buffering.
    struct Chunked(Vec<u8>, usize);
    impl Read for Chunked {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            let n = out.len().min(3).min(self.0.len() - self.1);
            out[..n].copy_from_slice(&self.0[self.1..self.1 + n]);
            self.1 += n;
            Ok(n)
        }
    }

    #[test]
    fn line_reader_splits_lines() {
        let mut r = LineReader::new(Chunked(b"one\ntwo\n\nthree".to_vec(), 0));
        assert_eq!(&**r.read_line().unwrap().unwrap(), b"one");
        assert_eq!(&**r.read_line().unwrap().unwrap(), b"two");
        assert_eq!(&**r.read_line().unwrap().unwrap(), b"");
        assert!(r.read_line().is_err());
        let mut r = LineReader::new(Chunked(b"x\n".to_vec(), 0));
        assert!(r.read_line().unwrap().is_some());
        assert!(r.read_line().unwrap().is_none());
    }

    #[test]
    fn line_reader_limits_length() {
        let mut data = vec![b'a'; MAX_LINE + 10];
        data.push(b'\n');
        let mut r = LineReader::new(&data[..]);
        assert_eq!(
            r.read_line().unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        // Exactly MAX_LINE is fine, also after the buffer had to compact.
        let mut data = b"hi\n".to_vec();
        data.extend(vec![b'b'; MAX_LINE]);
        data.push(b'\n');
        let mut r = LineReader::new(Chunked(data, 0));
        assert_eq!(&**r.read_line().unwrap().unwrap(), b"hi");
        assert_eq!(r.read_line().unwrap().unwrap().len(), MAX_LINE);
    }
}
