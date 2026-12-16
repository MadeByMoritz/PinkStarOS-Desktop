// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The lock screen's authentication: a PAM [`Transaction`] in the process,
//! driven by the [`Command`]s of the flow, its events turned into the same
//! [`Reply`] messages the greeter daemon sends.
//!
//! Each attempt runs on its own thread that owns the transaction: it
//! forwards events and, at a prompt, waits for the answer. Replies carry
//! the attempt number, so messages of an abandoned attempt (the user
//! cancelled, a new attempt started) are recognised and dropped.

use std::sync::mpsc;
use std::sync::Arc;

use pinkstar_auth::pam::PamFactory;
use pinkstar_auth::protocol::Reply;
use pinkstar_auth::{Secret, Transaction, TransactionOptions};

use crate::flow::Command;

/// Receives `(attempt, reply)` from the attempt threads.
pub type Post = Arc<dyn Fn(u64, Reply) + Send + Sync>;

/// See the module documentation.
pub struct LockAuth {
    factory: Arc<dyn PamFactory>,
    service: String,
    attempt: u64,
    answers: Option<mpsc::Sender<Secret>>,
    post: Post,
}

impl LockAuth {
    pub fn new(factory: Arc<dyn PamFactory>, service: &str, post: Post) -> Self {
        Self {
            factory,
            service: service.to_owned(),
            attempt: 0,
            answers: None,
            post,
        }
    }

    /// Whether a reply belongs to the running attempt.
    pub fn is_current(&self, attempt: u64) -> bool {
        attempt == self.attempt && self.answers.is_some()
    }

    /// Carry out a command of the flow.
    pub fn handle(&mut self, command: Command) {
        match command {
            Command::Begin(user) => self.begin(&user),
            Command::Answer(secret) => {
                if let Some(tx) = &self.answers {
                    // A closed channel means the attempt is over; the
                    // secret is wiped when the send error drops it.
                    let _ = tx.send(secret);
                }
            }
            Command::Cancel => self.answers = None,
            Command::StartSession | Command::Unlock => {}
        }
    }

    /// The attempt finished; later answers go nowhere.
    pub fn finished(&mut self) {
        self.answers = None;
    }

    fn begin(&mut self, user: &str) {
        self.attempt += 1;
        let (tx, rx) = mpsc::channel();
        self.answers = Some(tx);
        let attempt = self.attempt;
        let post = self.post.clone();
        let tr = Transaction::start(
            self.factory.clone(),
            TransactionOptions::unlock(&self.service, user),
        );
        let spawned = std::thread::Builder::new()
            .name("pinkstar-lock-pam".into())
            .spawn(move || converse(tr, &rx, &|r| post(attempt, r)));
        if let Err(e) = spawned {
            tracing::error!(error = %e, "cannot start the authentication thread");
            (self.post)(
                attempt,
                Reply::AuthFailed {
                    reason: pinkstar_auth::FailureReason::ServiceUnavailable,
                    message: String::new(),
                },
            );
        }
    }
}

/// Run one transaction to its end.
fn converse(mut tr: Transaction, answers: &mpsc::Receiver<Secret>, post: &dyn Fn(Reply)) {
    loop {
        let event = match tr.next_event() {
            Ok(e) => e,
            Err(_) => return,
        };
        let reply = Reply::from_event(event);
        let prompt = matches!(reply, Reply::Prompt { .. });
        let last = matches!(
            reply,
            Reply::AuthSucceeded { .. } | Reply::AuthFailed { .. }
        );
        post(reply);
        if last {
            return;
        }
        if prompt {
            match answers.recv() {
                Ok(secret) => {
                    if tr.answer(secret).is_err() {
                        return;
                    }
                }
                // Cancelled or replaced: PAM sees a conversation error and
                // still finishes (after its delay); its events are stale.
                Err(_) => tr.cancel(),
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use pinkstar_auth::pam::{MockAccount, MockPam};
    use pinkstar_auth::FailureReason;
    use std::sync::Mutex;
    use std::time::Duration;

    fn setup() -> (LockAuth, mpsc::Receiver<(u64, Reply)>) {
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let post: Post = Arc::new(move |a, r| {
            let _ = tx.lock().unwrap().send((a, r));
        });
        let pam = MockPam::new(
            vec![MockAccount::new("alice", "geheim")],
            Duration::from_millis(30),
        );
        (LockAuth::new(Arc::new(pam), "pinkstar-lock", post), rx)
    }

    fn next(rx: &mpsc::Receiver<(u64, Reply)>) -> (u64, Reply) {
        rx.recv_timeout(Duration::from_secs(5)).unwrap()
    }

    #[test]
    fn wrong_then_right() {
        let (mut auth, rx) = setup();
        auth.handle(Command::Begin("alice".into()));
        let (a, r) = next(&rx);
        assert!(auth.is_current(a));
        assert!(matches!(r, Reply::Prompt { echo: false, .. }));
        auth.handle(Command::Answer(Secret::from("falsch")));
        let (_, r) = next(&rx);
        assert!(matches!(
            r,
            Reply::AuthFailed {
                reason: FailureReason::BadCredentials,
                ..
            }
        ));
        auth.handle(Command::Begin("alice".into()));
        let (a2, r) = next(&rx);
        assert!(a2 > a && auth.is_current(a2) && !auth.is_current(a));
        assert!(matches!(r, Reply::Prompt { .. }));
        auth.handle(Command::Answer(Secret::from("geheim")));
        let (_, r) = next(&rx);
        assert_eq!(
            r,
            Reply::AuthSucceeded {
                user: "alice".into()
            }
        );
    }

    #[test]
    fn cancelled_attempts_go_stale() {
        let (mut auth, rx) = setup();
        auth.handle(Command::Begin("alice".into()));
        let (a, _) = next(&rx);
        auth.handle(Command::Cancel);
        assert!(!auth.is_current(a));
        let (late, r) = next(&rx);
        assert_eq!(late, a);
        assert!(matches!(r, Reply::AuthFailed { .. }));
    }
}
