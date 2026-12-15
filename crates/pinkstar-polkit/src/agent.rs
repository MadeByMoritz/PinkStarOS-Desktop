// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The `org.freedesktop.PolicyKit1.AuthenticationAgent` object and its
//! registration with the polkit authority for the own login session.

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
};

use zbus::{interface, message::Header, Connection, OwnedObjectPath, OwnedVariant, Variant};

use crate::{
    frontend::{AuthFrontend, AuthId, AuthRequest, Msg, Outcome},
    helper::HelperCommand,
    identity::{default_index, expand_system, parse_identities, Identity, RawIdentity},
    oneshot,
    session::Session,
};

/// Object path of the agent.
pub const AGENT_PATH: &str = "/org/pinkstaros/PolicyKit1/AuthenticationAgent";
/// Name of the polkit authority.
pub const AUTHORITY_NAME: &str = "org.freedesktop.PolicyKit1";
const AUTHORITY_PATH: &str = "/org/freedesktop/PolicyKit1/Authority";
const AUTHORITY_IFACE: &str = "org.freedesktop.PolicyKit1.Authority";

/// Resolves polkit's identities to users.
pub type IdentityResolver = Arc<dyn Fn(&[RawIdentity]) -> Vec<Identity> + Send + Sync>;

/// Which bus to use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Bus {
    /// The system bus, where polkitd lives.
    System,
    /// An explicit address (tests with a private bus).
    Address(String),
}

/// The subject the agent registers for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Subject {
    /// A logind session id.
    Session(String),
}

/// What [`Agent::start`] sets up.
pub struct AgentConfig {
    /// Bus of the authority.
    pub bus: Bus,
    /// Register for this subject; `None` finds the own login session
    /// (`XDG_SESSION_ID`, else logind by process id).
    pub subject: Option<Subject>,
    /// Locale for the messages polkit sends; `None` reads the environment.
    pub locale: Option<String>,
    /// The dialog; `None` cancels every request cleanly.
    pub frontend: Option<Arc<dyn AuthFrontend>>,
    /// The helper; `None` uses the installed `polkit-agent-helper-1`.
    pub helper: Option<HelperCommand>,
    /// Resolves polkit's identities to users; `None` uses the password and
    /// group databases.
    pub identities: Option<IdentityResolver>,
}

/// Errors polkit understands.
#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.PolicyKit1.Error")]
pub enum AgentError {
    /// Transport error.
    #[zbus(error)]
    ZBus(zbus::Error),
    /// Authentication could not be done.
    Failed(String),
    /// Cancelled by the user or polkit.
    Cancelled(String),
    /// The caller is not the polkit authority.
    NotAuthorized(String),
}

struct Shared {
    frontend: Option<Arc<dyn AuthFrontend>>,
    helper: Option<HelperCommand>,
    identities: IdentityResolver,
    next_id: AtomicU64,
    running: Mutex<HashMap<String, mpsc::Sender<Msg>>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct AgentObject {
    shared: Arc<Shared>,
}

/// Only polkitd may start authentications: a caller that is not the owner
/// of the authority's name is refused.
async fn caller_is_authority(conn: &Connection, header: &Header<'_>) -> bool {
    let Some(sender) = header.sender() else {
        return false;
    };
    let reply = conn
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetNameOwner",
            &(AUTHORITY_NAME,),
        )
        .await;
    match reply.and_then(|r| r.body().deserialize::<String>()) {
        Ok(owner) => owner == sender.as_str(),
        Err(_) => false,
    }
}

