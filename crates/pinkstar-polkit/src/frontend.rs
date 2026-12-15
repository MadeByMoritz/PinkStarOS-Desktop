// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The interface between the agent and its dialog.
//!
//! The agent reports each authentication as a series of [`AgentEvent`]s:
//! `Begin` (choose the identity), `Prompt` (one per PAM question), `Info`
//! and `Error` messages, `Retry` after a wrong answer and `End`. Questions
//! carry a reply object; dropping a reply unanswered cancels the
//! authentication, so a missing or crashed UI never leaves polkit waiting.
//!
//! [`channel_frontend`] gives a UI with a calloop loop the events through a
//! queue with an eventfd, the pattern of `pinkstar-system`.

use std::{
    collections::{BTreeMap, VecDeque},
    io,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant},
};

use pinkstar_auth::Secret;
use rustix::event::{EventfdFlags, PollFd, PollFlags};

use crate::identity::Identity;

/// Identifies one authentication across its events.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AuthId(pub u64);

/// What polkit asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthRequest {
    /// Action id (`org.freedesktop.login1.reboot`).
    pub action_id: String,
    /// Message for the user, already translated by polkit.
    pub message: String,
    /// Icon name, may be empty.
    pub icon_name: String,
    /// Details (`polkit.subject-pid`, `program`, ...).
    pub details: BTreeMap<String, String>,
    /// Users who may authenticate.
    pub identities: Vec<Identity>,
    /// Index of the preselected identity.
    pub default_identity: usize,
}

/// How an authentication ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Authenticated.
    Success,
    /// Cancelled by the user, the application or polkit.
    Cancelled,
    /// Could not be completed (helper missing, too many failures).
    Failed(String),
}

pub(crate) enum Msg {
    Line(u64, String),
    Eof(u64),
    Identity(Option<usize>),
    Answer(u64, Secret),
    Switch(usize),
    Cancel,
    /// A prompt reply was dropped unanswered.
    Dropped(u64),
}

/// Answer to the identity question of [`AgentEvent::Begin`].
pub struct IdentityReply {
    tx: Option<mpsc::Sender<Msg>>,
}

impl IdentityReply {
    pub(crate) fn new(tx: mpsc::Sender<Msg>) -> Self {
        Self { tx: Some(tx) }
    }

    /// Authenticate as `identities[index]`.
    pub fn select(mut self, index: usize) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Msg::Identity(Some(index)));
        }
    }

    /// The user closed the dialog.
    pub fn cancel(mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Msg::Identity(None));
        }
    }
}

impl Drop for IdentityReply {
    fn drop(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Msg::Identity(None));
        }
    }
}

/// Answer to a [`AgentEvent::Prompt`].
pub struct PromptReply {
    tx: Option<mpsc::Sender<Msg>>,
    seq: u64,
}

impl PromptReply {
    pub(crate) fn new(tx: mpsc::Sender<Msg>, seq: u64) -> Self {
        Self { tx: Some(tx), seq }
    }

    /// The typed answer. It is written to the helper and wiped.
    pub fn answer(mut self, secret: Secret) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Msg::Answer(self.seq, secret));
        }
    }

    /// Authenticate as another of the offered identities instead.
    pub fn switch_identity(mut self, index: usize) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Msg::Switch(index));
        }
    }

    /// The user closed the dialog.
    pub fn cancel(mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Msg::Cancel);
        }
    }
}

impl Drop for PromptReply {
    fn drop(&mut self) {
        // Only cancels if this is still the current question; a dialog
        // that drops the reply of an earlier attempt late changes nothing.
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Msg::Dropped(self.seq));
        }
    }
}

/// A prompt from PAM.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompt {
    /// Text such as `Password: `.
    pub text: String,
    /// Show what is typed (user names, codes); hide passwords.
    pub echo: bool,
    /// Index of the identity being authenticated.
    pub identity: usize,
}

/// Everything the dialog needs to know.
pub enum AgentEvent {
    /// Show the dialog; choose who authenticates.
    Begin {
        /// Authentication id.
        id: AuthId,
        /// The request.
        request: AuthRequest,
        /// Where the choice goes.
        reply: IdentityReply,
    },
    /// Ask a question.
    Prompt {
        /// Authentication id.
        id: AuthId,
        /// The question.
        prompt: Prompt,
        /// Where the answer goes.
        reply: PromptReply,
    },
    /// Show a message from PAM.
    Info {
        /// Authentication id.
        id: AuthId,
        /// Text.
        text: String,
    },
    /// Show an error from PAM.
    Error {
        /// Authentication id.
        id: AuthId,
        /// Text.
        text: String,
    },
    /// The last attempt failed (wrong password); another one starts.
    Retry {
        /// Authentication id.
        id: AuthId,
    },
    /// The authentication is over; hide the dialog.
    End {
        /// Authentication id.
        id: AuthId,
        /// How it ended.
        outcome: Outcome,
    },
}

