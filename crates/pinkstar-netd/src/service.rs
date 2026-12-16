// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `org.pinkstaros.Net` on the system bus.
//!
//! The state goes out as JSON: `GetState` returns it, `Changed` carries every
//! new one. Scanning and changing networks need the polkit actions below,
//! which the user at the machine has without a password, as with
//! NetworkManager. `Connect` answers when the network is up or has failed.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

use rustix::fs::inotify;
use zbus::{interface, message::Header, Connection, Variant};

use crate::{
    config::{Network, Source},
    ctrl::Ctrl,
    dns,
    enterprise::{self, Enterprise},
    link,
    state::{Interface, Link, Security, State},
    Error, Paths, Result,
};

pub const BUS_NAME: &str = "org.pinkstaros.Net";
pub const PATH: &str = "/org/pinkstaros/Net";
pub const IFACE: &str = "org.pinkstaros.Net1";
/// Scan, connect and disconnect.
const CONTROL: &str = "org.pinkstaros.net.control";
/// Add and remove networks for good.
const MODIFY: &str = "org.pinkstaros.net.modify";

/// Without anything to do the service ends after this time.
const IDLE: Duration = Duration::from_secs(60);
/// How long an event thread sleeps at most before it looks whether it is
/// still wanted.
const EVENT_WAIT: Duration = Duration::from_secs(600);
/// Events come in bursts while a connection is made.
const SETTLE: Duration = Duration::from_millis(80);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// An interface with what identifies its running supplicant.
struct Known {
    source: Source,
    socket: u64,
    snapshot: Interface,
}

struct Core {
    paths: Paths,
    conn: Connection,
    /// Ask polkit; off only for tests on a private bus.
    polkit: bool,
    known: Mutex<HashMap<String, Known>>,
    sent: Mutex<State>,
    /// One change at a time per service: they are rare and slow.
    changing: Mutex<()>,
}

impl Core {
    fn state(&self) -> State {
        let mut interfaces: Vec<Interface> = lock(&self.known)
            .values()
            .map(|k| k.snapshot.clone())
            .collect();
        interfaces.sort_by(|a, b| a.name.cmp(&b.name));
        State { interfaces }
    }

    /// Send the state if it is new.
    fn publish(&self) {
        let state = self.state();
        let before: HashMap<String, Link> = {
            let mut sent = lock(&self.sent);
            if *sent == state {
                return;
            }
            let old = std::mem::replace(&mut *sent, state.clone());
            old.interfaces
                .into_iter()
                .map(|i| (i.name, i.link))
                .collect()
        };
        for i in &state.interfaces {
            if i.link == Link::Connected && before.get(&i.name) != Some(&Link::Connected) {
                zbus::block_on(dns::plain_link(&self.conn, &i.name));
            }
        }
        let text = json(&state);
        let done =
            zbus::block_on(
                self.conn
                    .emit_signal(None::<&str>, PATH, IFACE, "Changed", &text),
            );
        if let Err(e) = done {
            tracing::warn!(error = %e, "state not sent");
        }
    }

    /// Read an interface again; one that does not answer is gone.
    fn refresh(&self, name: &str) {
        let found = lock(&self.known)
            .get(name)
            .map(|k| (k.source.clone(), k.socket));
        let Some((source, socket)) = found else {
            return;
        };
        match link::snapshot(&self.paths, name, &source) {
            Ok(s) => {
                if let Some(k) = lock(&self.known).get_mut(name) {
                    k.snapshot = s;
                }
                self.publish();
            }
            Err(e) => {
                tracing::info!(interface = name, error = %e, "no answer");
                self.gone(name, socket);
            }
        }
    }

    /// A supplicant ended. Its successor may be known already.
    fn gone(&self, name: &str, socket: u64) {
        {
            let mut known = lock(&self.known);
            if known.get(name).is_some_and(|k| k.socket == socket) {
                known.remove(name);
            }
        }
        self.publish();
    }

