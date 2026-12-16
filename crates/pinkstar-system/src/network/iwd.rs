// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! iwd, when it runs Wi-Fi on its own and not for NetworkManager.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use futures_util::StreamExt;
use zbus::{interface, Connection, OwnedObjectPath, Variant};

use super::{
    merge::{saved_wifi, wifi_device, Merger, Part, Service},
    netd, obj_path, AccessPoint, DeviceState, Enterprise, Manager, Security,
};
use crate::{
    dbus::{self, ObjectCache},
    event::lock,
    Error, Result,
};

pub(super) const NAME: &str = "net.connman.iwd";
const DEVICE: &str = "net.connman.iwd.Device";
const STATION: &str = "net.connman.iwd.Station";
const NETWORK: &str = "net.connman.iwd.Network";
const KNOWN: &str = "net.connman.iwd.KnownNetwork";
const AGENTS: &str = "net.connman.iwd.AgentManager";
const AGENTS_PATH: &str = "/net/connman/iwd";
const AGENT_PATH: &str = "/org/pinkstaros/iwd/agent";

fn security(kind: &str) -> Security {
    match kind {
        "open" => Security::Open,
        "wep" => Security::Wep,
        "8021x" => Security::Enterprise,
        // iwd does not tell WPA2 from WPA3.
        _ => Security::WpaPersonal,
    }
}

/// Networks of a station in iwd's order with their signal in percent.
type Signals = HashMap<String, Vec<(String, u8)>>;

fn part(cache: &ObjectCache, signals: &Signals) -> Part {
    let mut out = Part::default();
    for (path, d) in cache.with_iface(DEVICE) {
        let Some(station) = cache.get(path, STATION) else {
            continue;
        };
        let mut dev = wifi_device(path.to_owned(), d.string("Name"), Manager::Iwd);
        dev.hw_address = d.string("Address").to_uppercase();
        dev.state = match station.string("State").as_str() {
            "connected" | "roaming" => DeviceState::Activated,
            "connecting" => DeviceState::Connecting,
            "disconnecting" => DeviceState::Deactivating,
            _ => DeviceState::Disconnected,
        };
        dev.access_points = signals
            .get(path)
            .into_iter()
            .flatten()
            .filter_map(|(network, strength)| {
                let n = cache.get(network, NETWORK)?;
                let ssid = n.string("Name");
                Some(AccessPoint {
                    path: network.clone(),
                    ssid_bytes: ssid.as_bytes().to_vec(),
                    ssid,
                    strength: *strength,
                    security: security(&n.string("Type")),
                    connected: n.bool("Connected"),
                    known: n.path("KnownNetwork").is_some(),
                    ..AccessPoint::default()
                })
            })
            .collect();
        out.devices.push(dev);
    }
    for (path, k) in cache.with_iface(KNOWN) {
        out.saved.push(saved_wifi(
            path.to_owned(),
            k.string("Name").as_bytes(),
            k.bool("AutoConnect"),
        ));
    }
    out
}

/// `GetOrderedNetworks` gives the signal in hundredths of dBm.
async fn read_signals(conn: &Connection, cache: &ObjectCache, signals: &mut Signals) {
    signals.clear();
    for (path, _) in cache.with_iface(STATION) {
        let list = dbus::call::<_, Vec<(OwnedObjectPath, i16)>>(
            conn,
            NAME,
            path,
            STATION,
            "GetOrderedNetworks",
            &(),
        )
        .await;
        if let Ok(list) = list {
            let list = list
                .into_iter()
                .map(|(p, level)| {
                    let level = pinkstar_netd::parse::strength(i32::from(level) / 100);
                    (p.as_str().to_owned(), level)
                })
                .collect();
            signals.insert(path.to_owned(), list);
        }
    }
}

pub(super) async fn watch(conn: Connection, owner: String, merger: Merger) -> zbus::Result<()> {
    let mut messages = dbus::signals_from(&conn, &owner).await?;
    let mut cache = dbus::managed_objects(&conn, NAME, "/").await?;
    let mut signals = Signals::new();
    read_signals(&conn, &cache, &mut signals).await;
    merger.service(Service::Iwd, Some(part(&cache, &signals)));
    while let Some(msg) = messages.next().await {
        let msg = msg?;
        if !cache.apply_signal(&msg) {
            continue;
        }
        // The end of a scan and a new connection change the order.
        let station = cache
            .with_iface(STATION)
            .any(|(p, _)| dbus::signal_parts(&msg).is_some_and(|(_, _, path)| path == p));
        if station || signals.is_empty() {
            read_signals(&conn, &cache, &mut signals).await;
        }
        merger.service(Service::Iwd, Some(part(&cache, &signals)));
    }
    Ok(())
}

pub(super) async fn scan(conn: &Connection, device: &str) -> Result<()> {
    match dbus::call::<_, ()>(conn, NAME, device, STATION, "Scan", &()).await {
        // A scan that runs already does as well.
        Err(zbus::Error::MethodError(name, _, _))
            if matches!(
                name.as_str(),
                "net.connman.iwd.InProgress" | "net.connman.iwd.Busy"
            ) =>
        {
            Ok(())
        }
        r => Ok(r?),
    }
}