#[interface(name = "org.freedesktop.PolicyKit1.AuthenticationAgent")]
impl AgentObject {
    #[allow(clippy::too_many_arguments)]
    async fn begin_authentication(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        action_id: String,
        message: String,
        icon_name: String,
        details: HashMap<String, String>,
        cookie: String,
        identities: Vec<(String, HashMap<String, OwnedVariant>)>,
    ) -> Result<(), AgentError> {
        if !caller_is_authority(conn, &header).await {
            return Err(AgentError::NotAuthorized(
                "only the polkit authority may ask".into(),
            ));
        }
        let Some(frontend) = self.shared.frontend.clone() else {
            tracing::info!(action = %action_id, "no authentication dialog available");
            return Err(AgentError::Cancelled(
                "no authentication dialog available".into(),
            ));
        };
        let Some(helper) = self.shared.helper.clone() else {
            return Err(AgentError::Failed(
                "polkit-agent-helper-1 is not installed".into(),
            ));
        };
        let ids = (self.shared.identities)(&parse_identities(&identities));
        let own = rustix::process::getuid().as_raw();
        let request = AuthRequest {
            action_id: action_id.clone(),
            message,
            icon_name,
            details: details.into_iter().collect(),
            default_identity: default_index(&ids, own),
            identities: ids,
        };
        let id = AuthId(self.shared.next_id.fetch_add(1, Ordering::Relaxed));
        let (tx, rx) = mpsc::channel();
        {
            let mut running = lock(&self.shared.running);
            if running.contains_key(&cookie) {
                return Err(AgentError::Failed("authentication already running".into()));
            }
            running.insert(cookie.clone(), tx.clone());
        }
        tracing::info!(action = %action_id, id = id.0, "authentication requested");
        let session = Session {
            id,
            request,
            cookie: cookie.clone(),
            helper,
            frontend,
            tx,
            rx,
        };
        let (done_tx, done_rx) = oneshot::channel();
        let spawned = thread::Builder::new()
            .name("polkit-session".into())
            .spawn(move || done_tx.send(session.run()));
        let outcome = match spawned {
            Ok(_) => done_rx.recv().await,
            Err(e) => Outcome::Failed(e.to_string()),
        };
        lock(&self.shared.running).remove(&cookie);
        tracing::info!(action = %action_id, id = id.0, ?outcome, "authentication ended");
        match outcome {
            Outcome::Success => Ok(()),
            Outcome::Cancelled => Err(AgentError::Cancelled("cancelled".into())),
            Outcome::Failed(m) => Err(AgentError::Failed(m)),
        }
    }

    async fn cancel_authentication(
        &self,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
        cookie: String,
    ) -> Result<(), AgentError> {
        if !caller_is_authority(conn, &header).await {
            return Err(AgentError::NotAuthorized(
                "only the polkit authority may cancel".into(),
            ));
        }
        match lock(&self.shared.running).get(&cookie) {
            Some(tx) => {
                let _ = tx.send(Msg::Cancel);
                Ok(())
            }
            None => Err(AgentError::Failed("no such authentication".into())),
        }
    }
}

fn locale_from_env() -> String {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .find(|v| !v.is_empty())
        .unwrap_or_else(|| "C".into())
}

/// The own logind session: `XDG_SESSION_ID`, else logind's answer for this
/// process.
async fn own_session(conn: &Connection) -> Option<String> {
    if let Ok(id) = std::env::var("XDG_SESSION_ID") {
        if !id.is_empty() {
            return Some(id);
        }
    }
    let pid = rustix::process::getpid().as_raw_nonzero().get() as u32;
    let reply = conn
        .call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            "GetSessionByPID",
            &(pid,),
        )
        .await
        .ok()?;
    let path: OwnedObjectPath = reply.body().deserialize().ok()?;
    let reply = conn
        .call_method(
            Some("org.freedesktop.login1"),
            path.as_str(),
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.freedesktop.login1.Session", "Id"),
        )
        .await
        .ok()?;
    let v: OwnedVariant = reply.body().deserialize().ok()?;
    match &*v {
        Variant::Str(s) => Some(s.as_str().to_owned()),
        _ => None,
    }
}

type SubjectValue = (String, HashMap<String, OwnedVariant>);

fn subject_value(s: &Subject) -> Option<SubjectValue> {
    match s {
        Subject::Session(id) => {
            let v = OwnedVariant::try_from(Variant::from(id.as_str())).ok()?;
            Some((
                "unix-session".into(),
                HashMap::from([("session-id".into(), v)]),
            ))
        }
    }
}

async fn register(conn: &Connection, subject: &SubjectValue, locale: &str) -> zbus::Result<()> {
    let path = zbus::ObjectPath::try_from(AGENT_PATH)?;
    let options: HashMap<String, OwnedVariant> = HashMap::new();
    let with_options = conn
        .call_method(
            Some(AUTHORITY_NAME),
            AUTHORITY_PATH,
            Some(AUTHORITY_IFACE),
            "RegisterAuthenticationAgentWithOptions",
            &(subject, locale, &path, options),
        )
        .await;
    if with_options.is_ok() {
        return Ok(());
    }
    conn.call_method(
        Some(AUTHORITY_NAME),
        AUTHORITY_PATH,
        Some(AUTHORITY_IFACE),
        "RegisterAuthenticationAgent",
        &(subject, locale, &path),
    )
    .await
    .map(|_| ())
}

