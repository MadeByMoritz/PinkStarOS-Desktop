// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! An authentication conversation as an explicit state machine.
//!
//! PAM drives the conversation by calling back into the application and
//! blocking until each answer is there. Front ends with an event loop (lock
//! screen, polkit agent) want the opposite: pull an event, show it, push an
//! answer later. `Transaction` runs PAM on a worker thread and exposes the
//! conversation as events, with these states:
//!
//! ```text
//!   Working --Prompt--> AwaitingAnswer --answer()--> Working
//!   Working --Info/Error/PasswordExpired--> Working
//!   Working --Finished--> Finished
//!   any --cancel()--> (PAM sees a conversation error) --> Finished
//! ```

use std::fmt;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use crate::flow::{self, AuthFailure, FailureReason, FlowOptions};
use crate::pam::{ConvError, Converse, CredAction, Item, PamFactory};
use crate::secret::Secret;

/// Something the front end has to show or react to.
#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    /// A question; answer with [`Transaction::answer`]. `echo` is false for
    /// passwords.
    Prompt {
        /// Show the typed text.
        echo: bool,
        /// The question from PAM, e.g. `Password: `.
        text: String,
    },
    /// Informational text.
    Info(String),
    /// Error text (e.g. "passwords do not match").
    Error(String),
    /// The password has expired; the following prompts ask for a new one.
    PasswordExpired,
    /// The conversation is over. On success the PAM user name.
    Finished(Result<String, AuthFailure>),
}

/// State of a [`Transaction`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// PAM is working; wait for the next event.
    Working,
    /// A prompt is open and needs an answer.
    AwaitingAnswer,
    /// The final event was delivered.
    Finished,
}

/// Misuse of the state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransactionError {
    /// `answer` was called while no prompt is open.
    NotAwaitingAnswer,
    /// The transaction already finished.
    Finished,
}

impl fmt::Display for TransactionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAwaitingAnswer => f.write_str("no prompt is waiting for an answer"),
            Self::Finished => f.write_str("the transaction has finished"),
        }
    }
}

impl std::error::Error for TransactionError {}

/// Parameters of a [`Transaction`].
#[derive(Debug, Clone)]
pub struct TransactionOptions {
    /// PAM service name (file in `/etc/pam.d`).
    pub service: String,
    /// User to authenticate; `None` lets PAM ask.
    pub user: Option<String>,
    /// `PAM_TTY`.
    pub tty: Option<String>,
    /// `PAM_RUSER`, e.g. the requesting user of a polkit agent.
    pub remote_user: Option<String>,
    /// Flow options.
    pub flow: FlowOptions,
    /// `pam_setcred` after success, e.g. `Reinitialize` when unlocking.
    pub setcred: Option<CredAction>,
}

impl TransactionOptions {
    /// Unlocking the session of `user` with the given service.
    pub fn unlock(service: &str, user: &str) -> Self {
        Self {
            service: service.to_owned(),
            user: Some(user.to_owned()),
            tty: None,
            remote_user: None,
            flow: FlowOptions::unlock(),
            setcred: Some(CredAction::Reinitialize),
        }
    }
}

/// Forwards PAM's callbacks to the owning thread and waits for answers.
struct Bridge {
    events: Sender<Event>,
    answers: Receiver<Secret>,
}

impl Converse for Bridge {
    fn prompt(&mut self, echo: bool, text: &str) -> Result<Secret, ConvError> {
        self.events
            .send(Event::Prompt {
                echo,
                text: text.to_owned(),
            })
            .map_err(|_| ConvError)?;
        self.answers.recv().map_err(|_| ConvError)
    }

    fn info(&mut self, text: &str) -> Result<(), ConvError> {
        self.events
            .send(Event::Info(text.to_owned()))
            .map_err(|_| ConvError)
    }

    fn error(&mut self, text: &str) -> Result<(), ConvError> {
        self.events
            .send(Event::Error(text.to_owned()))
            .map_err(|_| ConvError)
    }
}