pub(super) async fn disconnect(conn: &Connection, device: &str) -> Result<()> {
    dbus::call::<_, ()>(conn, NAME, device, STATION, "Disconnect", &()).await?;
    Ok(())
}

pub(super) async fn forget(conn: &Connection, saved: &str) -> Result<()> {
    dbus::call::<_, ()>(conn, NAME, saved, KNOWN, "Forget", &()).await?;
    Ok(())
}

async fn known(conn: &Connection, network: &str) -> Result<Option<String>> {
    Ok(dbus::get_all(conn, NAME, network, NETWORK)
        .await?
        .path("KnownNetwork"))
}

pub(super) async fn connect(
    conn: &Connection,
    rt: &zruntime::SharedRuntime,
    ap: &AccessPoint,
    password: Option<&str>,
    login: Option<&Enterprise>,
) -> Result<()> {
    if password.is_some() || login.is_some() {
        // A stored password would win over the new one.
        if let Some(old) = known(conn, &ap.path).await? {
            forget(conn, &old).await?;
        }
    }
    if let Some(login) = login {
        netd::provision(conn, "iwd", &ap.ssid_bytes, login).await?;
        // iwd watches its directory and takes a moment.
        for _ in 0..30 {
            if known(conn, &ap.path).await?.is_some() {
                break;
            }
            rt.sleep(Duration::from_millis(100)).await;
        }
    }
    let agent = match password {
        Some(p) => Some(Agent::register(conn, p).await?),
        None => None,
    };
    let result =
        dbus::call_interactive::<_, ()>(conn, NAME, &ap.path, NETWORK, "Connect", &()).await;
    if let Some(agent) = agent {
        agent.unregister(conn).await;
    }
    let Err(error) = result else {
        return Ok(());
    };
    if password.is_none() && login.is_none() {
        return Err(error.into());
    }
    // iwd would go on trying with what was just refused, which locks
    // accounts.
    if let Some(new) = known(conn, &ap.path).await? {
        forget(conn, &new).await?;
    }
    match (&error, login) {
        // iwd has no word for a wrong password.
        (zbus::Error::MethodError(name, _, _), login)
            if name.as_str() == "net.connman.iwd.Failed" =>
        {
            Err(if login.is_some() {
                Error::LoginRefused
            } else {
                Error::WrongPassword
            })
        }
        _ => Err(error.into()),
    }
}

/// Answers iwd's question for the password of the network being connected.
struct Agent {
    password: Arc<Mutex<Option<String>>>,
}

impl Agent {
    async fn register(conn: &Connection, password: &str) -> Result<Self> {
        let this = Self {
            password: Arc::new(Mutex::new(Some(password.to_owned()))),
        };
        // One left over from a connection that was cut short goes first.
        let server = conn.object_server();
        let _ = server.remove::<Agent, _>(AGENT_PATH).await;
        server
            .at(
                AGENT_PATH,
                Agent {
                    password: this.password.clone(),
                },
            )
            .await?;
        let path = obj_path(AGENT_PATH)?;
        dbus::call::<_, ()>(conn, NAME, AGENTS_PATH, AGENTS, "RegisterAgent", &path).await?;
        Ok(this)
    }

    async fn unregister(self, conn: &Connection) {
        lock(&self.password).take();
        if let Ok(path) = obj_path(AGENT_PATH) {
            let done =
                dbus::call::<_, ()>(conn, NAME, AGENTS_PATH, AGENTS, "UnregisterAgent", &path);
            if let Err(e) = done.await {
                tracing::debug!(error = %e, "iwd agent not unregistered");
            }
        }
        let _ = conn.object_server().remove::<Agent, _>(AGENT_PATH).await;
    }
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "net.connman.iwd.Agent.Error")]
enum AgentError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Canceled(String),
}

#[interface(name = "net.connman.iwd.Agent")]
impl Agent {
    fn release(&self) {}

    fn request_passphrase(
        &self,
        _network: OwnedObjectPath,
    ) -> std::result::Result<String, AgentError> {
        lock(&self.password)
            .take()
            .ok_or_else(|| AgentError::Canceled("no password given".into()))
    }

    fn cancel(&self, _reason: String) {
        lock(&self.password).take();
    }
}

/// Switches the radio through the adapter, for systems without rfkill.
pub(super) async fn set_powered(conn: &Connection, on: bool) -> Result<()> {
    let cache = dbus::managed_objects(conn, NAME, "/").await?;
    for (path, _) in cache.with_iface("net.connman.iwd.Adapter") {
        dbus::set_property(
            conn,
            NAME,
            path,
            "net.connman.iwd.Adapter",
            "Powered",
            Variant::from(on),
            true,
        )
        .await?;
    }
    Ok(())
}
