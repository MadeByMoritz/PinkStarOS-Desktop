// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! BlueZ: adapters, devices, discovery, pairing with an agent for PIN and
//! confirmation dialogs, connect, disconnect, remove.

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};

use futures_util::StreamExt;
use zbus::{interface, Connection, OwnedObjectPath, Variant};

use crate::{
    dbus::{self, Activation, ObjectCache},
    event::lock,
    runtime::{Ctx, StateCell},
    ActionId, Availability, Error, Event,
};

const BLUEZ: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const BATTERY: &str = "org.bluez.Battery1";
const AGENT_MANAGER: &str = "org.bluez.AgentManager1";
const AGENT_PATH: &str = "/org/pinkstaros/bluetooth/agent";

/// A Bluetooth adapter.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Adapter {
    /// Object path.
    pub path: String,
    /// Address.
    pub address: String,
    /// Friendly name.
    pub name: String,
    /// Radio on.
    pub powered: bool,
    /// Discovery running.
    pub discovering: bool,
    /// Visible to other devices.
    pub discoverable: bool,
}

/// What a device is, derived from BlueZ's icon name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceKind {
    /// Headset, headphones, speakers.
    Audio,
    /// Keyboard.
    Keyboard,
    /// Mouse or touchpad.
    Mouse,
    /// Game controller.
    Gamepad,
    /// Phone.
    Phone,
    /// Computer.
    Computer,
    /// Anything else, with BlueZ's icon name (may be empty).
    Other(String),
}

impl DeviceKind {
    /// Maps the BlueZ `Icon` property.
    pub fn from_icon(icon: &str) -> Self {
        match icon {
            "audio-card" | "audio-headset" | "audio-headphones" | "audio-speakers"
            | "multimedia-player" => Self::Audio,
            "input-keyboard" => Self::Keyboard,
            "input-mouse" | "input-tablet" => Self::Mouse,
            "input-gaming" => Self::Gamepad,
            "phone" => Self::Phone,
            "computer" => Self::Computer,
            other => Self::Other(other.to_owned()),
        }
    }
}

/// A remote Bluetooth device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    /// Object path, used in actions.
    pub path: String,
    /// Path of its adapter.
    pub adapter: String,
    /// Address.
    pub address: String,
    /// Display name (alias, falls back to the address).
    pub name: String,
    /// Icon name from BlueZ (freedesktop naming).
    pub icon: String,
    /// Kind.
    pub kind: DeviceKind,
    /// Paired.
    pub paired: bool,
    /// Trusted.
    pub trusted: bool,
    /// Connected.
    pub connected: bool,
    /// Signal strength while discovering.
    pub rssi: Option<i16>,
    /// Battery level in percent, if the device reports it.
    pub battery: Option<u8>,
}

/// Snapshot of the bluetooth module.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BluetoothState {
    /// Available when BlueZ runs and an adapter exists.
    pub available: Availability,
    /// Adapters.
    pub adapters: Vec<Adapter>,
    /// Known and discovered devices, paired first, then by name.
    pub devices: Vec<Device>,
}

impl BluetoothState {
    /// Bluetooth is on if any adapter is powered.
    pub fn powered(&self) -> bool {
        self.adapters.iter().any(|a| a.powered)
    }
}

/// What the agent asks the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentRequestKind {
    /// Enter a PIN code (legacy pairing); answer with [`AgentReply::Pin`].
    PinCode,
    /// Enter a numeric passkey; answer with [`AgentReply::Passkey`].
    Passkey,
    /// Confirm that both sides show this passkey.
    Confirm(u32),
    /// Show this PIN so the user types it on the device; answer to close.
    DisplayPinCode(String),
    /// Show this passkey; `entered` digits were typed on the device so far.
    /// No answer needed.
    DisplayPasskey {
        /// The passkey.
        passkey: u32,
        /// Digits typed so far.
        entered: u16,
    },
    /// Allow pairing initiated by the device.
    Authorize,
    /// Allow the device to use a service (UUID).
    AuthorizeService(String),
}