fn run_worker(
    factory: Arc<dyn PamFactory>,
    options: TransactionOptions,
    events: Sender<Event>,
    answers: Receiver<Secret>,
) {
    let bridge = Bridge {
        events: events.clone(),
        answers,
    };
    let result: Result<String, AuthFailure> = (|| {
        let mut pam = factory
            .start(&options.service, options.user.as_deref(), Box::new(bridge))
            .map_err(|e| AuthFailure {
                reason: FailureReason::ServiceUnavailable,
                detail: e.message,
            })?;
        let unavailable = |e: crate::pam::PamError| AuthFailure {
            reason: FailureReason::ServiceUnavailable,
            detail: e.message,
        };
        if let Some(tty) = &options.tty {
            pam.set_item(Item::Tty(tty)).map_err(unavailable)?;
        }
        if let Some(ruser) = &options.remote_user {
            pam.set_item(Item::RemoteUser(ruser)).map_err(unavailable)?;
        }
        let events_for_expiry = events.clone();
        let user = flow::authenticate(pam.as_mut(), options.flow, &mut || {
            let _ = events_for_expiry.send(Event::PasswordExpired);
        })?;
        if let Some(action) = options.setcred {
            // A failed refresh does not undo a correct password; the lock
            // screen must still open, so this is only logged.
            if let Err(e) = pam.setcred(action) {
                tracing::warn!(error = %e, "pam_setcred failed after authentication");
            }
        }
        Ok(user)
    })();
    match &result {
        Ok(_) => tracing::info!(service = %options.service, "authentication succeeded"),
        Err(e) => {
            tracing::info!(service = %options.service, reason = ?e.reason, "authentication failed")
        }
    }
    let _ = events.send(Event::Finished(result));
}

/// A running authentication conversation. See the module documentation.
pub struct Transaction {
    state: State,
    events: Receiver<Event>,
    answers: Option<Sender<Secret>>,
    worker: Option<JoinHandle<()>>,
}

impl fmt::Debug for Transaction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Transaction")
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

impl Transaction {
    /// Starts PAM on a worker thread. Failing to spawn the thread is
    /// reported as the first (final) event.
    pub fn start(factory: Arc<dyn PamFactory>, options: TransactionOptions) -> Self {
        let (ev_tx, ev_rx) = mpsc::channel();
        let (ans_tx, ans_rx) = mpsc::channel();
        let fallback = ev_tx.clone();
        let worker = std::thread::Builder::new()
            .name("pam".into())
            .spawn(move || run_worker(factory, options, ev_tx, ans_rx));
        let worker = match worker {
            Ok(h) => Some(h),
            Err(e) => {
                let _ = fallback.send(Event::Finished(Err(AuthFailure {
                    reason: FailureReason::ServiceUnavailable,
                    detail: format!("cannot start PAM thread: {e}"),
                })));
                None
            }
        };
        Self {
            state: State::Working,
            events: ev_rx,
            answers: Some(ans_tx),
            worker,
        }
    }

    /// Current state.
    pub fn state(&self) -> State {
        self.state
    }

    fn advance(&mut self, ev: Event) -> Event {
        match &ev {
            Event::Prompt { .. } => self.state = State::AwaitingAnswer,
            Event::Finished(_) => {
                self.state = State::Finished;
                self.answers = None;
                if let Some(h) = self.worker.take() {
                    // The worker sent its last event; joining is immediate.
                    let _ = h.join();
                }
            }
            _ => {}
        }
        ev
    }

    fn lost_worker(&mut self) -> Event {
        self.advance(Event::Finished(Err(AuthFailure {
            reason: FailureReason::ServiceUnavailable,
            detail: "PAM thread ended unexpectedly".to_owned(),
        })))
    }

    /// Blocks until the next event.
    pub fn next_event(&mut self) -> Result<Event, TransactionError> {
        if self.state == State::Finished {
            return Err(TransactionError::Finished);
        }
        match self.events.recv() {
            Ok(ev) => Ok(self.advance(ev)),
            Err(_) => Ok(self.lost_worker()),
        }
    }

    /// Waits at most `timeout` for the next event.
    pub fn next_event_timeout(
        &mut self,
        timeout: Duration,
    ) -> Result<Option<Event>, TransactionError> {
        if self.state == State::Finished {
            return Err(TransactionError::Finished);
        }
        match self.events.recv_timeout(timeout) {
            Ok(ev) => Ok(Some(self.advance(ev))),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Ok(Some(self.lost_worker())),
        }
    }

    /// Returns an event if one is ready, for polling event loops.
    pub fn try_next_event(&mut self) -> Result<Option<Event>, TransactionError> {
        if self.state == State::Finished {
            return Err(TransactionError::Finished);
        }
        match self.events.try_recv() {
            Ok(ev) => Ok(Some(self.advance(ev))),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Ok(Some(self.lost_worker())),
        }
    }

    /// Answers the open prompt.
    pub fn answer(&mut self, answer: Secret) -> Result<(), TransactionError> {
        match self.state {
            State::Finished => Err(TransactionError::Finished),
            State::Working => Err(TransactionError::NotAwaitingAnswer),
            State::AwaitingAnswer => {
                self.state = State::Working;
                if let Some(tx) = &self.answers {
                    // A send error means the worker is gone; the next event
                    // call reports that.
                    let _ = tx.send(answer);
                }
                Ok(())
            }
        }
    }

