// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! ConnMan. It calls every network a service and manages all devices.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
    time::Duration,
};

use futures_util::StreamExt;
use zbus::{interface, Connection, OwnedObjectPath, OwnedVariant, Variant};

use super::{
    merge::{saved_wifi, wifi_device, Merger, Part, Service},
    netd, obj_path, AccessPoint, DeviceKind, DeviceState, Enterprise, IpConfig, Manager, Security,
};
use crate::{
    dbus::{self, Props},
    event::lock,
    Error, Result,
};

pub(super) const NAME: &str = "net.connman";
const MANAGER: &str = "net.connman.Manager";
const SERVICE: &str = "net.connman.Service";
const TECHNOLOGY: &str = "net.connman.Technology";
const WIFI: &str = "/net/connman/technology/wifi";
const AGENT_PATH: &str = "/org/pinkstaros/connman/agent";

type Entries = Vec<(OwnedObjectPath, HashMap<String, OwnedVariant>)>;

#[derive(Default)]
struct Mirror {
    /// In ConnMan's order.
    order: Vec<String>,
    services: BTreeMap<String, Props>,
}

impl Mirror {
    /// `ServicesChanged` and `GetServices`: all paths in order, with the
    /// properties that are new.
    fn set(&mut self, list: Entries) {
        self.order = list.iter().map(|(p, _)| p.as_str().to_owned()).collect();
        for (path, props) in list {
            self.services
                .entry(path.as_str().to_owned())
                .or_default()
                .merge(props, &[]);
        }
        let order = &self.order;
        self.services.retain(|p, _| order.contains(p));
    }

    fn part(&self, fallback: &str) -> Part {
        let mut out = Part::default();
        let mut wifi = Vec::new();
        let mut state = DeviceState::Disconnected;
        let mut details = None;
        let mut interface = fallback.to_owned();
        for path in &self.order {
            let Some(s) = self.services.get(path) else {
                continue;
            };
            let up = matches!(s.string("State").as_str(), "ready" | "online");
            let busy = matches!(s.string("State").as_str(), "association" | "configuration");
            let device = field(s, "Ethernet", "Interface");
            match s.string("Type").as_str() {
                "wifi" => {
                    if let Some(i) = device.filter(|i| !i.is_empty()) {
                        interface = i;
                    }
                    if up {
                        state = DeviceState::Activated;
                        details = ip4(s);
                    } else if busy && state != DeviceState::Activated {
                        state = DeviceState::Connecting;
                    }
                    let ap = access_point(path, s, up);
                    if ap.known {
                        out.saved.push(saved_wifi(
                            path.clone(),
                            &ap.ssid_bytes,
                            s.bool("AutoConnect"),
                        ));
                    }
                    wifi.push(ap);
                }
                "ethernet" => {
                    let Some(interface) = device else { continue };
                    let mut d = wifi_device(path.clone(), interface, Manager::ConnMan);
                    d.kind = DeviceKind::Ethernet;
                    d.state = if up {
                        DeviceState::Activated
                    } else if busy {
                        DeviceState::Connecting
                    } else {
                        DeviceState::Disconnected
                    };
                    d.ip4 = up.then(|| ip4(s)).flatten();
                    d.active_connection = up.then(|| path.clone());
                    out.devices.push(d);
                }
                _ => {}
            }
        }
        if !interface.is_empty() {
            let mut d = wifi_device(WIFI.to_owned(), interface, Manager::ConnMan);
            d.state = state;
            d.ip4 = details;
            d.access_points = wifi;
            out.devices.push(d);
        }
        out
    }
}

/// A key of a dictionary property.
fn field(s: &Props, property: &str, key: &str) -> Option<String> {
    let v = s.get(property)?;
    let found = dbus::v_dict(v).into_iter().find(|(k, _)| k == key);
    found.and_then(|(_, v)| dbus::v_str(v))
}

fn ip4(s: &Props) -> Option<IpConfig> {
    let address = field(s, "IPv4", "Address")?;
    let mask: std::net::Ipv4Addr = field(s, "IPv4", "Netmask")?.parse().ok()?;
    Some(IpConfig {
        addresses: vec![(address, u32::from(mask).count_ones())],
        gateway: field(s, "IPv4", "Gateway").filter(|g| !g.is_empty()),
        dns: s.strs("Nameservers"),
    })
}

fn access_point(path: &str, s: &Props, connected: bool) -> AccessPoint {
    let security = s.strs("Security");
    let has = |k: &str| security.iter().any(|s| s == k);
    // Hidden networks have no name; others tell it as text, and the path
    // holds the bytes: wifi_<mac>_<ssid>_managed_psk.
    let ssid = s.string("Name");
    let ssid_bytes = path
        .rsplit('/')
        .next()
        .and_then(|id| id.split('_').nth(2))
        .and_then(pinkstar_netd::parse::unhex)
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| ssid.as_bytes().to_vec());
    AccessPoint {
        path: path.to_owned(),
        ssid,
        ssid_bytes,
        strength: u8::try_from(s.u32("Strength")).unwrap_or(100).min(100),
        security: if has("ieee8021x") {
            Security::Enterprise
        } else if has("psk") {
            Security::WpaPersonal
        } else if has("wep") {
            Security::Wep
        } else {
            Security::Open
        },
        connected,
        known: s.bool("Favorite") || s.bool("Immutable"),
        ..AccessPoint::default()
    }
}

