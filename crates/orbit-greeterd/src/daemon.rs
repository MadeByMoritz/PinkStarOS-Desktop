// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The executor around [`Machine`]: sockets, worker processes, timers.
//!
//! Every source of input runs on its own small thread and posts into one
//! channel; the main thread feeds the machine and carries out its actions.
//! The main thread never blocks on a front end: writes to clients have a
//! timeout and a stuck client is disconnected.

use std::collections::HashMap;
use std::io::Write;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

use orbit_auth::pam::MockPam;
use orbit_auth::protocol::{
    self, decode_request, LineReader, ProtocolError, Reply, Request, UserEntry,
};
use orbit_auth::users;

use crate::autologin;
use crate::config::Config;
use crate::machine::{Action, ClientInput, ConnId, Input, Machine, WorkerId};
use crate::sessions::{self, Session};
use crate::system::{self, Power};
use crate::wire::{self, FromWorker, LaunchSpec, SessionClass, StartSpec, ToWorker};

const CLIENT_WRITE_TIMEOUT: Duration = Duration::from_secs(2);
const SEAT: &str = "seat0";

/// How the daemon runs.
#[derive(Debug, Clone)]
pub struct Options {
    /// Settings.
    pub config: Config,
    /// Socket path for the front end.
    pub socket: PathBuf,
    /// Mock authentication, no VT, no greeter, no privilege changes.
    pub test_mode: bool,
}

enum Ev {
    Accepted(UnixStream),
    Request(ConnId, Result<Request, ProtocolError>),
    Closed(ConnId),
    Worker(WorkerId, FromWorker),
    WorkerExited(WorkerId, Duration),
    RestartTimer,
}

struct Executor {
    opts: Options,
    tx: Sender<Ev>,
    clients: HashMap<ConnId, UnixStream>,
    workers: HashMap<WorkerId, UnixStream>,
    next_conn: ConnId,
}

/// Runs the daemon until the text login takes over or the listener dies.
/// Returns the process exit code.
pub fn run(opts: Options) -> i32 {
    let group = if opts.test_mode {
        None
    } else {
        match users::lookup_user(&opts.config.greeter_user) {
            Some(pw) => Some(pw.gid),
            None => {
                tracing::error!(user = %opts.config.greeter_user, "greeter user does not exist");
                return fallback_or_fail(&opts);
            }
        }
    };
    let allowed_uid = if opts.test_mode {
        // SAFETY: getuid cannot fail.
        unsafe { libc::getuid() }
    } else {
        match users::lookup_user(&opts.config.greeter_user) {
            Some(pw) => pw.uid,
            None => return fallback_or_fail(&opts),
        }
    };
    let listener = match system::bind_socket(&opts.socket, group) {
        Ok(l) => l,
        Err(e) => {
            tracing::error!(error = %e, path = %opts.socket.display(), "cannot create socket");
            return fallback_or_fail(&opts);
        }
    };
    let (tx, rx) = mpsc::channel();
    spawn_listener(listener, allowed_uid, tx.clone());
    let mut exec = Executor {
        opts,
        tx,
        clients: HashMap::new(),
        workers: HashMap::new(),
        next_conn: 1,
    };
    let mut machine = Machine::new(!exec.opts.test_mode, exec.opts.test_mode);
    tracing::info!(
        socket = %exec.opts.socket.display(),
        test_mode = exec.opts.test_mode,
        "greeter daemon ready"
    );
    let mut pending = vec![match exec.automatic() {
        Some((user, spec)) => {
            tracing::info!(%user, "signing in without a password, as configured");
            Input::SignIn(user, spec)
        }
        None => Input::Started,
    }];
    loop {
        for input in pending.drain(..) {
            for action in machine.handle(input) {
                if let Some(code) = exec.execute(action) {
                    return code;
                }
            }
        }
        let Ok(ev) = rx.recv() else {
            return 1;
        };
        if matches!(ev, Ev::Accepted(_)) {
            pending.extend(exec.take_gone().into_iter().map(Input::Disconnected));
        }
        if let Some(input) = exec.translate(ev) {
            pending.push(input);
        }
    }
}

fn fallback_or_fail(opts: &Options) -> i32 {
    if opts.test_mode {
        return 1;
    }
    match system::start_text_login(opts.config.vt) {
        Ok(()) => 0,
        Err(e) => {
            tracing::error!(error = %e, "cannot start the text login");
            1
        }
    }
}