/// A question of the pairing agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentRequest {
    /// Request id for [`Bluetooth::agent_reply`].
    pub id: u64,
    /// Device path.
    pub device: String,
    /// Device name at the time of the request.
    pub device_name: String,
    /// What to ask.
    pub kind: AgentRequestKind,
}

/// The user's answer to an [`AgentRequest`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentReply {
    /// PIN code.
    Pin(String),
    /// Passkey.
    Passkey(u32),
    /// Yes.
    Accept,
    /// No.
    Reject,
}

/// Events of the bluetooth module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BluetoothEvent {
    /// New snapshot.
    Changed(BluetoothState),
    /// The agent needs the user.
    AgentRequest(AgentRequest),
    /// BlueZ cancelled a request (timeout or the device gave up).
    AgentCancelled(u64),
}

/// Handle of the bluetooth module.
#[derive(Clone)]
pub struct Bluetooth {
    ctx: Ctx,
    state: Arc<StateCell<BluetoothState>>,
    agent: Arc<AgentShared>,
}

fn wrap(s: BluetoothState) -> Event {
    Event::Bluetooth(BluetoothEvent::Changed(s))
}

impl Bluetooth {
    pub(crate) fn start(ctx: &Ctx, enabled: bool) -> Self {
        let state = StateCell::new(BluetoothState::default(), ctx.events().clone(), wrap);
        let this = Self {
            ctx: ctx.clone(),
            state: state.clone(),
            agent: Arc::new(AgentShared {
                state: state.clone(),
                next: AtomicU64::new(1),
                pending: Mutex::new(HashMap::new()),
            }),
        };
        if let (true, Some(conn)) = (enabled, ctx.system()) {
            let down = state.clone();
            ctx.spawn(
                "bluez",
                dbus::supervise(
                    conn,
                    &[BLUEZ],
                    Activation::Never,
                    move || down.update(|s| *s = BluetoothState::default()),
                    move |conn, _, owner| watch(conn, owner, state.clone()),
                ),
            );
        }
        this
    }

    /// Current snapshot.
    pub fn state(&self) -> BluetoothState {
        self.state.get()
    }

    fn call(
        &self,
        name: &'static str,
        path: &str,
        iface: &'static str,
        method: &'static str,
    ) -> ActionId {
        let conn = self.ctx.system();
        let path = path.to_owned();
        self.ctx.action(name, async move {
            let conn = conn.ok_or(Error::Unavailable)?;
            dbus::call::<_, ()>(&conn, BLUEZ, &path, iface, method, &()).await?;
            Ok(())
        })
    }

    fn set(
        &self,
        name: &'static str,
        path: &str,
        iface: &'static str,
        prop: &'static str,
        value: bool,
    ) -> ActionId {
        let conn = self.ctx.system();
        let path = path.to_owned();
        self.ctx.action(name, async move {
            let conn = conn.ok_or(Error::Unavailable)?;
            dbus::set_property(&conn, BLUEZ, &path, iface, prop, Variant::from(value), true)
                .await?;
            Ok(())
        })
    }

    /// Switches an adapter's radio.
    pub fn set_powered(&self, adapter: &str, on: bool) -> ActionId {
        self.set("bt-powered", adapter, ADAPTER, "Powered", on)
    }

    /// Makes an adapter visible to other devices.
    pub fn set_discoverable(&self, adapter: &str, on: bool) -> ActionId {
        self.set("bt-discoverable", adapter, ADAPTER, "Discoverable", on)
    }

    /// Starts searching for devices. BlueZ stops automatically when this
    /// process disconnects.
    pub fn start_discovery(&self, adapter: &str) -> ActionId {
        self.call("bt-discovery-start", adapter, ADAPTER, "StartDiscovery")
    }

    /// Stops searching.
    pub fn stop_discovery(&self, adapter: &str) -> ActionId {
        self.call("bt-discovery-stop", adapter, ADAPTER, "StopDiscovery")
    }

    /// Pairs with a device; questions arrive through the agent (register it
    /// first with [`Bluetooth::register_agent`]).
    pub fn pair(&self, device: &str) -> ActionId {
        self.call("bt-pair", device, DEVICE, "Pair")
    }

