// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Messages between the daemon and its session workers (internal; both
//! ends are this binary). One JSON object per line over a socket pair.
//! Externally tagged enums decode without serde's internal buffering, so
//! an answer is only ever held in wiped buffers.

use std::io::Write;

use pinkstar_auth::protocol::LineReader;
use pinkstar_auth::{FailureReason, Secret};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

/// Session class for logind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SessionClass {
    /// The login screen (`XDG_SESSION_CLASS=greeter`).
    Greeter,
    /// A user desktop (`XDG_SESSION_CLASS=user`).
    User,
}

impl SessionClass {
    /// Value for `XDG_SESSION_CLASS`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Greeter => "greeter",
            Self::User => "user",
        }
    }
}

/// What a worker is started for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartSpec {
    /// PAM service.
    pub service: String,
    /// User; `None` lets PAM ask.
    pub user: Option<String>,
    /// Run the authentication conversation (false for the greeter user).
    pub authenticate: bool,
    /// logind session class.
    pub class: SessionClass,
    /// VT number, `None` in test mode.
    pub vt: Option<u32>,
    /// Seat.
    pub seat: String,
}

/// What to run once authenticated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchSpec {
    /// Command line.
    pub command: Vec<String>,
    /// Extra environment for the session (`XDG_CURRENT_DESKTOP`, socket).
    pub env: Vec<(String, String)>,
}

/// Daemon to worker.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToWorker {
    /// First message.
    Start(StartSpec),
    /// Answer to the last prompt.
    Answer {
        /// The answer, as an array of bytes (no string unescaping).
        #[serde(with = "pinkstar_auth::secret::bytes")]
        response: Secret,
    },
    /// Abort before the session started.
    Cancel,
    /// Open the PAM session and run the command.
    Launch(LaunchSpec),
    /// Stop the running session (SIGTERM, later SIGKILL).
    Terminate,
}

/// Worker to daemon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FromWorker {
    /// PAM prompt.
    Prompt {
        /// Echo.
        echo: bool,
        /// Text.
        text: String,
    },
    /// PAM info.
    Info {
        /// Text.
        text: String,
    },
    /// PAM error message.
    Error {
        /// Text.
        text: String,
    },
    /// Expired password; change prompts follow.
    PasswordExpired,
    /// Authentication succeeded.
    Authenticated {
        /// PAM user.
        user: String,
    },
    /// Authentication failed; the worker exits.
    AuthFailed {
        /// Reason.
        reason: FailureReason,
    },
    /// The session process runs.
    SessionStarted {
        /// Its PID.
        pid: u32,
    },
    /// The session process ended.
    SessionEnded {
        /// Exit code, if it exited normally.
        code: Option<i32>,
    },
    /// Something else failed; the worker exits.
    Failed {
        /// For the log.
        message: String,
    },
}

/// Writes a message as one line; the buffer is wiped (it may hold an
/// answer).
pub fn send<W: Write, T: Serialize>(w: &mut W, msg: &T) -> std::io::Result<()> {
    // Reserve for the largest escaped answer up front. Vec growth
    // would free an unwiped allocation containing a password prefix.
    let mut buf = Zeroizing::new(Vec::with_capacity(
        256 + 4 * pinkstar_auth::secret::MAX_SECRET_LEN,
    ));
    serde_json::to_writer(&mut *buf, msg).map_err(std::io::Error::other)?;
    buf.push(b'\n');
    w.write_all(&buf)
}

/// Reads the next message; `Ok(None)` at end of stream.
pub fn recv<R: std::io::Read, T: for<'de> Deserialize<'de>>(
    r: &mut LineReader<R>,
) -> std::io::Result<Option<T>> {
    match r.read_line()? {
        None => Ok(None),
        Some(line) => serde_json::from_slice(&line)
            .map(Some)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let msgs = vec![
            ToWorker::Start(StartSpec {
                service: "s".into(),
                user: None,
                authenticate: true,
                class: SessionClass::User,
                vt: Some(7),
                seat: "seat0".into(),
            }),
            ToWorker::Answer {
                response: Secret::from("pw"),
            },
            ToWorker::Cancel,
            ToWorker::Launch(LaunchSpec {
                command: vec!["x".into()],
                env: vec![("A".into(), "b".into())],
            }),
            ToWorker::Terminate,
        ];
        let mut buf = Vec::new();
        for m in &msgs {
            send(&mut buf, m).unwrap();
        }
        let mut r = LineReader::new(&buf[..]);
        for m in &msgs {
            let got: ToWorker = recv(&mut r).unwrap().unwrap();
            assert_eq!(&got, m);
        }
        assert!(recv::<_, ToWorker>(&mut r).unwrap().is_none());
        let mut buf = Vec::new();
        send(
            &mut buf,
            &FromWorker::AuthFailed {
                reason: FailureReason::BadCredentials,
            },
        )
        .unwrap();
        let mut r = LineReader::new(&buf[..]);
        let got: FromWorker = recv(&mut r).unwrap().unwrap();
        assert_eq!(
            got,
            FromWorker::AuthFailed {
                reason: FailureReason::BadCredentials
            }
        );
        assert_eq!(SessionClass::Greeter.as_str(), "greeter");
    }
}