fn spawn_listener(listener: UnixListener, allowed_uid: u32, tx: Sender<Ev>) {
    let spawned = std::thread::Builder::new()
        .name("listener".into())
        .spawn(move || {
            for stream in listener.incoming() {
                let stream = match stream {
                    Ok(s) => s,
                    Err(e) => {
                        tracing::warn!(error = %e, "accept failed");
                        continue;
                    }
                };
                match system::peer_uid(&stream) {
                    Ok(uid) if uid == allowed_uid => {
                        if tx.send(Ev::Accepted(stream)).is_err() {
                            return;
                        }
                    }
                    Ok(uid) => tracing::warn!(uid, "rejected connection from foreign user"),
                    Err(e) => tracing::warn!(error = %e, "cannot read peer credentials"),
                }
            }
        });
    if let Err(e) = spawned {
        tracing::error!(error = %e, "cannot start the listener thread");
    }
}

fn user_entry(name: &str, display: &str, icon: Option<String>) -> UserEntry {
    UserEntry {
        name: name.to_owned(),
        display_name: display.to_owned(),
        icon,
        avatar: users::default_avatar(name).to_owned(),
    }
}

/// The other end of the connection is closed.
fn hung_up(stream: &UnixStream) -> bool {
    let mut fd = libc::pollfd {
        fd: stream.as_raw_fd(),
        events: 0,
        revents: 0,
    };
    // SAFETY: one valid pollfd; does not wait.
    let ready = unsafe { libc::poll(&mut fd, 1, 0) };
    ready > 0 && fd.revents & (libc::POLLHUP | libc::POLLERR) != 0
}

impl Executor {
    /// Forget connections that have ended although their reader has not said
    /// so yet. Listener and readers run on threads of their own: without
    /// this, a front end that starts right after another one ended could be
    /// turned away because of it.
    fn take_gone(&mut self) -> Vec<ConnId> {
        let gone: Vec<ConnId> = self
            .clients
            .iter()
            .filter(|(_, stream)| hung_up(stream))
            .map(|(id, _)| *id)
            .collect();
        for id in &gone {
            self.clients.remove(id);
        }
        gone
    }

    fn translate(&mut self, ev: Ev) -> Option<Input> {
        match ev {
            Ev::Accepted(stream) => {
                let id = self.next_conn;
                self.next_conn += 1;
                let reader = match stream.try_clone() {
                    Ok(r) => r,
                    Err(e) => {
                        tracing::warn!(error = %e, "cannot clone client socket");
                        return None;
                    }
                };
                let _ = stream.set_write_timeout(Some(CLIENT_WRITE_TIMEOUT));
                self.clients.insert(id, stream);
                let tx = self.tx.clone();
                let spawned = std::thread::Builder::new()
                    .name(format!("client-{id}"))
                    .spawn(move || read_client(id, reader, tx));
                if spawned.is_err() {
                    self.clients.remove(&id);
                    return None;
                }
                tracing::info!(conn = id, "greeter connected");
                Some(Input::Connected(id))
            }
            // The last words of a connection that is already forgotten.
            Ev::Request(id, _) if !self.clients.contains_key(&id) => None,
            Ev::Request(id, Ok(req)) => self.client_input(id, req).map(|ci| Input::Client(id, ci)),
            Ev::Request(id, Err(e)) => {
                tracing::warn!(conn = id, error = %e, "invalid request, closing connection");
                self.reply(
                    id,
                    &Reply::Failed {
                        error: e.to_string(),
                    },
                );
                self.close(id);
                Some(Input::Disconnected(id))
            }
            Ev::Closed(id) => {
                self.clients.remove(&id);
                Some(Input::Disconnected(id))
            }
            Ev::Worker(id, msg) => Some(Input::Worker(id, msg)),
            Ev::WorkerExited(id, ran) => {
                self.workers.remove(&id);
                Some(Input::WorkerExited(id, ran))
            }
            Ev::RestartTimer => Some(Input::RestartTimer),
        }
    }

    fn client_input(&mut self, id: ConnId, req: Request) -> Option<ClientInput> {
        Some(match req {
            Request::Hello { client } => {
                tracing::info!(conn = id, %client, "hello");
                ClientInput::Hello
            }
            Request::ListUsers => ClientInput::ListUsers,
            Request::ListSessions => ClientInput::ListSessions,
            Request::Begin { user } => ClientInput::Begin(user),
            Request::Answer { response } => ClientInput::Answer(response),
            Request::Cancel => ClientInput::Cancel,
            Request::StartSession { session } => match self.resolve_session(session.as_deref()) {
                Some(spec) => ClientInput::StartSession(spec),
                None => {
                    self.reply(
                        id,
                        &Reply::Failed {
                            error: "unknown session".into(),
                        },
                    );
                    return None;
                }
            },
            Request::PowerOff => ClientInput::PowerOff,
            Request::Reboot => ClientInput::Reboot,
        })
    }