    /// Pairs with a device, trusts it so it may come back on its own, and
    /// connects it. The action succeeds once the device is paired: some
    /// devices (phones) have nothing to connect to.
    pub fn pair_and_connect(&self, device: &str) -> ActionId {
        let conn = self.ctx.system();
        let path = device.to_owned();
        self.ctx.action("bt-pair-connect", async move {
            let conn = conn.ok_or(Error::Unavailable)?;
            dbus::call::<_, ()>(&conn, BLUEZ, &path, DEVICE, "Pair", &()).await?;
            let yes = Variant::from(true);
            dbus::set_property(&conn, BLUEZ, &path, DEVICE, "Trusted", yes, true).await?;
            if let Err(e) = dbus::call::<_, ()>(&conn, BLUEZ, &path, DEVICE, "Connect", &()).await {
                tracing::info!(error = %e, "paired device did not connect");
            }
            Ok(())
        })
    }

    /// Connects all profiles of a device.
    pub fn connect(&self, device: &str) -> ActionId {
        self.call("bt-connect", device, DEVICE, "Connect")
    }

    /// Disconnects a device.
    pub fn disconnect(&self, device: &str) -> ActionId {
        self.call("bt-disconnect", device, DEVICE, "Disconnect")
    }

    /// Marks a device as trusted so it may connect without asking.
    pub fn set_trusted(&self, device: &str, trusted: bool) -> ActionId {
        self.set("bt-trusted", device, DEVICE, "Trusted", trusted)
    }

    /// Forgets a device (unpairs and removes it).
    pub fn remove(&self, device: &str) -> ActionId {
        let conn = self.ctx.system();
        let found = self.state.with(|s| {
            s.devices
                .iter()
                .find(|d| d.path == device)
                .map(|d| (d.adapter.clone(), d.path.clone()))
        });
        self.ctx.action("bt-remove", async move {
            let conn = conn.ok_or(Error::Unavailable)?;
            let (adapter, path) = found.ok_or(Error::InvalidArgument("unknown device".into()))?;
            let path = OwnedObjectPath::try_from(path)
                .map_err(|e| Error::InvalidArgument(e.to_string()))?;
            dbus::call::<_, ()>(&conn, BLUEZ, &adapter, ADAPTER, "RemoveDevice", &path).await?;
            Ok(())
        })
    }

    /// Registers the pairing agent as the default agent. Only the shell
    /// that shows the dialogs should do this.
    pub fn register_agent(&self) -> ActionId {
        let conn = self.ctx.system();
        let agent = self.agent.clone();
        self.ctx.action("bt-register-agent", async move {
            let conn = conn.ok_or(Error::Unavailable)?;
            conn.object_server()
                .at(AGENT_PATH, PairingAgent { shared: agent })
                .await?;
            let path =
                OwnedObjectPath::try_from(AGENT_PATH).map_err(|e| Error::Failed(e.to_string()))?;
            dbus::call::<_, ()>(
                &conn,
                BLUEZ,
                "/org/bluez",
                AGENT_MANAGER,
                "RegisterAgent",
                &(path.clone(), "KeyboardDisplay"),
            )
            .await?;
            dbus::call::<_, ()>(
                &conn,
                BLUEZ,
                "/org/bluez",
                AGENT_MANAGER,
                "RequestDefaultAgent",
                &path,
            )
            .await?;
            Ok(())
        })
    }

    /// Answers an agent request.
    pub fn agent_reply(&self, id: u64, reply: AgentReply) {
        if let Some(tx) = lock(&self.agent.pending).remove(&id) {
            let _ = tx.try_send(reply);
        }
    }
}