    /// Aborts the conversation. PAM sees a conversation error at the next
    /// prompt; the `Finished` event still follows (after any failure delay).
    pub fn cancel(&mut self) {
        self.answers = None;
        if self.state == State::AwaitingAnswer {
            self.state = State::Working;
        }
    }
}

impl Drop for Transaction {
    fn drop(&mut self) {
        // Closing the answer channel ends the conversation; the worker is
        // left to finish on its own (it may be serving a failure delay).
        self.answers = None;
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::pam::{MockCall, MockPam};

    fn opts(user: Option<&str>) -> TransactionOptions {
        TransactionOptions {
            service: "test".into(),
            user: user.map(str::to_owned),
            tty: Some("tty9".into()),
            remote_user: None,
            flow: FlowOptions::login(),
            setcred: None,
        }
    }

    #[test]
    fn successful_conversation() {
        let mock = MockPam::demo(Duration::ZERO);
        let mut t = Transaction::start(Arc::new(mock), opts(Some("alice")));
        assert_eq!(t.state(), State::Working);
        let ev = t.next_event().unwrap();
        assert_eq!(
            ev,
            Event::Prompt {
                echo: false,
                text: "Password: ".into()
            }
        );
        assert_eq!(t.state(), State::AwaitingAnswer);
        t.answer(Secret::from("alice")).unwrap();
        assert_eq!(
            t.answer(Secret::from("again")),
            Err(TransactionError::NotAwaitingAnswer)
        );
        let ev = t.next_event().unwrap();
        assert_eq!(ev, Event::Finished(Ok("alice".into())));
        assert_eq!(t.state(), State::Finished);
        assert_eq!(t.next_event(), Err(TransactionError::Finished));
        assert_eq!(t.answer(Secret::new()), Err(TransactionError::Finished));
    }

    #[test]
    fn expired_password_events() {
        let mock = MockPam::demo(Duration::ZERO);
        let mut t = Transaction::start(Arc::new(mock), opts(Some("bob")));
        let mut kinds = Vec::new();
        loop {
            match t.next_event().unwrap() {
                Event::Prompt { text, .. } => {
                    kinds.push("prompt");
                    let a = if text.starts_with("Password") {
                        "bob"
                    } else {
                        "new"
                    };
                    t.answer(Secret::from(a)).unwrap();
                }
                Event::Info(_) => kinds.push("info"),
                Event::Error(_) => kinds.push("error"),
                Event::PasswordExpired => kinds.push("expired"),
                Event::Finished(r) => {
                    assert_eq!(r.unwrap(), "bob");
                    break;
                }
            }
        }
        assert_eq!(kinds, ["prompt", "expired", "info", "prompt", "prompt"]);
    }

    #[test]
    fn cancel_finishes_with_cancelled() {
        let mock = MockPam::demo(Duration::ZERO);
        let mut t = Transaction::start(Arc::new(mock.clone()), opts(Some("alice")));
        assert!(matches!(t.next_event().unwrap(), Event::Prompt { .. }));
        t.cancel();
        assert_eq!(t.state(), State::Working);
        match t.next_event().unwrap() {
            Event::Finished(Err(f)) => assert_eq!(f.reason, FailureReason::Cancelled),
            other => panic!("unexpected {other:?}"),
        }
        assert!(mock.calls().contains(&MockCall::End));
    }

    #[test]
    fn unlock_reinitializes_credentials() {
        let mock = MockPam::demo(Duration::ZERO);
        let mut t = Transaction::start(
            Arc::new(mock.clone()),
            TransactionOptions::unlock("test", "alice"),
        );
        assert!(matches!(t.next_event().unwrap(), Event::Prompt { .. }));
        t.answer(Secret::from("alice")).unwrap();
        assert_eq!(t.next_event().unwrap(), Event::Finished(Ok("alice".into())));
        assert!(mock
            .calls()
            .contains(&MockCall::Setcred(CredAction::Reinitialize)));
    }

    #[test]
    fn polling_api() {
        let mock = MockPam::demo(Duration::ZERO);
        let mut t = Transaction::start(Arc::new(mock), opts(Some("alice")));
        let ev = t
            .next_event_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
        assert!(matches!(ev, Event::Prompt { .. }));
        assert_eq!(t.try_next_event().unwrap(), None);
        t.answer(Secret::from("wrong")).unwrap();
        let ev = t
            .next_event_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
        match ev {
            Event::Finished(Err(f)) => assert_eq!(f.reason, FailureReason::BadCredentials),
            other => panic!("unexpected {other:?}"),
        }
    }
}