async fn unregister(conn: &Connection, subject: &SubjectValue) {
    let Ok(path) = zbus::ObjectPath::try_from(AGENT_PATH) else {
        return;
    };
    if let Err(e) = conn
        .call_method(
            Some(AUTHORITY_NAME),
            AUTHORITY_PATH,
            Some(AUTHORITY_IFACE),
            "UnregisterAuthenticationAgent",
            &(subject, &path),
        )
        .await
    {
        tracing::debug!(error = %e, "unregistering the agent failed");
    }
}

/// The running agent. Dropping it unregisters from polkit and cancels
/// running authentications.
pub struct Agent {
    stop: Arc<zruntime::Event>,
    thread: Option<thread::JoinHandle<()>>,
    shared: Arc<Shared>,
    session_id: String,
}

impl Agent {
    /// Connects, exports the agent object and registers it with polkit for
    /// the session. Fails if polkit refuses (another agent is registered
    /// for the session, or there is no session).
    pub fn start(config: AgentConfig) -> std::io::Result<Self> {
        let shared = Arc::new(Shared {
            frontend: config.frontend,
            helper: config.helper.or_else(HelperCommand::system),
            identities: config
                .identities
                .unwrap_or_else(|| Arc::new(|raw: &[RawIdentity]| expand_system(raw))),
            next_id: AtomicU64::new(1),
            running: Mutex::new(HashMap::new()),
        });
        let stop = Arc::new(zruntime::Event::new());
        let thread_stop = stop.clone();
        let (tx, rx) = mpsc::channel::<Result<String, String>>();
        let thread_shared = shared.clone();
        let bus = config.bus;
        let subject = config.subject;
        let locale = config.locale.unwrap_or_else(locale_from_env);
        let thread = thread::Builder::new()
            .name("pinkstar-polkit".into())
            .spawn(move || {
                zruntime::block_on(async move {
                    let listener = thread_stop.listen();
                    let builder = match &bus {
                        Bus::System => zbus::conn::Builder::system(),
                        Bus::Address(a) => zbus::conn::Builder::address(a.as_str()),
                    };
                    let conn = match builder.build().await {
                        Ok(c) => c,
                        Err(e) => {
                            let _ = tx.send(Err(e.to_string()));
                            return;
                        }
                    };
                    if let Err(e) = conn
                        .object_server()
                        .at(
                            AGENT_PATH,
                            AgentObject {
                                shared: thread_shared,
                            },
                        )
                        .await
                    {
                        let _ = tx.send(Err(e.to_string()));
                        return;
                    }
                    let session = match subject {
                        Some(Subject::Session(id)) => Some(id),
                        None => own_session(&conn).await,
                    };
                    let Some(session) = session else {
                        let _ = tx.send(Err("no login session for this process".into()));
                        return;
                    };
                    let Some(value) = subject_value(&Subject::Session(session.clone())) else {
                        let _ = tx.send(Err("invalid session id".into()));
                        return;
                    };
                    if let Err(e) = register(&conn, &value, &locale).await {
                        let _ = tx.send(Err(format!("polkit refused the agent: {e}")));
                        return;
                    }
                    tracing::info!(session = %session, "polkit agent registered");
                    let _ = tx.send(Ok(session));
                    listener.await;
                    unregister(&conn, &value).await;
                });
            })?;
        match rx.recv() {
            Ok(Ok(session_id)) => Ok(Self {
                stop,
                thread: Some(thread),
                shared,
                session_id,
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(std::io::Error::other(e))
            }
            Err(_) => Err(std::io::Error::other("agent thread ended early")),
        }
    }

    /// The session the agent is registered for.
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// Number of authentications in progress.
    pub fn running(&self) -> usize {
        lock(&self.shared.running).len()
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        for tx in lock(&self.shared.running).values() {
            let _ = tx.send(Msg::Cancel);
        }
        self.stop.notify(usize::MAX);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subject_shape() {
        let v = subject_value(&Subject::Session("c2".into()));
        let Some((kind, details)) = v else {
            panic!("no subject")
        };
        assert_eq!(kind, "unix-session");
        assert!(matches!(&*details["session-id"], Variant::Str(s) if s.as_str() == "c2"));
        assert!(!locale_from_env().is_empty());
    }
}