/// Builds the snapshot from BlueZ's objects.
pub(crate) fn build_state(cache: &ObjectCache) -> BluetoothState {
    let adapters: Vec<Adapter> = cache
        .with_iface(ADAPTER)
        .map(|(path, a)| Adapter {
            path: path.to_owned(),
            address: a.string("Address"),
            name: a.str("Alias").unwrap_or_else(|| a.string("Name")),
            powered: a.bool("Powered"),
            discovering: a.bool("Discovering"),
            discoverable: a.bool("Discoverable"),
        })
        .collect();
    let mut devices: Vec<Device> = cache
        .with_iface(DEVICE)
        .map(|(path, d)| {
            let icon = d.string("Icon");
            let address = d.string("Address");
            Device {
                path: path.to_owned(),
                adapter: d.string("Adapter"),
                name: d
                    .str("Alias")
                    .or_else(|| d.str("Name"))
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| address.clone()),
                kind: DeviceKind::from_icon(&icon),
                icon,
                address,
                paired: d.bool("Paired"),
                trusted: d.bool("Trusted"),
                connected: d.bool("Connected"),
                rssi: d.i64("RSSI").and_then(|r| i16::try_from(r).ok()),
                battery: cache
                    .get(path, BATTERY)
                    .and_then(|b| b.i64("Percentage"))
                    .and_then(|p| u8::try_from(p).ok()),
            }
        })
        .collect();
    devices.sort_by(|a, b| {
        (b.connected, b.paired)
            .cmp(&(a.connected, a.paired))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    BluetoothState {
        available: if adapters.is_empty() {
            Availability::Unavailable
        } else {
            Availability::Available
        },
        adapters,
        devices,
    }
}

async fn watch(
    conn: Connection,
    owner: String,
    state: Arc<StateCell<BluetoothState>>,
) -> zbus::Result<()> {
    let mut signals = dbus::signals_from(&conn, &owner).await?;
    let mut cache = dbus::managed_objects(&conn, BLUEZ, "/").await?;
    state.update(|s| *s = build_state(&cache));
    while let Some(msg) = signals.next().await {
        if cache.apply_signal(&msg?) {
            state.update(|s| *s = build_state(&cache));
        }
    }
    Ok(())
}

struct AgentShared {
    state: Arc<StateCell<BluetoothState>>,
    next: AtomicU64,
    pending: Mutex<HashMap<u64, zruntime::mpmc::Sender<AgentReply>>>,
}

impl AgentShared {
    /// Sends the request to the client and waits for its answer. A dropped
    /// request (agent released) counts as rejection.
    async fn ask(&self, device: &OwnedObjectPath, kind: AgentRequestKind) -> AgentReply {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = zruntime::mpmc::bounded(std::num::NonZeroUsize::MIN);
        lock(&self.pending).insert(id, tx);
        let device_name = self.state.with(|s| {
            s.devices
                .iter()
                .find(|d| d.path == device.as_str())
                .map(|d| d.name.clone())
                .unwrap_or_default()
        });
        self.state
            .send(Event::Bluetooth(BluetoothEvent::AgentRequest(
                AgentRequest {
                    id,
                    device: device.as_str().to_owned(),
                    device_name,
                    kind,
                },
            )));
        let reply = rx.recv().await.unwrap_or(AgentReply::Reject);
        lock(&self.pending).remove(&id);
        reply
    }

    fn cancel_all(&self) {
        let pending: Vec<(u64, zruntime::mpmc::Sender<AgentReply>)> =
            lock(&self.pending).drain().collect();
        for (id, tx) in pending {
            let _ = tx.try_send(AgentReply::Reject);
            self.state
                .send(Event::Bluetooth(BluetoothEvent::AgentCancelled(id)));
        }
    }
}

/// Errors BlueZ understands from an agent.
#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.bluez.Error")]
enum AgentError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Rejected(String),
    Canceled(String),
}

fn rejected() -> AgentError {
    AgentError::Rejected("rejected by the user".into())
}

struct PairingAgent {
    shared: Arc<AgentShared>,
}

#[interface(name = "org.bluez.Agent1")]
impl PairingAgent {
    async fn release(&self) {
        self.shared.cancel_all();
    }

    async fn request_pin_code(&self, device: OwnedObjectPath) -> Result<String, AgentError> {
        match self.shared.ask(&device, AgentRequestKind::PinCode).await {
            AgentReply::Pin(pin) => Ok(pin),
            _ => Err(rejected()),
        }
    }