    /// Look which interfaces there are and follow the new ones.
    fn rescan(self: &Arc<Self>) {
        let mut found = HashMap::new();
        for (name, source) in link::interfaces(&self.paths) {
            let Ok(meta) = std::fs::metadata(self.paths.ctrl.join(&name)) else {
                continue;
            };
            let socket = std::os::unix::fs::MetadataExt::ino(&meta);
            match link::snapshot(&self.paths, &name, &source) {
                Ok(snapshot) => {
                    let known = Known {
                        source,
                        socket,
                        snapshot,
                    };
                    found.insert(name, known);
                }
                Err(e) => tracing::info!(interface = name, error = %e, "interface skipped"),
            }
        }
        let fresh: Vec<(String, u64)> = {
            let mut known = lock(&self.known);
            let old: HashMap<String, u64> =
                known.drain().map(|(name, k)| (name, k.socket)).collect();
            *known = found;
            known
                .iter()
                .filter(|(name, k)| old.get(*name) != Some(&k.socket))
                .map(|(name, k)| (name.clone(), k.socket))
                .collect()
        };
        for (name, socket) in fresh {
            tracing::info!(interface = name, "following");
            let core = Arc::clone(self);
            let label = format!("wpa-{name}");
            let spawned = thread::Builder::new()
                .name(label)
                .spawn(move || core.follow(&name, socket));
            if let Err(e) = spawned {
                tracing::error!(error = %e, "no event thread");
            }
        }
        self.publish();
    }

    /// Follow the events of one supplicant until it ends or is replaced.
    fn follow(&self, name: &str, socket: u64) {
        let wanted = || {
            lock(&self.known)
                .get(name)
                .is_some_and(|k| k.socket == socket)
        };
        let Ok(events) = Ctrl::open(&self.paths.ctrl, name) else {
            return;
        };
        if let Err(e) = events.attach() {
            tracing::warn!(interface = name, error = %e, "no events");
            return;
        }
        while wanted() {
            match events.event(Instant::now() + EVENT_WAIT) {
                Ok(None) => {}
                Ok(Some(event)) if event.starts_with("CTRL-EVENT-TERMINATING") => {
                    self.gone(name, socket);
                    return;
                }
                Ok(Some(event)) if link::relevant(&event) => {
                    let end = Instant::now() + SETTLE;
                    while let Ok(Some(event)) = events.event(end) {
                        if event.starts_with("CTRL-EVENT-TERMINATING") {
                            self.gone(name, socket);
                            return;
                        }
                    }
                    self.refresh(name);
                }
                Ok(Some(_)) => {}
                Err(_) => {
                    self.refresh(name);
                    return;
                }
            }
        }
    }

    fn source(&self, name: &str) -> Result<Source> {
        // Read again: a change may have moved it.
        crate::config::source(&self.paths, name)
            .filter(|_| lock(&self.known).contains_key(name))
            .ok_or_else(|| Error::Invalid("unknown interface".into()))
    }

    /// A change on an interface, then its new state.
    fn change(
        self: &Arc<Self>,
        name: &str,
        f: impl FnOnce(&Paths, &str, &Source) -> Result<()>,
    ) -> Result<()> {
        let _one = lock(&self.changing);
        let source = self.source(name)?;
        let result = f(&self.paths, name, &source);
        if let Ok(source) = self.source(name) {
            if let Some(k) = lock(&self.known).get_mut(name) {
                k.source = source;
            }
        }
        self.refresh(name);
        result
    }

    /// Runs blocking work on a thread of its own.
    async fn run(
        self: &Arc<Self>,
        f: impl FnOnce(&Arc<Self>) -> Result<()> + Send + 'static,
    ) -> std::result::Result<(), NetError> {
        let (tx, rx) = zruntime::mpmc::bounded(std::num::NonZeroUsize::MIN);
        let core = Arc::clone(self);
        thread::Builder::new()
            .name("net-change".into())
            .spawn(move || {
                let _ = tx.try_send(f(&core));
            })
            .map_err(|e| NetError::Failed(e.to_string()))?;
        match rx.recv().await {
            Ok(r) => Ok(r?),
            Err(_) => Err(NetError::Failed("the change ended early".into())),
        }
    }

    async fn allow(&self, header: &Header<'_>, action: &str) -> std::result::Result<(), NetError> {
        if !self.polkit {
            return Ok(());
        }
        let denied = |m: &str| NetError::NotAuthorized(m.to_owned());
        let sender = header.sender().ok_or_else(|| denied("no sender"))?;
        let subject = (
            "system-bus-name",
            HashMap::from([("name", Variant::from(sender.as_str()))]),
        );
        let interactive = header
            .primary()
            .flags()
            .contains(zbus::message::Flags::ALLOW_INTERACTIVE_AUTH);
        let reply = self
            .conn
            .call_method(
                Some("org.freedesktop.PolicyKit1"),
                "/org/freedesktop/PolicyKit1/Authority",
                Some("org.freedesktop.PolicyKit1.Authority"),
                "CheckAuthorization",
                &(
                    subject,
                    action,
                    HashMap::<&str, &str>::new(),
                    u32::from(interactive),
                    "",
                ),
            )
            .await?;
        let (allowed, _, _): (bool, bool, HashMap<String, String>) = reply.body().deserialize()?;
        if allowed {
            Ok(())
        } else {
            Err(denied(action))
        }
    }
}

