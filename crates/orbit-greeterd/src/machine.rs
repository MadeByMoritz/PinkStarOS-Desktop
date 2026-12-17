// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The daemon's decisions as a pure state machine: inputs in, actions out.
//! No I/O happens here, which keeps every lifecycle rule unit-testable
//! (greeter restarts with backoff, text login fallback, one conversation at
//! a time, the greeter stops before a session takes the VT).

use std::time::Duration;

use orbit_auth::protocol::Reply;
use orbit_auth::Secret;

use crate::wire::{FromWorker, LaunchSpec, ToWorker};

/// Connection of a front end.
pub type ConnId = u64;
/// A worker process.
pub type WorkerId = u64;

/// Consecutive greeter failures before falling back to the text login.
pub const MAX_GREETER_FAILURES: u32 = 5;
/// A greeter that ran this long counts as having worked.
pub const HEALTHY_RUNTIME: Duration = Duration::from_secs(30);
/// Abandoned conversations still winding down (failure delay) before new
/// ones are refused; bounds the number of root workers a greeter can cause.
pub const MAX_ORPHANS: usize = 4;

/// Delay before restart number `failures` (1-based): 1, 2, 4, 8 s ...
pub fn backoff(failures: u32) -> Duration {
    Duration::from_secs(1u64 << failures.saturating_sub(1).min(5))
}

/// A front end request after the daemon resolved session IDs.
#[derive(Debug, PartialEq, Eq)]
pub enum ClientInput {
    /// Handshake.
    Hello,
    /// User list wanted.
    ListUsers,
    /// Session list wanted.
    ListSessions,
    /// Start authenticating.
    Begin(Option<String>),
    /// Prompt answer.
    Answer(Secret),
    /// Abort.
    Cancel,
    /// Start this session.
    StartSession(LaunchSpec),
    /// Power off.
    PowerOff,
    /// Reboot.
    Reboot,
}

/// Something that happened.
#[derive(Debug, PartialEq, Eq)]
pub enum Input {
    /// The daemon is ready.
    Started,
    /// The daemon is ready, and this user is signed in without a question.
    SignIn(String, LaunchSpec),
    /// A front end connected (credentials already checked).
    Connected(ConnId),
    /// A front end request.
    Client(ConnId, ClientInput),
    /// A front end disconnected.
    Disconnected(ConnId),
    /// A worker message.
    Worker(WorkerId, FromWorker),
    /// A worker process exited after running for the given time.
    WorkerExited(WorkerId, Duration),
    /// The greeter restart timer fired.
    RestartTimer,
}

