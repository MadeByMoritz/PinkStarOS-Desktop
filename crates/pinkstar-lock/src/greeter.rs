// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The greeter's connection to `pinkstar-greeterd`, split for an event
//! loop: the handshake and the first lists are read synchronously, then a
//! thread reads replies while the loop writes requests.

use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::Path;

use pinkstar_auth::protocol::{
    decode_reply, encode_request, LineReader, ProtocolError, Reply, Request, SessionEntry,
    UserEntry,
};

use crate::flow::Command;

/// What the daemon said at the start.
#[derive(Debug)]
pub struct Welcome {
    pub test_mode: bool,
    pub users: Vec<UserEntry>,
    pub sessions: Vec<SessionEntry>,
    pub default_session: Option<String>,
}

/// The writing half; the reading half is returned by [`Connection::open`].
pub struct Connection {
    writer: UnixStream,
}

/// The reading half, for a thread of its own.
pub struct Replies(LineReader<UnixStream>);

impl Replies {
    /// The next reply; `Err` once the daemon went away.
    pub fn receive(&mut self) -> Result<Reply, ProtocolError> {
        match self.0.read_line()? {
            Some(line) => decode_reply(&line),
            None => Err(ProtocolError::Closed),
        }
    }
}

fn expect<T>(reply: Reply, f: impl FnOnce(Reply) -> Option<T>) -> Result<T, ProtocolError> {
    let text = format!("{reply:?}");
    f(reply).ok_or_else(|| ProtocolError::Malformed(format!("unexpected reply {text}")))
}

impl Connection {
    /// Connect, say hello and fetch users and sessions.
    pub fn open(path: &Path, client: &str) -> Result<(Self, Replies, Welcome), ProtocolError> {
        let stream = UnixStream::connect(path)?;
        let timeout = Some(std::time::Duration::from_secs(15));
        stream.set_write_timeout(timeout)?;
        stream.set_read_timeout(timeout)?;
        let mut replies = Replies(LineReader::new(stream.try_clone()?));
        let mut conn = Self { writer: stream };
        conn.send(&Request::Hello {
            client: client.to_owned(),
        })?;
        let test_mode = expect(replies.receive()?, |r| match r {
            Reply::Hello { test_mode, .. } => Some(test_mode),
            _ => None,
        })?;
        conn.send(&Request::ListUsers)?;
        let users = expect(replies.receive()?, |r| match r {
            Reply::Users { users } => Some(users),
            _ => None,
        })?;
        conn.send(&Request::ListSessions)?;
        let (sessions, default_session) = expect(replies.receive()?, |r| match r {
            Reply::Sessions { sessions, default } => Some((sessions, default)),
            _ => None,
        })?;
        conn.writer.set_read_timeout(None)?;
        Ok((
            conn,
            replies,
            Welcome {
                test_mode,
                users,
                sessions,
                default_session,
            },
        ))
    }

    pub fn send(&mut self, request: &Request) -> Result<(), ProtocolError> {
        let line = encode_request(request)?;
        self.writer.write_all(&line)?;
        Ok(())
    }

    /// Send what the flow asks for. `session` is the chosen session id.
    pub fn command(
        &mut self,
        command: Command,
        session: Option<String>,
    ) -> Result<(), ProtocolError> {
        let request = match command {
            Command::Begin(user) => Request::Begin {
                user: (!user.is_empty()).then_some(user),
            },
            Command::Answer(response) => Request::Answer { response },
            Command::Cancel => Request::Cancel,
            Command::StartSession => Request::StartSession { session },
            Command::Unlock => return Ok(()),
        };
        self.send(&request)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use pinkstar_auth::protocol::{decode_request, encode_reply};
    use pinkstar_auth::Secret;
    use std::io::Read;
    use std::os::unix::net::UnixListener;

    /// A scripted daemon: answers hello and the lists, then records lines.
    fn daemon(dir: &Path) -> (std::path::PathBuf, std::thread::JoinHandle<Vec<Request>>) {
        let path = dir.join("g.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let handle = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut reader = LineReader::new(s.try_clone().unwrap());
            let mut seen = Vec::new();
            while let Ok(Some(mut line)) = reader.read_line() {
                let req = decode_request(&mut line).unwrap();
                let reply = match &req {
                    Request::Hello { .. } => Some(Reply::Hello {
                        server: "test".into(),
                        test_mode: true,
                    }),
                    Request::ListUsers => Some(Reply::Users {
                        users: vec![UserEntry {
                            name: "alice".into(),
                            display_name: "Alice".into(),
                            icon: None,
                            avatar: "cat".into(),
                        }],
                    }),
                    Request::ListSessions => Some(Reply::Sessions {
                        sessions: Vec::new(),
                        default: None,
                    }),
                    _ => None,
                };
                if let Some(r) = reply {
                    s.write_all(&encode_reply(&r)).unwrap();
                } else {
                    seen.push(req);
                }
            }
            let mut rest = Vec::new();
            let _ = s.read_to_end(&mut rest);
            seen
        });
        (path, handle)
    }

    #[test]
    fn handshake_and_commands() {
        let dir = std::env::temp_dir().join(format!("pinkstar-lock-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (path, handle) = daemon(&dir);
        let (mut conn, _replies, welcome) = Connection::open(&path, "test").unwrap();
        assert!(welcome.test_mode);
        assert_eq!(welcome.users[0].name, "alice");
        conn.command(Command::Begin("alice".into()), None).unwrap();
        conn.command(Command::Answer(Secret::from("pw")), None)
            .unwrap();
        conn.command(Command::StartSession, Some("pinkstar".into()))
            .unwrap();
        conn.command(Command::Unlock, None).unwrap();
        conn.command(Command::Begin(String::new()), None).unwrap();
        drop(conn);
        drop(_replies);
        let seen = handle.join().unwrap();
        assert_eq!(seen.len(), 4);
        assert_eq!(seen[3], Request::Begin { user: None });
        assert_eq!(
            seen[0],
            Request::Begin {
                user: Some("alice".into())
            }
        );
        assert_eq!(
            seen[2],
            Request::StartSession {
                session: Some("pinkstar".into())
            }
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