    async fn display_pin_code(
        &self,
        device: OwnedObjectPath,
        pincode: String,
    ) -> Result<(), AgentError> {
        match self
            .shared
            .ask(&device, AgentRequestKind::DisplayPinCode(pincode))
            .await
        {
            AgentReply::Reject => Err(rejected()),
            _ => Ok(()),
        }
    }

    async fn request_passkey(&self, device: OwnedObjectPath) -> Result<u32, AgentError> {
        match self.shared.ask(&device, AgentRequestKind::Passkey).await {
            AgentReply::Passkey(k) => Ok(k),
            _ => Err(rejected()),
        }
    }

    async fn display_passkey(&self, device: OwnedObjectPath, passkey: u32, entered: u16) {
        // Purely informative: BlueZ expects no answer, so the request is
        // shown without waiting.
        let id = self.shared.next.fetch_add(1, Ordering::Relaxed);
        self.shared
            .state
            .send(Event::Bluetooth(BluetoothEvent::AgentRequest(
                AgentRequest {
                    id,
                    device: device.as_str().to_owned(),
                    device_name: String::new(),
                    kind: AgentRequestKind::DisplayPasskey { passkey, entered },
                },
            )));
    }

    async fn request_confirmation(
        &self,
        device: OwnedObjectPath,
        passkey: u32,
    ) -> Result<(), AgentError> {
        match self
            .shared
            .ask(&device, AgentRequestKind::Confirm(passkey))
            .await
        {
            AgentReply::Accept => Ok(()),
            _ => Err(rejected()),
        }
    }

    async fn request_authorization(&self, device: OwnedObjectPath) -> Result<(), AgentError> {
        match self.shared.ask(&device, AgentRequestKind::Authorize).await {
            AgentReply::Accept => Ok(()),
            _ => Err(rejected()),
        }
    }

    async fn authorize_service(
        &self,
        device: OwnedObjectPath,
        uuid: String,
    ) -> Result<(), AgentError> {
        match self
            .shared
            .ask(&device, AgentRequestKind::AuthorizeService(uuid))
            .await
        {
            AgentReply::Accept => Ok(()),
            _ => Err(rejected()),
        }
    }

    async fn cancel(&self) {
        self.shared.cancel_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::OwnedVariant;

    fn ov(v: Variant<'static>) -> OwnedVariant {
        OwnedVariant::try_from(v).unwrap_or_else(|_| OwnedVariant::from(0u32))
    }

    #[test]
    fn builds_devices_with_battery() {
        let mut cache = ObjectCache::default();
        cache.add(
            "/org/bluez/hci0",
            HashMap::from([(
                ADAPTER.to_owned(),
                HashMap::from([
                    ("Address".to_owned(), ov(Variant::from("AA"))),
                    ("Alias".to_owned(), ov(Variant::from("laptop"))),
                    ("Powered".to_owned(), ov(Variant::from(true))),
                ]),
            )]),
        );
        cache.add(
            "/org/bluez/hci0/dev_1",
            HashMap::from([
                (
                    DEVICE.to_owned(),
                    HashMap::from([
                        ("Address".to_owned(), ov(Variant::from("11"))),
                        ("Adapter".to_owned(), ov(Variant::from("/org/bluez/hci0"))),
                        ("Icon".to_owned(), ov(Variant::from("audio-headset"))),
                        ("Paired".to_owned(), ov(Variant::from(true))),
                    ]),
                ),
                (
                    BATTERY.to_owned(),
                    HashMap::from([("Percentage".to_owned(), ov(Variant::from(77u8)))]),
                ),
            ]),
        );
        let s = build_state(&cache);
        assert_eq!(s.available, Availability::Available);
        assert!(s.powered());
        assert_eq!(s.devices.len(), 1);
        let d = &s.devices[0];
        assert_eq!(d.name, "11");
        assert_eq!(d.kind, DeviceKind::Audio);
        assert_eq!(d.battery, Some(77));
        assert!(d.paired);
    }

    #[test]
    fn no_adapter_is_unavailable() {
        assert_eq!(
            build_state(&ObjectCache::default()).available,
            Availability::Unavailable
        );
    }
}