/// What the executor has to do.
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    /// Start a worker that runs the greeter session.
    SpawnGreeter(WorkerId),
    /// Start a worker that authenticates (user `None`: PAM asks).
    SpawnAuth(WorkerId, Option<String>),
    /// Start a worker for a session that needs no password.
    SpawnSession(WorkerId, String),
    /// Send to a worker.
    ToWorker(WorkerId, ToWorker),
    /// Send to a front end.
    Reply(ConnId, Reply),
    /// Send the user list to a front end.
    SendUsers(ConnId),
    /// Send the session list to a front end.
    SendSessions(ConnId),
    /// Close a front end connection.
    Close(ConnId),
    /// Fire [`Input::RestartTimer`] after the delay.
    ScheduleRestart(Duration),
    /// Ask logind to power off, then reply to the front end.
    PowerOff(ConnId),
    /// Ask logind to reboot, then reply to the front end.
    Reboot(ConnId),
    /// Give the VT to a text login; the greeter keeps failing.
    TextFallback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Greeter {
    Off,
    Running(WorkerId),
    Stopping(WorkerId),
    RestartPending,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Stage {
    Working,
    AwaitingAnswer,
    Authenticated,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Auth {
    worker: WorkerId,
    stage: Stage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Client {
    id: ConnId,
    hello: bool,
}

/// The daemon state.
#[derive(Debug)]
pub struct Machine {
    manage_greeter: bool,
    test_mode: bool,
    next_worker: WorkerId,
    greeter: Greeter,
    failures: u32,
    client: Option<Client>,
    auth: Option<Auth>,
    orphans: Vec<WorkerId>,
    pending_launch: Option<(WorkerId, LaunchSpec)>,
    session: Option<WorkerId>,
    fallback: bool,
}

impl Machine {
    /// `manage_greeter`: start and restart the greeter (off in test mode,
    /// where the front end is started by hand).
    pub fn new(manage_greeter: bool, test_mode: bool) -> Self {
        Self {
            manage_greeter,
            test_mode,
            next_worker: 1,
            greeter: Greeter::Off,
            failures: 0,
            client: None,
            auth: None,
            orphans: Vec::new(),
            pending_launch: None,
            session: None,
            fallback: false,
        }
    }

    /// True once the machine gave up on the greeter.
    pub fn in_fallback(&self) -> bool {
        self.fallback
    }

    fn new_worker(&mut self) -> WorkerId {
        let id = self.next_worker;
        self.next_worker += 1;
        id
    }

    fn spawn_greeter(&mut self, out: &mut Vec<Action>) {
        if !self.manage_greeter || self.fallback || self.session.is_some() {
            return;
        }
        let id = self.new_worker();
        self.greeter = Greeter::Running(id);
        out.push(Action::SpawnGreeter(id));
    }

    fn reply(&self, out: &mut Vec<Action>, reply: Reply) {
        if let Some(c) = self.client {
            out.push(Action::Reply(c.id, reply));
        }
    }

    fn abandon_auth(&mut self, out: &mut Vec<Action>) {
        if let Some(a) = self.auth.take() {
            out.push(Action::ToWorker(a.worker, ToWorker::Cancel));
            self.orphans.push(a.worker);
        }
    }

    /// Feeds one input and returns the actions to carry out in order.
    pub fn handle(&mut self, input: Input) -> Vec<Action> {
        let mut out = Vec::new();
        match input {
            Input::Started => self.spawn_greeter(&mut out),
            Input::SignIn(user, spec) => {
                let id = self.new_worker();
                self.session = Some(id);
                out.push(Action::SpawnSession(id, user));
                out.push(Action::ToWorker(id, ToWorker::Launch(spec)));
            }
            Input::Connected(id) => {
                if self.client.is_some() {
                    out.push(Action::Reply(
                        id,
                        Reply::Failed {
                            error: "another greeter is connected".into(),
                        },
                    ));
                    out.push(Action::Close(id));
                } else {
                    self.client = Some(Client { id, hello: false });
                }
            }
            Input::Disconnected(id) => {
                if self.client.map(|c| c.id) == Some(id) {
                    self.client = None;
                    self.abandon_auth(&mut out);
                }
            }
            Input::Client(id, req) => self.client_input(id, req, &mut out),
            Input::Worker(w, msg) => self.worker_message(w, msg, &mut out),
            Input::WorkerExited(w, ran) => self.worker_exited(w, ran, &mut out),
            Input::RestartTimer => {
                if self.greeter == Greeter::RestartPending {
                    self.greeter = Greeter::Off;
                    self.spawn_greeter(&mut out);
                }
            }
        }
        out
    }

    fn client_input(&mut self, id: ConnId, req: ClientInput, out: &mut Vec<Action>) {
        let Some(client) = self.client.filter(|c| c.id == id) else {
            out.push(Action::Close(id));
            return;
        };
        let fail = |out: &mut Vec<Action>, error: &str| {
            out.push(Action::Reply(
                id,
                Reply::Failed {
                    error: error.to_owned(),
                },
            ));
        };
        if !client.hello && req != ClientInput::Hello {
            fail(out, "hello expected");
            out.push(Action::Close(id));
            self.client = None;
            return;
        }
        let busy = self.session.is_some() || self.pending_launch.is_some();
        match req {
            ClientInput::Hello => {
                self.client = Some(Client { id, hello: true });
                out.push(Action::Reply(
                    id,
                    Reply::Hello {
                        server: format!("orbit-greeterd {}", env!("CARGO_PKG_VERSION")),
                        test_mode: self.test_mode,
                    },
                ));
            }
            ClientInput::ListUsers => out.push(Action::SendUsers(id)),
            ClientInput::ListSessions => out.push(Action::SendSessions(id)),
            ClientInput::Begin(user) => {
                if busy {
                    return fail(out, "a session is starting");
                }
                if self.orphans.len() >= MAX_ORPHANS {
                    return fail(out, "too many pending attempts, try again shortly");
                }
                self.abandon_auth(out);
                let w = self.new_worker();
                self.auth = Some(Auth {
                    worker: w,
                    stage: Stage::Working,
                });
                out.push(Action::SpawnAuth(w, user));
            }
            ClientInput::Answer(secret) => match &mut self.auth {
                Some(a) if a.stage == Stage::AwaitingAnswer => {
                    a.stage = Stage::Working;
                    out.push(Action::ToWorker(
                        a.worker,
                        ToWorker::Answer { response: secret },
                    ));
                }
                _ => fail(out, "no prompt is open"),
            },
            ClientInput::Cancel => {
                self.abandon_auth(out);
                out.push(Action::Reply(id, Reply::Ok));
            }
            ClientInput::StartSession(spec) => {
                let Some(a) = self.auth.take_if(|a| a.stage == Stage::Authenticated) else {
                    return fail(out, "not authenticated");
                };
                out.push(Action::Reply(id, Reply::SessionStarting));
                match self.greeter {
                    Greeter::Running(g) => {
                        self.greeter = Greeter::Stopping(g);
                        out.push(Action::ToWorker(g, ToWorker::Terminate));
                        self.pending_launch = Some((a.worker, spec));
                    }
                    Greeter::Stopping(_) => self.pending_launch = Some((a.worker, spec)),
                    Greeter::Off | Greeter::RestartPending => {
                        self.greeter = Greeter::Off;
                        self.session = Some(a.worker);
                        out.push(Action::ToWorker(a.worker, ToWorker::Launch(spec)));
                    }
                }
            }
            ClientInput::PowerOff | ClientInput::Reboot => {
                if self.session.is_some() {
                    return fail(out, "a session is running");
                }
                out.push(if matches!(req, ClientInput::PowerOff) {
                    Action::PowerOff(id)
                } else {
                    Action::Reboot(id)
                });
            }
        }
    }

    fn worker_message(&mut self, w: WorkerId, msg: FromWorker, out: &mut Vec<Action>) {
        let is_auth = self.auth.as_ref().map(|a| a.worker) == Some(w);
        match msg {
            FromWorker::SessionStarted { pid } => {
                tracing::debug!(worker = w, pid, "session process started");
            }
            FromWorker::SessionEnded { code } => {
                tracing::debug!(worker = w, ?code, "session process ended");
            }
            FromWorker::Failed { message } => {
                tracing::warn!(worker = w, %message, "worker failed");
                if is_auth {
                    self.auth = None;
                    self.reply(
                        out,
                        Reply::Failed {
                            error: "login failed, see the system log".into(),
                        },
                    );
                }
            }
            _ if !is_auth => {
                // Late messages of abandoned conversations are dropped.
            }
            FromWorker::Prompt { echo, text } => {
                if let Some(a) = &mut self.auth {
                    a.stage = Stage::AwaitingAnswer;
                }
                self.reply(out, Reply::Prompt { echo, text });
            }
            FromWorker::Info { text } => self.reply(out, Reply::Info { text }),
            FromWorker::Error { text } => self.reply(out, Reply::Error { text }),
            FromWorker::PasswordExpired => self.reply(out, Reply::PasswordExpired),
            FromWorker::Authenticated { user } => {
                if let Some(a) = &mut self.auth {
                    a.stage = Stage::Authenticated;
                }
                self.reply(out, Reply::AuthSucceeded { user });
            }
            FromWorker::AuthFailed { reason } => {
                self.auth = None;
                self.reply(
                    out,
                    Reply::AuthFailed {
                        reason,
                        message: reason.message().to_owned(),
                    },
                );
            }
        }
    }

    fn worker_exited(&mut self, w: WorkerId, ran: Duration, out: &mut Vec<Action>) {
        if let Some(pos) = self.orphans.iter().position(|o| *o == w) {
            self.orphans.remove(pos);
            return;
        }
        if self.auth.as_ref().map(|a| a.worker) == Some(w) {
            self.auth = None;
            self.reply(
                out,
                Reply::Failed {
                    error: "authentication ended unexpectedly".into(),
                },
            );
            return;
        }
        if self.session == Some(w) {
            self.session = None;
            self.failures = 0;
            self.spawn_greeter(out);
            return;
        }
        match self.greeter {
            Greeter::Stopping(g) if g == w => {
                self.greeter = Greeter::Off;
                self.failures = 0;
                if let Some((sw, spec)) = self.pending_launch.take() {
                    self.session = Some(sw);
                    out.push(Action::ToWorker(sw, ToWorker::Launch(spec)));
                } else {
                    self.spawn_greeter(out);
                }
            }
            Greeter::Running(g) if g == w => {
                // The greeter died on its own: its front end is gone too.
                self.abandon_auth(out);
                if ran >= HEALTHY_RUNTIME {
                    self.failures = 0;
                }
                self.failures += 1;
                if self.failures >= MAX_GREETER_FAILURES {
                    tracing::error!(failures = self.failures, "greeter keeps failing");
                    self.greeter = Greeter::Off;
                    self.fallback = true;
                    out.push(Action::TextFallback);
                } else {
                    self.greeter = Greeter::RestartPending;
                    out.push(Action::ScheduleRestart(backoff(self.failures)));
                }
            }
            _ => {
                if self.pending_launch.as_ref().is_some_and(|(sw, _)| *sw == w) {
                    // The authenticated worker died while the greeter was
                    // stopping; the greeter comes back once it is down.
                    self.pending_launch = None;
                }
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use orbit_auth::FailureReason;

    fn spec() -> LaunchSpec {
        LaunchSpec {
            command: vec!["s".into()],
            env: vec![],
        }
    }

    /// Daemon with a running greeter (worker 1) and a greeted client 10.
    fn ready() -> Machine {
        let mut m = Machine::new(true, false);
        assert_eq!(m.handle(Input::Started), [Action::SpawnGreeter(1)]);
        assert!(m.handle(Input::Connected(10)).is_empty());
        let out = m.handle(Input::Client(10, ClientInput::Hello));
        assert!(matches!(out[0], Action::Reply(10, Reply::Hello { .. })));
        m
    }

    fn authenticate(m: &mut Machine) -> WorkerId {
        let out = m.handle(Input::Client(10, ClientInput::Begin(Some("anna".into()))));
        let Action::SpawnAuth(w, Some(_)) = out[0] else {
            panic!("{out:?}")
        };
        let out = m.handle(Input::Worker(
            w,
            FromWorker::Prompt {
                echo: false,
                text: "Password: ".into(),
            },
        ));
        assert!(matches!(out[0], Action::Reply(10, Reply::Prompt { .. })));
        let out = m.handle(Input::Client(10, ClientInput::Answer(Secret::from("x"))));
        assert!(matches!(
            out[0],
            Action::ToWorker(_, ToWorker::Answer { .. })
        ));
        let out = m.handle(Input::Worker(
            w,
            FromWorker::Authenticated {
                user: "anna".into(),
            },
        ));
        assert_eq!(
            out,
            [Action::Reply(
                10,
                Reply::AuthSucceeded {
                    user: "anna".into()
                }
            )]
        );
        w
    }

    #[test]
    fn hello_is_required() {
        let mut m = Machine::new(false, true);
        m.handle(Input::Connected(3));
        let out = m.handle(Input::Client(3, ClientInput::ListUsers));
        assert!(matches!(out[0], Action::Reply(3, Reply::Failed { .. })));
        assert_eq!(out[1], Action::Close(3));
        // The slot is free again.
        assert!(m.handle(Input::Connected(4)).is_empty());
    }

    #[test]
    fn only_one_client() {
        let mut m = ready();
        let out = m.handle(Input::Connected(11));
        assert_eq!(out.len(), 2);
        assert_eq!(out[1], Action::Close(11));
        // Requests from unknown connections are dropped.
        assert_eq!(
            m.handle(Input::Client(12, ClientInput::Hello)),
            [Action::Close(12)]
        );
    }

    #[test]
    fn login_stops_greeter_before_launch() {
        let mut m = ready();
        let w = authenticate(&mut m);
        let out = m.handle(Input::Client(10, ClientInput::StartSession(spec())));
        assert_eq!(
            out,
            [
                Action::Reply(10, Reply::SessionStarting),
                Action::ToWorker(1, ToWorker::Terminate)
            ]
        );
        // Greeter goes away, then the session is launched.
        m.handle(Input::Disconnected(10));
        let out = m.handle(Input::WorkerExited(1, Duration::from_secs(2)));
        assert_eq!(out, [Action::ToWorker(w, ToWorker::Launch(spec()))]);
        // No power off while a session runs.
        m.handle(Input::Connected(20));
        m.handle(Input::Client(20, ClientInput::Hello));
        let out = m.handle(Input::Client(20, ClientInput::PowerOff));
        assert!(matches!(out[0], Action::Reply(20, Reply::Failed { .. })));
        m.handle(Input::Disconnected(20));
        // Session ends: greeter is back.
        let out = m.handle(Input::WorkerExited(w, Duration::from_secs(3600)));
        assert!(matches!(out[0], Action::SpawnGreeter(_)));
    }

    #[test]
    fn answer_without_prompt_is_refused() {
        let mut m = ready();
        let out = m.handle(Input::Client(10, ClientInput::Answer(Secret::from("x"))));
        assert!(matches!(out[0], Action::Reply(10, Reply::Failed { .. })));
        let out = m.handle(Input::Client(10, ClientInput::StartSession(spec())));
        assert!(matches!(out[0], Action::Reply(10, Reply::Failed { .. })));
    }

    #[test]
    fn failed_auth_allows_retry() {
        let mut m = ready();
        let out = m.handle(Input::Client(10, ClientInput::Begin(None)));
        let Action::SpawnAuth(w, None) = out[0] else {
            panic!()
        };
        let out = m.handle(Input::Worker(
            w,
            FromWorker::AuthFailed {
                reason: FailureReason::BadCredentials,
            },
        ));
        assert!(matches!(
            out[0],
            Action::Reply(10, Reply::AuthFailed { .. })
        ));
        assert!(m.handle(Input::WorkerExited(w, Duration::ZERO)).is_empty());
        let out = m.handle(Input::Client(10, ClientInput::Begin(None)));
        assert!(matches!(out[0], Action::SpawnAuth(_, None)));
    }

    #[test]
    fn begin_again_abandons_old_conversation() {
        let mut m = ready();
        let out = m.handle(Input::Client(10, ClientInput::Begin(Some("a".into()))));
        let Action::SpawnAuth(old, _) = out[0] else {
            panic!()
        };
        let out = m.handle(Input::Client(10, ClientInput::Begin(Some("b".into()))));
        assert_eq!(out[0], Action::ToWorker(old, ToWorker::Cancel));
        assert!(matches!(out[1], Action::SpawnAuth(_, Some(_))));
        // Late prompt of the old worker is ignored.
        assert!(m
            .handle(Input::Worker(
                old,
                FromWorker::Prompt {
                    echo: true,
                    text: "x".into()
                }
            ))
            .is_empty());
        assert!(m
            .handle(Input::WorkerExited(old, Duration::ZERO))
            .is_empty());
    }

    #[test]
    fn orphans_are_bounded() {
        let mut m = ready();
        for _ in 0..=MAX_ORPHANS {
            m.handle(Input::Client(10, ClientInput::Begin(None)));
        }
        let out = m.handle(Input::Client(10, ClientInput::Begin(None)));
        assert!(matches!(out[0], Action::Reply(10, Reply::Failed { .. })));
    }

    #[test]
    fn disconnect_cancels_auth() {
        let mut m = ready();
        let out = m.handle(Input::Client(10, ClientInput::Begin(None)));
        let Action::SpawnAuth(w, _) = out[0] else {
            panic!()
        };
        let out = m.handle(Input::Disconnected(10));
        assert_eq!(out, [Action::ToWorker(w, ToWorker::Cancel)]);
    }

    #[test]
    fn cancel_is_acknowledged() {
        let mut m = ready();
        let out = m.handle(Input::Client(10, ClientInput::Cancel));
        assert_eq!(out, [Action::Reply(10, Reply::Ok)]);
    }

    #[test]
    fn greeter_crashes_back_off_then_fall_back() {
        let mut m = Machine::new(true, false);
        m.handle(Input::Started);
        let mut greeter = 1;
        for n in 1..MAX_GREETER_FAILURES {
            let out = m.handle(Input::WorkerExited(greeter, Duration::from_millis(100)));
            assert_eq!(out, [Action::ScheduleRestart(backoff(n))]);
            let out = m.handle(Input::RestartTimer);
            let Action::SpawnGreeter(g) = out[0] else {
                panic!("{out:?}")
            };
            greeter = g;
        }
        let out = m.handle(Input::WorkerExited(greeter, Duration::ZERO));
        assert_eq!(out, [Action::TextFallback]);
        assert!(m.in_fallback());
        assert!(m.handle(Input::RestartTimer).is_empty());
    }

    #[test]
    fn long_running_greeter_resets_failures() {
        let mut m = Machine::new(true, false);
        m.handle(Input::Started);
        let mut greeter = 1;
        for _ in 0..10 {
            let out = m.handle(Input::WorkerExited(greeter, HEALTHY_RUNTIME));
            assert_eq!(out, [Action::ScheduleRestart(backoff(1))]);
            let out = m.handle(Input::RestartTimer);
            let Action::SpawnGreeter(g) = out[0] else {
                panic!()
            };
            greeter = g;
        }
    }

    #[test]
    fn after_an_automatic_login_comes_the_login_screen() {
        let mut m = Machine::new(true, false);
        let out = m.handle(Input::SignIn("kim".into(), spec()));
        assert_eq!(
            out,
            [
                Action::SpawnSession(1, "kim".into()),
                Action::ToWorker(1, ToWorker::Launch(spec()))
            ]
        );
        // Also when the session could not start at all.
        let out = m.handle(Input::WorkerExited(1, Duration::from_millis(5)));
        assert_eq!(out, [Action::SpawnGreeter(2)]);
    }

    #[test]
    fn backoff_grows_and_caps() {
        assert_eq!(backoff(1), Duration::from_secs(1));
        assert_eq!(backoff(2), Duration::from_secs(2));
        assert_eq!(backoff(4), Duration::from_secs(8));
        assert_eq!(backoff(50), Duration::from_secs(32));
    }

    #[test]
    fn test_mode_launches_directly() {
        let mut m = Machine::new(false, true);
        assert!(m.handle(Input::Started).is_empty());
        m.handle(Input::Connected(10));
        m.handle(Input::Client(10, ClientInput::Hello));
        let w = authenticate(&mut m);
        let out = m.handle(Input::Client(10, ClientInput::StartSession(spec())));
        assert_eq!(
            out,
            [
                Action::Reply(10, Reply::SessionStarting),
                Action::ToWorker(w, ToWorker::Launch(spec()))
            ]
        );
        let out = m.handle(Input::Client(10, ClientInput::Begin(None)));
        assert!(matches!(out[0], Action::Reply(10, Reply::Failed { .. })));
        assert!(m.handle(Input::WorkerExited(w, Duration::ZERO)).is_empty());
    }

    #[test]
    fn power_requests_pass_through() {
        let mut m = ready();
        assert_eq!(
            m.handle(Input::Client(10, ClientInput::Reboot)),
            [Action::Reboot(10)]
        );
        assert_eq!(
            m.handle(Input::Client(10, ClientInput::PowerOff)),
            [Action::PowerOff(10)]
        );
    }

    #[test]
    fn auth_worker_failure_is_reported() {
        let mut m = ready();
        let out = m.handle(Input::Client(10, ClientInput::Begin(None)));
        let Action::SpawnAuth(w, _) = out[0] else {
            panic!()
        };
        let out = m.handle(Input::WorkerExited(w, Duration::ZERO));
        assert!(matches!(out[0], Action::Reply(10, Reply::Failed { .. })));
    }
}