fn json(state: &State) -> String {
    serde_json::to_string(state).unwrap_or_else(|_| "{\"interfaces\":[]}".into())
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.pinkstaros.Net.Error")]
enum NetError {
    #[zbus(error)]
    ZBus(zbus::Error),
    NotAuthorized(String),
    WrongPassword(String),
    Certificate(String),
    Timeout(String),
    NotFound(String),
    Invalid(String),
    Failed(String),
}

impl From<Error> for NetError {
    fn from(e: Error) -> Self {
        let m = e.to_string();
        match e {
            Error::WrongPassword => Self::WrongPassword(m),
            Error::Certificate(_) => Self::Certificate(m),
            Error::Timeout => Self::Timeout(m),
            Error::NotFound => Self::NotFound(m),
            Error::Invalid(_) => Self::Invalid(m),
            Error::Failed(_) => Self::Failed(m),
        }
    }
}

fn security(name: &str) -> std::result::Result<Security, NetError> {
    serde_json::from_value(serde_json::Value::String(name.to_owned()))
        .map_err(|_| NetError::Invalid(format!("unknown security '{name}'")))
}

fn provision(paths: &Paths, manager: &str, network: &Network) -> Result<()> {
    let Some(login) = &network.enterprise else {
        return Err(Error::Invalid("the login is missing".into()));
    };
    let ssid = &network.ssid;
    let (file, text) = match manager {
        "iwd" => (
            format!("iwd/{}.8021x", enterprise::iwd_name(ssid)),
            login.iwd_profile(paths, ssid)?,
        ),
        "connman" => (
            format!("connman/pinkstar-{}.config", crate::parse::hex(ssid)),
            login.connman_profile(paths, ssid)?,
        ),
        _ => return Err(Error::Invalid("unknown network service".into())),
    };
    crate::config::replace(&paths.lib.join(file), text.as_bytes())
}

struct Net {
    core: Arc<Core>,
}

#[interface(name = "org.pinkstaros.Net1")]
impl Net {
    fn get_state(&self) -> String {
        json(&self.core.state())
    }

    async fn scan(
        &self,
        #[zbus(header)] header: Header<'_>,
        interface: String,
    ) -> std::result::Result<(), NetError> {
        self.core.allow(&header, CONTROL).await?;
        self.core
            .run(move |c| {
                c.source(&interface)?;
                link::scan(&c.paths, &interface)
            })
            .await
    }

    /// `options` has the `password`, or the login of an enterprise network
    /// (see [`Enterprise::from_options`]). Without them the saved ones are
    /// used, or the network is open.
    async fn connect(
        &self,
        #[zbus(header)] header: Header<'_>,
        interface: String,
        ssid: Vec<u8>,
        security_name: String,
        options: HashMap<String, String>,
    ) -> std::result::Result<(), NetError> {
        let security = security(&security_name)?;
        let login = security == Security::Enterprise && !options.is_empty();
        let network = Network {
            ssid,
            security,
            password: options
                .get("password")
                .filter(|p| !login && !p.is_empty())
                .cloned(),
            enterprise: login
                .then(|| Enterprise::from_options(&options))
                .transpose()?,
        };
        let known = lock(&self.core.known)
            .get(&interface)
            .is_some_and(|k| k.snapshot.saved.iter().any(|s| s.ssid == network.ssid));
        let action = if known && network.password.is_none() && network.enterprise.is_none() {
            CONTROL
        } else {
            MODIFY
        };
        self.core.allow(&header, action).await?;
        self.core
            .run(move |c| c.change(&interface, |p, n, s| link::connect(p, n, s, &network)))
            .await
    }

    /// Keep the login of an enterprise network for `iwd` or `connman`, which
    /// read them from files only root may write. They connect themselves.
    async fn provision(
        &self,
        #[zbus(header)] header: Header<'_>,
        manager: String,
        ssid: Vec<u8>,
        options: HashMap<String, String>,
    ) -> std::result::Result<(), NetError> {
        self.core.allow(&header, MODIFY).await?;
        self.core
            .run(move |c| {
                let network = Network {
                    ssid,
                    security: Security::Enterprise,
                    password: None,
                    enterprise: Some(Enterprise::from_options(&options)?),
                };
                network.check()?;
                provision(&c.paths, &manager, &network)
            })
            .await
    }

    /// The name servers as JSON, see [`crate::dns::Dns`], and whether they
    /// can be changed.
    async fn get_dns(&self) -> (String, bool) {
        let dns = dns::read(&self.core.paths);
        let text = serde_json::to_string(&dns).unwrap_or_default();
        (text, dns::available(&self.core.conn).await)
    }

    async fn set_dns(
        &self,
        #[zbus(header)] header: Header<'_>,
        dns: String,
    ) -> std::result::Result<(), NetError> {
        let dns = serde_json::from_str(&dns).map_err(|e| NetError::Invalid(e.to_string()))?;
        self.core.allow(&header, MODIFY).await?;
        Ok(dns::set(&self.core.conn, &self.core.paths, &dns).await?)
    }

    async fn disconnect(
        &self,
        #[zbus(header)] header: Header<'_>,
        interface: String,
    ) -> std::result::Result<(), NetError> {
        self.core.allow(&header, CONTROL).await?;
        self.core
            .run(move |c| c.change(&interface, |p, n, _| link::disconnect(p, n)))
            .await
    }

    async fn forget(
        &self,
        #[zbus(header)] header: Header<'_>,
        interface: String,
        ssid: Vec<u8>,
    ) -> std::result::Result<(), NetError> {
        self.core.allow(&header, MODIFY).await?;
        self.core
            .run(move |c| c.change(&interface, |p, n, s| link::forget(p, n, s, &ssid)))
            .await
    }
}

/// Serves the bus name and follows the control directory. Returns when there
/// has been no interface to take care of for a while.
pub fn run(conn: Connection, paths: Paths, polkit: bool) -> zbus::Result<()> {
    let core = Arc::new(Core {
        paths,
        conn: conn.clone(),
        polkit,
        known: Mutex::default(),
        sent: Mutex::default(),
        changing: Mutex::new(()),
    });
    core.rescan();
    zbus::block_on(async {
        conn.object_server()
            .at(PATH, Net { core: core.clone() })
            .await?;
        conn.request_name(BUS_NAME).await
    })?;
    tracing::info!("ready");
    loop {
        // Watch first, look then: nothing appears unseen in between.
        let watch = watch(&core.paths);
        core.rescan();
        let idle = lock(&core.known).is_empty();
        let changed = match watch {
            Ok(fd) => wait(&fd, idle.then_some(IDLE)),
            Err(e) => {
                tracing::warn!(error = %e, "control directory not watched");
                thread::sleep(IDLE);
                false
            }
        };
        if !changed && idle {
            core.rescan();
            if lock(&core.known).is_empty() {
                tracing::info!("no interface to take care of");
                return Ok(());
            }
        }
        // The socket appears before the supplicant has set itself up.
        thread::sleep(Duration::from_millis(300));
    }
}

/// Sockets coming and going; the directory itself may not exist yet.
fn watch(paths: &Paths) -> rustix::io::Result<rustix::fd::OwnedFd> {
    let fd = inotify::init(inotify::CreateFlags::CLOEXEC)?;
    let flags = inotify::WatchFlags::CREATE
        | inotify::WatchFlags::DELETE
        | inotify::WatchFlags::DELETE_SELF;
    if inotify::add_watch(&fd, &paths.ctrl, flags).is_err() {
        let parent = paths.ctrl.parent().unwrap_or(std::path::Path::new("/"));
        inotify::add_watch(&fd, parent, inotify::WatchFlags::CREATE)?;
    }
    Ok(fd)
}

/// True when something happened, false after `limit`.
fn wait(fd: &rustix::fd::OwnedFd, limit: Option<Duration>) -> bool {
    use rustix::event::{poll, PollFd, PollFlags, Timespec};
    let limit = limit.and_then(|l| Timespec::try_from(l).ok());
    let mut fds = [PollFd::new(fd, PollFlags::IN)];
    !matches!(poll(&mut fds, limit.as_ref()), Ok(0))
}