    /// Who is signed in without a password, once after the machine started.
    fn automatic(&self) -> Option<(String, LaunchSpec)> {
        if self.opts.test_mode {
            return None;
        }
        let user = autologin::user(Path::new(autologin::PATH))?;
        // Signing out leads to the login screen, and so does a restart of
        // this daemon.
        if !autologin::first_time(Path::new(autologin::MARKER)) {
            return None;
        }
        if users::lookup_user(&user).is_none_or(|u| u.uid < autologin::FIRST_USER) {
            tracing::warn!(%user, "cannot sign in without a password: no such user");
            return None;
        }
        Some((user, self.resolve_session(None)?))
    }

    fn sessions(&self) -> Vec<Session> {
        sessions::load_sessions(&self.opts.config.session_dirs)
    }

    fn resolve_session(&self, id: Option<&str>) -> Option<LaunchSpec> {
        let list = self.sessions();
        let (command, names) = match id {
            None => {
                let cmd = self.opts.config.session_command.clone();
                let names = list
                    .iter()
                    .find(|s| s.command == cmd)
                    .and_then(|s| s.desktop_names.clone());
                (cmd, names)
            }
            Some(id) => {
                let s = list.into_iter().find(|s| s.id == id)?;
                (s.command, s.desktop_names)
            }
        };
        let mut env = Vec::new();
        if let Some(names) = names {
            env.push(("XDG_CURRENT_DESKTOP".to_owned(), names.clone()));
            env.push((
                "XDG_SESSION_DESKTOP".to_owned(),
                names.split(':').next().unwrap_or_default().to_owned(),
            ));
        }
        Some(LaunchSpec { command, env })
    }

    fn reply(&mut self, id: ConnId, reply: &Reply) {
        let Some(stream) = self.clients.get_mut(&id) else {
            return;
        };
        if let Err(e) = stream.write_all(&protocol::encode_reply(reply)) {
            tracing::warn!(conn = id, error = %e, "cannot write to greeter, closing");
            self.close(id);
        }
    }