pub(super) async fn watch(
    conn: Connection,
    owner: String,
    merger: Merger,
    sysfs: std::path::PathBuf,
) -> zbus::Result<()> {
    let mut signals = dbus::signals_from(&conn, &owner).await?;
    let mut mirror = Mirror::default();
    mirror.set(dbus::call(&conn, NAME, "/", MANAGER, "GetServices", &()).await?);
    loop {
        let interface = super::kernel::wifi_interfaces(&sysfs)
            .into_iter()
            .next()
            .unwrap_or_default();
        merger.service(Service::ConnMan, Some(mirror.part(&interface)));
        let Some(msg) = signals.next().await else {
            return Ok(());
        };
        let msg = msg?;
        let Some((iface, member, path)) = dbus::signal_parts(&msg) else {
            continue;
        };
        match (iface.as_str(), member.as_str()) {
            (MANAGER, "ServicesChanged") => {
                if let Ok((changed, _)) =
                    msg.body().deserialize::<(Entries, Vec<OwnedObjectPath>)>()
                {
                    mirror.set(changed);
                }
            }
            (SERVICE, "PropertyChanged") => {
                if let (Some(s), Ok((key, value))) = (
                    mirror.services.get_mut(&path),
                    msg.body().deserialize::<(String, OwnedVariant)>(),
                ) {
                    s.merge(HashMap::from([(key, value)]), &[]);
                }
            }
            _ => {}
        }
    }
}

pub(super) async fn scan(conn: &Connection) -> Result<()> {
    dbus::call::<_, ()>(conn, NAME, WIFI, TECHNOLOGY, "Scan", &()).await?;
    Ok(())
}

pub(super) async fn disconnect(conn: &Connection, service: &str) -> Result<()> {
    dbus::call::<_, ()>(conn, NAME, service, SERVICE, "Disconnect", &()).await?;
    Ok(())
}

pub(super) async fn forget(conn: &Connection, service: &str) -> Result<()> {
    dbus::call::<_, ()>(conn, NAME, service, SERVICE, "Remove", &()).await?;
    Ok(())
}

pub(super) async fn set_powered(conn: &Connection, on: bool) -> Result<()> {
    dbus::call::<_, ()>(
        conn,
        NAME,
        WIFI,
        TECHNOLOGY,
        "SetProperty",
        &("Powered", Variant::from(on)),
    )
    .await?;
    Ok(())
}

pub(super) async fn connect(
    conn: &Connection,
    rt: &zruntime::SharedRuntime,
    ap: &AccessPoint,
    password: Option<&str>,
    login: Option<&Enterprise>,
) -> Result<()> {
    if ap.known && password.is_some() {
        // A stored password would win over the new one.
        forget(conn, &ap.path).await?;
    }
    if let Some(login) = login {
        netd::provision(conn, "connman", &ap.ssid_bytes, login).await?;
        // ConnMan watches its directory and takes a moment.
        rt.sleep(Duration::from_secs(1)).await;
    }
    let shared = Arc::new(Mutex::new(Asked {
        password: password.map(str::to_owned),
        error: None,
    }));
    let server = conn.object_server();
    let _ = server.remove::<Agent, _>(AGENT_PATH).await;
    server
        .at(
            AGENT_PATH,
            Agent {
                shared: shared.clone(),
            },
        )
        .await?;
    let path = obj_path(AGENT_PATH)?;
    dbus::call::<_, ()>(conn, NAME, "/", MANAGER, "RegisterAgent", &path).await?;
    let result =
        dbus::call_interactive::<_, ()>(conn, NAME, &ap.path, SERVICE, "Connect", &()).await;
    if let Err(e) = dbus::call::<_, ()>(conn, NAME, "/", MANAGER, "UnregisterAgent", &path).await {
        tracing::debug!(error = %e, "ConnMan agent not unregistered");
    }
    let _ = server.remove::<Agent, _>(AGENT_PATH).await;
    let error = lock(&shared).error.take();
    match (result, error.as_deref()) {
        (Ok(()), _) => Ok(()),
        (Err(_), Some("invalid-key" | "auth-failed" | "login-failed")) => Err(Error::WrongPassword),
        (Err(e), _) => Err(e.into()),
    }
}

/// What the agent may answer, and what ConnMan told it.
struct Asked {
    password: Option<String>,
    error: Option<String>,
}

struct Agent {
    shared: Arc<Mutex<Asked>>,
}

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "net.connman.Agent.Error")]
enum AgentError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Canceled(String),
}

#[interface(name = "net.connman.Agent")]
impl Agent {
    fn release(&self) {}

    fn report_error(&self, _service: OwnedObjectPath, error: String) {
        lock(&self.shared).error = Some(error);
    }

    fn request_browser(
        &self,
        _service: OwnedObjectPath,
        _url: String,
    ) -> std::result::Result<(), AgentError> {
        Err(AgentError::Canceled("no browser".into()))
    }

    fn request_input(
        &self,
        _service: OwnedObjectPath,
        fields: HashMap<String, OwnedVariant>,
    ) -> std::result::Result<HashMap<String, OwnedVariant>, AgentError> {
        let cancelled = || AgentError::Canceled("no password given".into());
        if !fields.contains_key("Passphrase") {
            return Err(cancelled());
        }
        // Once: a second question means the first answer was wrong.
        let password = lock(&self.shared).password.take().ok_or_else(cancelled)?;
        let value = OwnedVariant::try_from(Variant::from(password)).map_err(|_| cancelled())?;
        Ok(HashMap::from([("Passphrase".to_owned(), value)]))
    }

    fn cancel(&self) {
        lock(&self.shared).password = None;
    }
}