impl std::fmt::Debug for AgentEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Begin { id, request, .. } => write!(f, "Begin({id:?}, {})", request.action_id),
            Self::Prompt { id, prompt, .. } => write!(f, "Prompt({id:?}, {:?})", prompt.text),
            Self::Info { id, text } => write!(f, "Info({id:?}, {text:?})"),
            Self::Error { id, text } => write!(f, "Error({id:?}, {text:?})"),
            Self::Retry { id } => write!(f, "Retry({id:?})"),
            Self::End { id, outcome } => write!(f, "End({id:?}, {outcome:?})"),
        }
    }
}

/// Receives the events of all authentications. Must not block.
pub trait AuthFrontend: Send + Sync + 'static {
    /// Handles one event.
    fn event(&self, event: AgentEvent);
}

struct Queue {
    items: Mutex<VecDeque<AgentEvent>>,
    wake: OwnedFd,
}

fn lock(m: &Mutex<VecDeque<AgentEvent>>) -> std::sync::MutexGuard<'_, VecDeque<AgentEvent>> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A frontend that queues the events for a UI thread.
#[derive(Clone)]
pub struct ChannelFrontend {
    queue: Arc<Queue>,
}

/// The UI side of [`ChannelFrontend`]: watch [`AsFd::as_fd`] and call
/// [`AgentEvents::drain`]. Dropping it cancels pending questions.
pub struct AgentEvents {
    queue: Arc<Queue>,
}

/// A connected frontend and its queue.
pub fn channel_frontend() -> io::Result<(ChannelFrontend, AgentEvents)> {
    let wake = rustix::event::eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?;
    let queue = Arc::new(Queue {
        items: Mutex::new(VecDeque::new()),
        wake,
    });
    Ok((
        ChannelFrontend {
            queue: queue.clone(),
        },
        AgentEvents { queue },
    ))
}

impl AuthFrontend for ChannelFrontend {
    fn event(&self, event: AgentEvent) {
        // Without the UI side the event and its reply are dropped, which
        // cancels the authentication.
        if Arc::strong_count(&self.queue) < 2 {
            return;
        }
        lock(&self.queue.items).push_back(event);
        let _ = rustix::io::write(&self.queue.wake, &1u64.to_ne_bytes());
    }
}

impl AgentEvents {
    fn clear(&self) {
        let mut buf = [0u8; 8];
        let _ = rustix::io::read(&self.queue.wake, &mut buf);
    }

    /// Takes everything queued.
    pub fn drain(&self) -> Vec<AgentEvent> {
        let mut q = lock(&self.queue.items);
        self.clear();
        q.drain(..).collect()
    }

    /// Waits up to `timeout` for the next event.
    pub fn recv_timeout(&self, timeout: Duration) -> Option<AgentEvent> {
        let deadline = Instant::now() + timeout;
        loop {
            {
                let mut q = lock(&self.queue.items);
                if let Some(e) = q.pop_front() {
                    if q.is_empty() {
                        self.clear();
                    }
                    return Some(e);
                }
            }
            let left = deadline.checked_duration_since(Instant::now())?;
            let ts = rustix::event::Timespec::try_from(left).ok()?;
            let mut fds = [PollFd::new(&self.queue.wake, PollFlags::IN)];
            match rustix::event::poll(&mut fds, Some(&ts)) {
                Ok(_) | Err(rustix::io::Errno::INTR) => {}
                Err(_) => return None,
            }
        }
    }
}

impl AsFd for AgentEvents {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.queue.wake.as_fd()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropped_replies_cancel() {
        let (tx, rx) = mpsc::channel();
        drop(IdentityReply::new(tx.clone()));
        assert!(matches!(rx.try_recv(), Ok(Msg::Identity(None))));
        IdentityReply::new(tx.clone()).select(2);
        assert!(matches!(rx.try_recv(), Ok(Msg::Identity(Some(2)))));
        drop(PromptReply::new(tx.clone(), 1));
        assert!(matches!(rx.try_recv(), Ok(Msg::Dropped(1))));
        PromptReply::new(tx.clone(), 1).cancel();
        assert!(matches!(rx.try_recv(), Ok(Msg::Cancel)));
        PromptReply::new(tx.clone(), 4).answer(Secret::from("pw"));
        assert!(matches!(rx.try_recv(), Ok(Msg::Answer(4, s)) if s.expose() == b"pw"));
        PromptReply::new(tx, 4).switch_identity(1);
        assert!(matches!(rx.try_recv(), Ok(Msg::Switch(1))));
    }

    #[test]
    fn channel_queue() -> io::Result<()> {
        let (fe, events) = channel_frontend()?;
        fe.event(AgentEvent::Retry { id: AuthId(1) });
        assert!(matches!(
            events.drain().as_slice(),
            [AgentEvent::Retry { id: AuthId(1) }]
        ));
        assert!(events.recv_timeout(Duration::from_millis(5)).is_none());
        let (tx, rx) = mpsc::channel();
        drop(events);
        fe.event(AgentEvent::Prompt {
            id: AuthId(2),
            prompt: Prompt {
                text: "Password: ".into(),
                echo: false,
                identity: 0,
            },
            reply: PromptReply::new(tx, 0),
        });
        assert!(matches!(rx.try_recv(), Ok(Msg::Dropped(0))));
        Ok(())
    }
}