    fn close(&mut self, id: ConnId) {
        if let Some(s) = self.clients.remove(&id) {
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
    }

    fn send_worker(&mut self, id: WorkerId, msg: &ToWorker) {
        if let Some(s) = self.workers.get_mut(&id) {
            if let Err(e) = wire::send(s, msg) {
                tracing::warn!(worker = id, error = %e, "cannot write to worker");
            }
        }
    }

    fn spawn_worker(&mut self, id: WorkerId, start: StartSpec) -> bool {
        let result = (|| -> std::io::Result<()> {
            let (ours, theirs) = UnixStream::pair()?;
            // Not the path of the program: an upgrade replaces that file, and
            // this link still leads to the version that is running.
            let mut cmd = Command::new("/proc/self/exe");
            cmd.arg("--worker");
            if self.opts.test_mode {
                cmd.arg("--test-mode");
            }
            let mut child = cmd
                .stdin(Stdio::from(OwnedFd::from(theirs)))
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .spawn()?;
            let mut writer = ours.try_clone()?;
            wire::send(&mut writer, &ToWorker::Start(start))?;
            self.workers.insert(id, writer);
            let tx = self.tx.clone();
            let started = Instant::now();
            std::thread::Builder::new()
                .name(format!("worker-{id}"))
                .spawn(move || {
                    let mut reader = LineReader::new(ours);
                    while let Ok(Some(msg)) = wire::recv::<_, FromWorker>(&mut reader) {
                        if tx.send(Ev::Worker(id, msg)).is_err() {
                            break;
                        }
                    }
                    let status = child.wait();
                    tracing::debug!(worker = id, ?status, "worker exited");
                    let _ = tx.send(Ev::WorkerExited(id, started.elapsed()));
                })?;
            Ok(())
        })();
        match result {
            Ok(()) => true,
            Err(e) => {
                tracing::error!(worker = id, error = %e, "cannot start worker");
                // Report it like a crash so the machine's rules apply.
                let _ = self.tx.send(Ev::WorkerExited(id, Duration::ZERO));
                false
            }
        }
    }

    fn users(&self) -> Vec<UserEntry> {
        if self.opts.test_mode {
            return MockPam::demo(Duration::ZERO)
                .account_names()
                .iter()
                .map(|n| user_entry(n, n, None))
                .collect();
        }
        let (list, source) = users::login_users();
        tracing::debug!(?source, count = list.len(), "user list");
        list.iter()
            .map(|u| {
                user_entry(
                    &u.name,
                    u.display_name(),
                    u.icon_file
                        .as_ref()
                        .map(|p| p.to_string_lossy().into_owned()),
                )
            })
            .collect()
    }

    fn power(&mut self, id: ConnId, what: Power) {
        if self.opts.test_mode {
            tracing::info!(?what, "test mode: power request not executed");
            self.reply(id, &Reply::Ok);
            return;
        }
        tracing::info!(?what, "power request from the greeter");
        let reply = match system::request_power(what) {
            Ok(()) => Reply::Ok,
            Err(e) => {
                tracing::warn!(error = %e, "logind refused the power request");
                Reply::Failed { error: e }
            }
        };
        self.reply(id, &reply);
    }

    /// Carries out one action; `Some(code)` ends the daemon.
    fn execute(&mut self, action: Action) -> Option<i32> {
        let cfg = self.opts.config.clone();
        let vt = (!self.opts.test_mode).then_some(cfg.vt);
        match action {
            Action::SpawnGreeter(id) => {
                if let Some(vt) = vt {
                    if let Err(e) = system::activate_vt(vt) {
                        tracing::warn!(vt, error = %e, "cannot switch to the greeter VT");
                    }
                }
                let start = StartSpec {
                    service: cfg.greeter_service.clone(),
                    user: Some(cfg.greeter_user.clone()),
                    authenticate: false,
                    class: SessionClass::Greeter,
                    vt,
                    seat: SEAT.into(),
                };
                if self.spawn_worker(id, start) {
                    let launch = LaunchSpec {
                        command: cfg.greeter_command.clone(),
                        env: vec![(
                            protocol::SOCKET_ENV.to_owned(),
                            self.opts.socket.to_string_lossy().into_owned(),
                        )],
                    };
                    self.send_worker(id, &ToWorker::Launch(launch));
                }
            }
            Action::SpawnAuth(id, user) => {
                let start = StartSpec {
                    service: cfg.login_service.clone(),
                    user,
                    authenticate: true,
                    class: SessionClass::User,
                    vt,
                    seat: SEAT.into(),
                };
                self.spawn_worker(id, start);
            }
            Action::SpawnSession(id, user) => {
                let start = StartSpec {
                    service: cfg.login_service.clone(),
                    user: Some(user),
                    authenticate: false,
                    class: SessionClass::User,
                    vt,
                    seat: SEAT.into(),
                };
                if let Some(vt) = vt {
                    if let Err(e) = system::activate_vt(vt) {
                        tracing::warn!(vt, error = %e, "cannot switch to the session VT");
                    }
                }
                self.spawn_worker(id, start);
            }
            Action::ToWorker(id, msg) => self.send_worker(id, &msg),
            Action::Reply(id, reply) => self.reply(id, &reply),
            Action::SendUsers(id) => {
                let users = self.users();
                self.reply(id, &Reply::Users { users });
            }
            Action::SendSessions(id) => {
                let list = self.sessions();
                let default = sessions::default_session_id(&list, &cfg.session_command);
                let sessions = list.iter().map(Session::entry).collect();
                self.reply(id, &Reply::Sessions { sessions, default });
            }
            Action::Close(id) => self.close(id),
            Action::ScheduleRestart(delay) => {
                tracing::warn!(?delay, "greeter exited, restarting");
                let tx = self.tx.clone();
                let spawned = std::thread::Builder::new()
                    .name("restart-timer".into())
                    .spawn(move || {
                        std::thread::sleep(delay);
                        let _ = tx.send(Ev::RestartTimer);
                    });
                if spawned.is_err() {
                    let _ = self.tx.send(Ev::RestartTimer);
                }
            }
            Action::PowerOff(id) => self.power(id, Power::Off),
            Action::Reboot(id) => self.power(id, Power::Reboot),
            Action::TextFallback => {
                if self.opts.test_mode {
                    tracing::error!("test mode: would fall back to the text login now");
                    return None;
                }
                tracing::error!(vt = cfg.vt, "falling back to the text login");
                return Some(fallback_or_fail(&self.opts));
            }
        }
        None
    }
}

fn read_client(id: ConnId, stream: UnixStream, tx: Sender<Ev>) {
    let mut reader = LineReader::new(stream);
    loop {
        match reader.read_line() {
            Ok(Some(mut line)) => {
                let req = decode_request(&mut line);
                let failed = req.is_err();
                if tx.send(Ev::Request(id, req)).is_err() || failed {
                    return;
                }
            }
            Ok(None) | Err(_) => {
                let _ = tx.send(Ev::Closed(id));
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_connection_is_noticed_at_once() {
        let (ours, theirs) = UnixStream::pair().unwrap_or_else(|e| panic!("{e}"));
        assert!(!hung_up(&ours));
        // Something unread does not hide the end.
        let mut writer = &theirs;
        writer.write_all(b"x").unwrap_or_else(|e| panic!("{e}"));
        assert!(!hung_up(&ours));
        drop(theirs);
        assert!(hung_up(&ours));
    }
}
