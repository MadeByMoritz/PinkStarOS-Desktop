// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The network: overall state, devices, Wi-Fi, saved connections, VPN,
//! radio switches and a secret agent for the password dialog.
//!
//! NetworkManager is the main source. Wi-Fi it does not manage comes from
//! the service that does: iwd, ConnMan, or `pinkstar-netd` for a
//! wpa_supplicant started by ifupdown, systemd-networkd or dhcpcd. Every
//! device names its [`Manager`], and actions go there.
//!
//! The whole NetworkManager object tree is mirrored from ObjectManager and
//! PropertiesChanged signals; one match rule covers it. Saved connections are
//! read with `GetSettings` because their content is not exposed as
//! properties.

mod connman;
mod iwd;
mod kernel;
mod merge;
mod netd;

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};

use futures_util::StreamExt;
use zbus::{interface, Connection, OwnedObjectPath, OwnedVariant, Variant};

use merge::{Merger, Service};

use crate::{
    dbus::{self, Activation, ObjectCache, Props},
    event::lock,
    runtime::{Ctx, StateCell},
    ActionId, Availability, Error, Event,
};

const NM: &str = "org.freedesktop.NetworkManager";
const NM_PATH: &str = "/org/freedesktop/NetworkManager";
const OM_PATH: &str = "/org/freedesktop";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
const WIRED: &str = "org.freedesktop.NetworkManager.Device.Wired";
const WIRELESS: &str = "org.freedesktop.NetworkManager.Device.Wireless";
const AP: &str = "org.freedesktop.NetworkManager.AccessPoint";
const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
const VPN: &str = "org.freedesktop.NetworkManager.VPN.Connection";
const IP4: &str = "org.freedesktop.NetworkManager.IP4Config";
const IP6: &str = "org.freedesktop.NetworkManager.IP6Config";
const SETTINGS: &str = "org.freedesktop.NetworkManager.Settings";
const SETTINGS_PATH: &str = "/org/freedesktop/NetworkManager/Settings";
const SETTINGS_CONN: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const AGENT_MANAGER: &str = "org.freedesktop.NetworkManager.AgentManager";
const AGENT_MANAGER_PATH: &str = "/org/freedesktop/NetworkManager/AgentManager";
/// Fixed by NetworkManager: agents must live at this path.
const AGENT_PATH: &str = "/org/freedesktop/NetworkManager/SecretAgent";

/// Overall NetworkManager state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NmState {
    /// Unknown.
    #[default]
    Unknown,
    /// Networking is disabled or the system sleeps.
    Asleep,
    /// No active connection.
    Disconnected,
    /// Connections are being torn down.
    Disconnecting,
    /// A connection is being set up.
    Connecting,
    /// Connected without a route to anywhere.
    ConnectedLocal,
    /// Connected to the site, no internet.
    ConnectedSite,
    /// Connected to the internet.
    ConnectedGlobal,
}

impl NmState {
    fn from_nm(n: u32) -> Self {
        match n {
            10 => Self::Asleep,
            20 => Self::Disconnected,
            30 => Self::Disconnecting,
            40 => Self::Connecting,
            50 => Self::ConnectedLocal,
            60 => Self::ConnectedSite,
            70 => Self::ConnectedGlobal,
            _ => Self::Unknown,
        }
    }
}

/// Result of NetworkManager's connectivity check.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Connectivity {
    /// Not checked (or checking is off).
    #[default]
    Unknown,
    /// No network.
    None,
    /// Behind a captive portal.
    Portal,
    /// Network without internet.
    Limited,
    /// Internet works.
    Full,
}

impl Connectivity {
    fn from_nm(n: u32) -> Self {
        match n {
            1 => Self::None,
            2 => Self::Portal,
            3 => Self::Limited,
            4 => Self::Full,
            _ => Self::Unknown,
        }
    }
}

/// Kind of network device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceKind {
    /// Wired Ethernet.
    Ethernet,
    /// Wi-Fi.
    Wifi,
    /// Bluetooth network access.
    Bluetooth,
    /// Mobile broadband.
    Modem,
    /// Bridge.
    Bridge,
    /// Loopback.
    Loopback,
    /// WireGuard.
    WireGuard,
    /// TUN/TAP.
    Tun,
    /// Anything else, with NetworkManager's type number.
    Other(u32),
}

impl DeviceKind {
    fn from_nm(n: u32) -> Self {
        match n {
            1 => Self::Ethernet,
            2 => Self::Wifi,
            5 => Self::Bluetooth,
            8 => Self::Modem,
            13 => Self::Bridge,
            16 => Self::Tun,
            29 => Self::WireGuard,
            32 => Self::Loopback,
            other => Self::Other(other),
        }
    }
}

/// The service that takes care of a device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Manager {
    /// None this module can talk to.
    #[default]
    None,
    /// NetworkManager.
    NetworkManager,
    /// wpa_supplicant without NetworkManager, through `pinkstar-netd`.
    Supplicant {
        /// Networks chosen here are kept for the next start.
        saves: bool,
    },
    /// iwd on its own.
    Iwd,
    /// ConnMan.
    ConnMan,
}

/// State of a device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DeviceState {
    /// Unknown.
    #[default]
    Unknown,
    /// Not managed by NetworkManager.
    Unmanaged,
    /// Managed but not usable (cable out, radio off).
    Unavailable,
    /// Usable, not connected.
    Disconnected,
    /// Connecting (prepare, config, IP setup, checks).
    Connecting,
    /// Waiting for secrets.
    NeedAuth,
    /// Connected.
    Activated,
    /// Disconnecting.
    Deactivating,
    /// The last attempt failed.
    Failed,
}

impl DeviceState {
    fn from_nm(n: u32) -> Self {
        match n {
            10 => Self::Unmanaged,
            20 => Self::Unavailable,
            30 => Self::Disconnected,
            40 | 50 | 70 | 80 | 90 => Self::Connecting,
            60 => Self::NeedAuth,
            100 => Self::Activated,
            110 => Self::Deactivating,
            120 => Self::Failed,
            _ => Self::Unknown,
        }
    }
}

/// Security of a Wi-Fi network as far as the user cares.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Security {
    /// No encryption.
    #[default]
    Open,
    /// Opportunistic encryption without password (OWE).
    Owe,
    /// WEP.
    Wep,
    /// WPA/WPA2 with password.
    WpaPersonal,
    /// WPA3 with password (SAE).
    Wpa3Personal,
    /// 802.1X (user name and password or certificates).
    Enterprise,
}

impl Security {
    /// Derives the security from the AP flags (NM_802_11_AP_FLAGS and
    /// NM_802_11_AP_SEC bits).
    pub fn from_flags(flags: u32, wpa: u32, rsn: u32) -> Self {
        let sec = wpa | rsn;
        if sec & 0x2200 != 0 {
            Self::Enterprise
        } else if sec & 0x400 != 0 {
            Self::Wpa3Personal
        } else if sec & 0x100 != 0 {
            Self::WpaPersonal
        } else if sec & 0x1800 != 0 {
            Self::Owe
        } else if flags & 0x1 != 0 {
            Self::Wep
        } else {
            Self::Open
        }
    }

    /// True if connecting needs a secret from the user.
    pub fn needs_password(self) -> bool {
        matches!(
            self,
            Self::Wep | Self::WpaPersonal | Self::Wpa3Personal | Self::Enterprise
        )
    }
}

/// A Wi-Fi access point seen by a device.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AccessPoint {
    /// Object path, used to address the AP in actions.
    pub path: String,
    /// SSID as text (lossy UTF-8).
    pub ssid: String,
    /// Raw SSID bytes.
    pub ssid_bytes: Vec<u8>,
    /// Signal strength in percent.
    pub strength: u8,
    /// Security.
    pub security: Security,
    /// Frequency in MHz.
    pub frequency: u32,
    /// BSSID.
    pub bssid: String,
    /// This AP is the device's active one.
    pub connected: bool,
    /// A saved connection exists for its SSID.
    pub known: bool,
}

/// Addresses of one IP family.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IpConfig {
    /// Addresses with prefix length.
    pub addresses: Vec<(String, u32)>,
    /// Default gateway.
    pub gateway: Option<String>,
    /// DNS servers.
    pub dns: Vec<String>,
}

/// How the login of an enterprise network is carried.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Eap {
    /// PEAP, the most common one.
    #[default]
    Peap,
    /// Tunneled TLS.
    Ttls,
    /// EAP-PWD, without certificates.
    Pwd,
    /// A certificate of the user instead of a password.
    Tls,
}

/// The login inside the tunnel of PEAP and TTLS.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InnerAuth {
    /// MS-CHAPv2.
    #[default]
    MsChapV2,
    /// Plain password, TTLS only.
    Pap,
    /// Generic Token Card.
    Gtc,
    /// MD5 challenge.
    Md5,
}

/// The certificate authority the login server has to come from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum CaCertificate {
    /// Not checked: anyone who sets up a network of the same name gets the
    /// password.
    #[default]
    Unchecked,
    /// One the system trusts; needs [`Enterprise::domain`].
    System,
    /// The one of the school or company, in PEM format (see
    /// [`crate::certificate`]).
    Pem(String),
}

/// The login for an enterprise (802.1X) network.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Enterprise {
    /// Method.
    pub eap: Eap,
    /// Login inside the tunnel.
    pub inner: InnerAuth,
    /// User name, often an e-mail address.
    pub identity: String,
    /// Name shown outside the tunnel; empty for none.
    pub anonymous_identity: String,
    /// Password, or the one of `key` with [`Eap::Tls`].
    pub password: String,
    /// Trusted authority.
    pub ca: CaCertificate,
    /// End of the server name, such as `musterschule.schule.paedml`.
    pub domain: String,
    /// PKCS#12 file with the user's certificate and key for [`Eap::Tls`].
    pub key: Option<Vec<u8>>,
}

impl std::fmt::Debug for Enterprise {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // No password or key in logs.
        f.debug_struct("Enterprise")
            .field("eap", &self.eap)
            .field("inner", &self.inner)
            .finish_non_exhaustive()
    }
}

impl Enterprise {
    /// The options `pinkstar-netd` takes.
    fn options(&self) -> HashMap<String, String> {
        let mut out = HashMap::from([
            (
                "eap".to_owned(),
                match self.eap {
                    Eap::Peap => "peap",
                    Eap::Ttls => "ttls",
                    Eap::Pwd => "pwd",
                    Eap::Tls => "tls",
                }
                .to_owned(),
            ),
            ("phase2".to_owned(), self.inner.name().to_owned()),
            ("identity".to_owned(), self.identity.clone()),
            ("anonymous".to_owned(), self.anonymous_identity.clone()),
            ("password".to_owned(), self.password.clone()),
            ("domain".to_owned(), self.domain.clone()),
            (
                "ca".to_owned(),
                match &self.ca {
                    CaCertificate::Unchecked => String::new(),
                    CaCertificate::System => "system".to_owned(),
                    CaCertificate::Pem(p) => p.clone(),
                },
            ),
        ]);
        if let Some(key) = &self.key {
            out.insert("key".to_owned(), pinkstar_netd::parse::hex(key));
        }
        out
    }

    /// The `802-1x` setting of NetworkManager.
    fn nm_setting(&self) -> HashMap<String, Variant<'static>> {
        let mut out: HashMap<String, Variant<'static>> = HashMap::new();
        let mut set = |k: &str, v: Variant<'static>| {
            out.insert(k.to_owned(), v);
        };
        let eap = match self.eap {
            Eap::Peap => "peap",
            Eap::Ttls => "ttls",
            Eap::Pwd => "pwd",
            Eap::Tls => "tls",
        };
        set("eap", Variant::from(vec![eap.to_owned()]));
        set("identity", Variant::from(self.identity.clone()));
        if !self.anonymous_identity.is_empty() {
            let name = self.anonymous_identity.clone();
            set("anonymous-identity", Variant::from(name));
        }
        match (&self.key, self.eap) {
            (Some(key), Eap::Tls) => {
                // A PKCS#12 file serves as both.
                set("client-cert", Variant::from(key.clone()));
                set("private-key", Variant::from(key.clone()));
                set("private-key-password", Variant::from(self.password.clone()));
            }
            _ => set("password", Variant::from(self.password.clone())),
        }
        if matches!(self.eap, Eap::Peap | Eap::Ttls) {
            set("phase2-auth", Variant::from(self.inner.name().to_owned()));
        }
        if self.eap != Eap::Pwd {
            match &self.ca {
                CaCertificate::Unchecked => {}
                CaCertificate::System => set("system-ca-certs", Variant::from(true)),
                CaCertificate::Pem(p) => {
                    set("ca-cert", Variant::from(p.clone().into_bytes()));
                }
            }
            if !self.domain.is_empty() {
                set("domain-suffix-match", Variant::from(self.domain.clone()));
            }
        }
        out
    }
}

impl InnerAuth {
    fn name(self) -> &'static str {
        match self {
            Self::MsChapV2 => "mschapv2",
            Self::Pap => "pap",
            Self::Gtc => "gtc",
            Self::Md5 => "md5",
        }
    }
}

/// A network device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    /// Object path, used to address the device in actions.
    pub path: String,
    /// Interface name.
    pub interface: String,
    /// Kind.
    pub kind: DeviceKind,
    /// State.
    pub state: DeviceState,
    /// Its networks can be chosen here.
    pub managed: bool,
    /// Who takes care of it.
    pub manager: Manager,
    /// Hardware address.
    pub hw_address: String,
    /// Link speed in Mbit/s (wired) or bit rate in Mbit/s (Wi-Fi).
    pub speed: u32,
    /// Path of the active connection on it.
    pub active_connection: Option<String>,
    /// IPv4 details while connected.
    pub ip4: Option<IpConfig>,
    /// IPv6 details while connected.
    pub ip6: Option<IpConfig>,
    /// Access points (Wi-Fi only), strongest first.
    pub access_points: Vec<AccessPoint>,
    /// Time of the last scan in CLOCK_BOOTTIME milliseconds, -1 if never.
    pub last_scan: i64,
}

/// State of an active connection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ActiveState {
    /// Unknown.
    #[default]
    Unknown,
    /// Being activated.
    Activating,
    /// Up.
    Activated,
    /// Going down.
    Deactivating,
    /// Down.
    Deactivated,
}

impl ActiveState {
    fn from_nm(n: u32) -> Self {
        match n {
            1 => Self::Activating,
            2 => Self::Activated,
            3 => Self::Deactivating,
            4 => Self::Deactivated,
            _ => Self::Unknown,
        }
    }
}

/// A connection that is up or coming up.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActiveConnection {
    /// Object path, used to deactivate it.
    pub path: String,
    /// Path of the saved connection it was made from.
    pub connection: String,
    /// Name.
    pub id: String,
    /// UUID.
    pub uuid: String,
    /// NetworkManager type, e.g. `802-11-wireless`, `vpn`, `wireguard`.
    pub kind: String,
    /// State.
    pub state: ActiveState,
    /// It is a VPN.
    pub vpn: bool,
    /// It owns the IPv4 default route.
    pub default4: bool,
    /// It owns the IPv6 default route.
    pub default6: bool,
    /// Paths of the devices it runs on.
    pub devices: Vec<String>,
}

/// A saved connection profile.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedConnection {
    /// Object path, used to activate or delete it.
    pub path: String,
    /// Name.
    pub id: String,
    /// UUID.
    pub uuid: String,
    /// NetworkManager type.
    pub kind: String,
    /// SSID for Wi-Fi profiles.
    pub ssid: Option<Vec<u8>>,
    /// Connects automatically.
    pub autoconnect: bool,
    /// Last successful activation in seconds since the epoch, 0 if never.
    pub timestamp: u64,
}

/// One Wi-Fi network as a menu shows it: the strongest AP per SSID.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiNetwork {
    /// Device path.
    pub device: String,
    /// The strongest AP of this SSID.
    pub access_point: AccessPoint,
}

/// Snapshot of the network module.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetworkState {
    /// Whether anything is known about the network.
    pub available: Availability,
    /// Overall state.
    pub state: NmState,
    /// Connectivity check result.
    pub connectivity: Connectivity,
    /// Networking switch.
    pub networking_enabled: bool,
    /// Wi-Fi radio switch.
    pub wireless_enabled: bool,
    /// Wi-Fi hardware switch.
    pub wireless_hardware_enabled: bool,
    /// Mobile broadband radio switch.
    pub wwan_enabled: bool,
    /// Path of the primary active connection.
    pub primary_connection: Option<String>,
    /// All active connections.
    pub active_connections: Vec<ActiveConnection>,
    /// All devices except loopback.
    pub devices: Vec<Device>,
    /// Saved connection profiles.
    pub saved_connections: Vec<SavedConnection>,
}

impl NetworkState {
    /// The primary connection with its details.
    pub fn primary(&self) -> Option<&ActiveConnection> {
        let path = self.primary_connection.as_ref()?;
        self.active_connections.iter().find(|c| &c.path == path)
    }

    /// Active VPN connections.
    pub fn vpns(&self) -> impl Iterator<Item = &ActiveConnection> {
        self.active_connections
            .iter()
            .filter(|c| c.vpn || c.kind == "wireguard")
    }

    /// Airplane mode as a switch shows it: all radios off.
    pub fn airplane_mode(&self) -> bool {
        !self.wireless_enabled && !self.wwan_enabled
    }

    /// Wi-Fi networks of all devices, one entry per device and SSID (the
    /// strongest AP), connected first, then by strength.
    pub fn wifi_networks(&self) -> Vec<WifiNetwork> {
        let mut out: Vec<WifiNetwork> = Vec::new();
        for dev in self.devices.iter().filter(|d| d.kind == DeviceKind::Wifi) {
            let mut best: BTreeMap<&[u8], &AccessPoint> = BTreeMap::new();
            for ap in dev
                .access_points
                .iter()
                .filter(|a| !a.ssid_bytes.is_empty())
            {
                let slot = best.entry(&ap.ssid_bytes).or_insert(ap);
                if (ap.connected, ap.strength) > (slot.connected, slot.strength) {
                    *slot = ap;
                }
            }
            out.extend(best.into_values().map(|ap| WifiNetwork {
                device: dev.path.clone(),
                access_point: ap.clone(),
            }));
        }
        out.sort_by(|a, b| {
            (b.access_point.connected, b.access_point.strength)
                .cmp(&(a.access_point.connected, a.access_point.strength))
                .then_with(|| a.access_point.ssid.cmp(&b.access_point.ssid))
        });
        out
    }
}

/// A request of NetworkManager for secrets, to be answered with
/// [`Network::provide_secrets`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecretRequest {
    /// Request id.
    pub id: u64,
    /// Path of the saved connection.
    pub connection_path: String,
    /// Name of the connection.
    pub connection_id: String,
    /// Type of the connection.
    pub connection_type: String,
    /// SSID for Wi-Fi.
    pub ssid: Option<String>,
    /// Setting that needs secrets, e.g. `802-11-wireless-security`.
    pub setting_name: String,
    /// Keys NetworkManager hints at.
    pub hints: Vec<String>,
    /// Keys the dialog should ask for (derived from the setting).
    pub wanted: Vec<String>,
    /// The previous secret was wrong (NM asked for new secrets).
    pub retry: bool,
}

/// Events of the network module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetworkEvent {
    /// New snapshot.
    Changed(NetworkState),
    /// NetworkManager needs secrets; show the password dialog.
    SecretsRequested(SecretRequest),
    /// NetworkManager no longer needs the secrets of this request.
    SecretsCancelled(u64),
}

/// Handle of the network module.
#[derive(Clone)]
pub struct Network {
    ctx: Ctx,
    state: Arc<StateCell<NetworkState>>,
    agent: Arc<AgentShared>,
    sysfs: PathBuf,
}

fn wrap(s: NetworkState) -> Event {
    Event::Network(NetworkEvent::Changed(s))
}

pub(crate) type SettingsMap = HashMap<String, HashMap<String, OwnedVariant>>;

impl Network {
    pub(crate) fn start(ctx: &Ctx, enabled: bool, sysfs: &Path) -> Self {
        let state = StateCell::new(NetworkState::default(), ctx.events().clone(), wrap);
        let this = Self {
            ctx: ctx.clone(),
            state: state.clone(),
            agent: Arc::new(AgentShared {
                state: state.clone(),
                next: AtomicU64::new(1),
                pending: Mutex::new(HashMap::new()),
            }),
            sysfs: sysfs.to_owned(),
        };
        let merger = Merger::new(state);
        if let (true, Some(conn)) = (enabled, ctx.system()) {
            this.start_others(&conn, &merger);
            let (down, up) = (merger.clone(), merger);
            ctx.spawn(
                "networkmanager",
                dbus::supervise(
                    conn,
                    &[NM],
                    Activation::Never,
                    move || down.network_manager(None),
                    move |conn, _, owner| watch(conn, owner, up.clone()),
                ),
            );
        }
        this
    }

    /// Everything besides NetworkManager.
    fn start_others(&self, conn: &Connection, merger: &Merger) {
        let ctx = &self.ctx;
        for (name, service) in [
            (iwd::NAME, Service::Iwd),
            (connman::NAME, Service::ConnMan),
            (netd::NAME, Service::Netd),
        ] {
            let (down, up) = (merger.clone(), merger.clone());
            let sysfs = self.sysfs.clone();
            // The names outlive the task.
            let names: &'static [&'static str] = match service {
                Service::Iwd => &[iwd::NAME],
                Service::ConnMan => &[connman::NAME],
                Service::Netd => &[netd::NAME],
            };
            ctx.spawn(
                name,
                dbus::supervise(
                    conn.clone(),
                    names,
                    Activation::Never,
                    move || down.service(service, None),
                    move |conn, _, owner| {
                        let (merger, sysfs) = (up.clone(), sysfs.clone());
                        async move {
                            match service {
                                Service::Iwd => iwd::watch(conn, owner, merger).await,
                                Service::ConnMan => {
                                    connman::watch(conn, owner, merger, sysfs).await
                                }
                                Service::Netd => netd::watch(conn, owner, merger).await,
                            }
                        }
                    },
                ),
            );
        }
        let (kernel, sysfs, rt) = (merger.clone(), self.sysfs.clone(), ctx.rt().clone());
        ctx.spawn("net-kernel", async move {
            if let Err(e) = kernel::watch(kernel, sysfs, rt).await {
                tracing::info!(error = %e, "network devices not watched");
            }
        });
        ctx.spawn(
            "netd-start",
            start_netd(
                conn.clone(),
                merger.clone(),
                self.sysfs.clone(),
                ctx.rt().clone(),
            ),
        );
    }

    /// The device of an action and who takes care of it.
    fn manager_of(&self, device: &str) -> Manager {
        self.state.with(|s| {
            s.devices
                .iter()
                .find(|d| d.path == device)
                .map(|d| d.manager)
                .unwrap_or_default()
        })
    }

    /// Current snapshot.
    pub fn state(&self) -> NetworkState {
        self.state.get()
    }

    fn act<F, Fut>(&self, name: &'static str, f: F) -> ActionId
    where
        F: FnOnce(Connection) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = crate::Result<()>> + Send,
    {
        let conn = self.ctx.system();
        self.ctx.action(
            name,
            async move { f(conn.ok_or(Error::Unavailable)?).await },
        )
    }

    fn set_manager_prop(&self, name: &'static str, prop: &'static str, value: bool) -> ActionId {
        self.act(name, move |conn| async move {
            dbus::set_property(&conn, NM, NM_PATH, NM, prop, Variant::from(value), true).await?;
            Ok(())
        })
    }

    /// Switches the Wi-Fi radio.
    pub fn set_wireless_enabled(&self, on: bool) -> ActionId {
        self.act("wifi-enabled", move |conn| async move {
            radios(&conn, true, false, on).await
        })
    }

    /// Switches the mobile broadband radio.
    pub fn set_wwan_enabled(&self, on: bool) -> ActionId {
        self.set_manager_prop("wwan-enabled", "WwanEnabled", on)
    }

    /// Airplane mode: switches all radios NetworkManager controls (it
    /// drives rfkill for them).
    pub fn set_airplane_mode(&self, on: bool) -> ActionId {
        self.act("airplane-mode", move |conn| async move {
            radios(&conn, true, true, !on).await
        })
    }

    /// Switches networking as a whole.
    pub fn set_networking_enabled(&self, on: bool) -> ActionId {
        self.act("networking-enabled", move |conn| async move {
            dbus::call_interactive::<_, ()>(&conn, NM, NM_PATH, NM, "Enable", &on).await?;
            Ok(())
        })
    }

    /// Asks a Wi-Fi device to scan.
    pub fn request_scan(&self, device: &str) -> ActionId {
        let manager = self.manager_of(device);
        let device = device.to_owned();
        self.act("wifi-scan", move |conn| async move {
            match manager {
                Manager::Supplicant { .. } => return netd::scan(&conn, &device).await,
                Manager::Iwd => return iwd::scan(&conn, &device).await,
                Manager::ConnMan => return connman::scan(&conn).await,
                Manager::None => return Err(Error::Unavailable),
                Manager::NetworkManager => {}
            }
            let options: HashMap<String, OwnedVariant> = HashMap::new();
            dbus::call::<_, ()>(&conn, NM, &device, WIRELESS, "RequestScan", &options).await?;
            Ok(())
        })
    }

    /// Connects a Wi-Fi device to an access point. With a known profile
    /// and no password the profile is used; otherwise a new profile is
    /// created with the given password. Without a password for a secured
    /// network NetworkManager asks the registered secret agent.
    pub fn connect_wifi(
        &self,
        device: &str,
        access_point: &str,
        password: Option<String>,
    ) -> ActionId {
        self.connect_to(device, access_point, password, None)
    }

    /// Connects to an enterprise (802.1X) network with this login, which
    /// replaces a saved one.
    pub fn connect_enterprise(
        &self,
        device: &str,
        access_point: &str,
        login: Enterprise,
    ) -> ActionId {
        self.connect_to(device, access_point, None, Some(login))
    }

    fn connect_to(
        &self,
        device: &str,
        access_point: &str,
        password: Option<String>,
        login: Option<Enterprise>,
    ) -> ActionId {
        let manager = self.manager_of(device);
        let rt = self.ctx.rt().clone();
        let (device, ap_path) = (device.to_owned(), access_point.to_owned());
        let snapshot = self.state.get();
        self.act("wifi-connect", move |conn| async move {
            let ap = snapshot
                .devices
                .iter()
                .filter(|d| d.path == device)
                .flat_map(|d| d.access_points.iter())
                .find(|a| a.path == ap_path)
                .cloned()
                .ok_or_else(|| Error::InvalidArgument(ap_path.clone()))?;
            let (pw, login) = (password.as_deref(), login.as_ref());
            match manager {
                Manager::Supplicant { .. } => return netd::connect(&conn, &ap, pw, login).await,
                Manager::Iwd => return iwd::connect(&conn, &rt, &ap, pw, login).await,
                Manager::ConnMan => return connman::connect(&conn, &rt, &ap, pw, login).await,
                Manager::None => return Err(Error::Unavailable),
                Manager::NetworkManager => {}
            }
            let known = snapshot
                .saved_connections
                .iter()
                .find(|c| c.ssid.as_deref() == Some(ap.ssid_bytes.as_slice()));
            let dev = obj_path(&device)?;
            let ap_obj = obj_path(&ap_path)?;
            match (known, pw) {
                (Some(saved), None) if login.is_none() => {
                    let saved = obj_path(&saved.path)?;
                    let _: OwnedObjectPath = dbus::call_interactive(
                        &conn,
                        NM,
                        NM_PATH,
                        NM,
                        "ActivateConnection",
                        &(saved, dev, ap_obj),
                    )
                    .await?;
                }
                (known, password) => {
                    let settings = wifi_settings(&ap.ssid_bytes, ap.security, password, login)?;
                    let _: (OwnedObjectPath, OwnedObjectPath) = dbus::call_interactive(
                        &conn,
                        NM,
                        NM_PATH,
                        NM,
                        "AddAndActivateConnection",
                        &(settings, dev, ap_obj),
                    )
                    .await?;
                    // Otherwise the profile with the old login stays beside
                    // the new one.
                    if let (Some(old), Some(_)) = (known, login) {
                        let _: () = dbus::call_interactive(
                            &conn,
                            NM,
                            &old.path,
                            SETTINGS_CONN,
                            "Delete",
                            &(),
                        )
                        .await?;
                    }
                }
            }
            Ok(())
        })
    }

    /// Activates a saved connection, on a device or wherever it fits
    /// (`None`, also for VPNs).
    pub fn activate(&self, connection: &str, device: Option<&str>) -> ActionId {
        let connection = connection.to_owned();
        let device = device.unwrap_or("/").to_owned();
        self.act("activate-connection", move |conn| async move {
            let args = (obj_path(&connection)?, obj_path(&device)?, obj_path("/")?);
            let _: OwnedObjectPath =
                dbus::call_interactive(&conn, NM, NM_PATH, NM, "ActivateConnection", &args).await?;
            Ok(())
        })
    }

    /// Takes an active connection down.
    pub fn deactivate(&self, active_connection: &str) -> ActionId {
        let path = active_connection.to_owned();
        self.act("deactivate-connection", move |conn| async move {
            dbus::call_interactive::<_, ()>(
                &conn,
                NM,
                NM_PATH,
                NM,
                "DeactivateConnection",
                &obj_path(&path)?,
            )
            .await?;
            Ok(())
        })
    }

    /// Disconnects a device and keeps it from auto-connecting.
    pub fn disconnect_device(&self, device: &str) -> ActionId {
        let manager = self.manager_of(device);
        let service = self.state.with(|s| {
            let d = s.devices.iter().find(|d| d.path == device)?;
            let ap = d.access_points.iter().find(|a| a.connected)?;
            Some(ap.path.clone())
        });
        let path = device.to_owned();
        self.act("disconnect-device", move |conn| async move {
            match (manager, service) {
                (Manager::Supplicant { .. }, _) => return netd::disconnect(&conn, &path).await,
                (Manager::Iwd, _) => return iwd::disconnect(&conn, &path).await,
                (Manager::ConnMan, Some(s)) => return connman::disconnect(&conn, &s).await,
                (Manager::ConnMan, None) => return connman::disconnect(&conn, &path).await,
                (Manager::None, _) => return Err(Error::Unavailable),
                (Manager::NetworkManager, _) => {}
            }
            dbus::call_interactive::<_, ()>(&conn, NM, &path, DEVICE, "Disconnect", &()).await?;
            Ok(())
        })
    }

    /// Deletes a saved connection.
    pub fn delete_connection(&self, connection: &str) -> ActionId {
        let path = connection.to_owned();
        self.act("delete-connection", move |conn| async move {
            if path.starts_with("netd:") {
                return netd::forget(&conn, &path).await;
            } else if path.starts_with("/net/connman/iwd") {
                return iwd::forget(&conn, &path).await;
            } else if path.starts_with("/net/connman/service") {
                return connman::forget(&conn, &path).await;
            }
            dbus::call_interactive::<_, ()>(&conn, NM, &path, SETTINGS_CONN, "Delete", &()).await?;
            Ok(())
        })
    }

    /// Registers this process as NetworkManager secret agent, so password
    /// requests arrive as [`NetworkEvent::SecretsRequested`]. Only the shell
    /// that shows the dialog should do this.
    pub fn register_secret_agent(&self, identifier: &str) -> ActionId {
        let agent = self.agent.clone();
        let identifier = identifier.to_owned();
        self.act("register-secret-agent", move |conn| async move {
            let served = conn
                .object_server()
                .at(AGENT_PATH, SecretAgent { shared: agent })
                .await?;
            if served.is_some() {
                tracing::debug!("secret agent object was already exported");
            }
            dbus::call::<_, ()>(
                &conn,
                NM,
                AGENT_MANAGER_PATH,
                AGENT_MANAGER,
                "Register",
                &identifier,
            )
            .await?;
            Ok(())
        })
    }

    /// Answers a secret request; `None` cancels it.
    pub fn provide_secrets(&self, id: u64, secrets: Option<HashMap<String, String>>) {
        if let Some(tx) = lock(&self.agent.pending).remove(&id) {
            let _ = tx.1.try_send(secrets);
        }
    }
}

/// Starts `pinkstar-netd` once for every Wi-Fi interface nobody takes care
/// of. It looks whether there is a wpa_supplicant for it and ends if not.
async fn start_netd(conn: Connection, merger: Merger, sysfs: PathBuf, rt: zruntime::SharedRuntime) {
    let mut tried = std::collections::HashSet::new();
    loop {
        let changed = merger.changed.listen();
        // The other services answer within this time after a start.
        rt.sleep(std::time::Duration::from_secs(1)).await;
        let orphans = merger.orphans(&sysfs);
        if !orphans.is_subset(&tried) {
            match dbus::start_service(&conn, netd::NAME).await {
                true => tracing::debug!(?orphans, "pinkstar-netd started"),
                false => tracing::info!(?orphans, "pinkstar-netd cannot be started"),
            }
        }
        // An interface that was taken care of meanwhile counts as new when
        // it is left alone again.
        tried = orphans;
        changed.await;
    }
}

/// Switches radios through NetworkManager, the kernel or the service that
/// runs the Wi-Fi.
async fn radios(conn: &Connection, wifi: bool, wwan: bool, on: bool) -> crate::Result<()> {
    if dbus::name_owner(conn, NM).await.is_some() {
        for (prop, wanted) in [("WirelessEnabled", wifi), ("WwanEnabled", wwan)] {
            if wanted {
                let value = Variant::from(on);
                dbus::set_property(conn, NM, NM_PATH, NM, prop, value, true).await?;
            }
        }
        return Ok(());
    }
    if wifi && dbus::name_owner(conn, connman::NAME).await.is_some() {
        return connman::set_powered(conn, on).await;
    }
    kernel::set_radio(wifi, wwan, on)?;
    if wifi && on && dbus::name_owner(conn, iwd::NAME).await.is_some() {
        iwd::set_powered(conn, true).await?;
    }
    Ok(())
}

fn obj_path(p: &str) -> crate::Result<OwnedObjectPath> {
    OwnedObjectPath::try_from(p.to_owned()).map_err(|_| Error::InvalidArgument(p.to_owned()))
}

/// Settings for `AddAndActivateConnection`; NetworkManager fills in the rest
/// from the access point.
pub(crate) fn wifi_settings(
    ssid: &[u8],
    security: Security,
    password: Option<&str>,
    login: Option<&Enterprise>,
) -> crate::Result<HashMap<String, HashMap<String, Variant<'static>>>> {
    let mut out: HashMap<String, HashMap<String, Variant<'static>>> = HashMap::new();
    let mut wireless = HashMap::new();
    wireless.insert("ssid".to_owned(), Variant::from(ssid.to_vec()));
    if login.is_some() {
        // Login servers of schools and companies know devices by their
        // address.
        wireless.insert(
            "assigned-mac-address".to_owned(),
            Variant::from("permanent"),
        );
    }
    out.insert("802-11-wireless".to_owned(), wireless);
    let mut sec: HashMap<String, Variant<'static>> = HashMap::new();
    match security {
        Security::Open => {}
        Security::Owe => {
            sec.insert("key-mgmt".into(), Variant::from("owe"));
        }
        Security::Wep => {
            sec.insert("key-mgmt".into(), Variant::from("none"));
            if let Some(pw) = password {
                // 5/13 characters or 10/26 hex digits are keys, anything else
                // is a passphrase.
                let key_type = if matches!(pw.len(), 5 | 10 | 13 | 26) {
                    1u32
                } else {
                    2
                };
                sec.insert("wep-key-type".into(), Variant::from(key_type));
                sec.insert("wep-key0".into(), Variant::from(pw.to_owned()));
            }
        }
        Security::WpaPersonal | Security::Wpa3Personal => {
            let mgmt = if security == Security::Wpa3Personal {
                "sae"
            } else {
                "wpa-psk"
            };
            sec.insert("key-mgmt".into(), Variant::from(mgmt));
            if let Some(pw) = password {
                sec.insert("psk".into(), Variant::from(pw.to_owned()));
            }
        }
        Security::Enterprise => {
            let login = login
                .ok_or_else(|| Error::InvalidArgument("enterprise networks need a login".into()))?;
            sec.insert("key-mgmt".into(), Variant::from("wpa-eap"));
            out.insert("802-1x".to_owned(), login.nm_setting());
        }
    }
    if !sec.is_empty() {
        out.insert("802-11-wireless-security".to_owned(), sec);
    }
    Ok(out)
}

fn ip_config(props: Option<&Props>, v6: bool) -> Option<IpConfig> {
    let props = props?;
    let addresses = props
        .get("AddressData")
        .map(dbus::v_array)
        .unwrap_or_default()
        .iter()
        .filter_map(|entry| {
            let d = dbus::v_dict(entry);
            let addr = d
                .iter()
                .find(|(k, _)| k == "address")
                .and_then(|(_, v)| dbus::v_str(v))?;
            let prefix = d
                .iter()
                .find(|(k, _)| k == "prefix")
                .and_then(|(_, v)| dbus::v_i64(v))
                .and_then(|p| u32::try_from(p).ok())
                .unwrap_or(0);
            Some((addr, prefix))
        })
        .collect();
    let dns = if v6 {
        props
            .get("Nameservers")
            .map(dbus::v_array)
            .unwrap_or_default()
            .iter()
            .filter_map(|v| {
                let b = dbus::v_bytes(v);
                <[u8; 16]>::try_from(b.as_slice())
                    .ok()
                    .map(|a| std::net::Ipv6Addr::from(a).to_string())
            })
            .collect()
    } else {
        props
            .get("NameserverData")
            .map(dbus::v_array)
            .unwrap_or_default()
            .iter()
            .filter_map(|entry| {
                dbus::v_dict(entry)
                    .into_iter()
                    .find(|(k, _)| k == "address")
                    .and_then(|(_, v)| dbus::v_str(v))
            })
            .collect()
    };
    Some(IpConfig {
        addresses,
        gateway: props.str("Gateway").filter(|g| !g.is_empty()),
        dns,
    })
}

/// Builds the snapshot from the mirrored objects and the saved profiles.
pub(crate) fn build_state(
    cache: &ObjectCache,
    saved: &BTreeMap<String, SavedConnection>,
) -> NetworkState {
    let empty = Props::default();
    let nm = cache.get(NM_PATH, NM).unwrap_or(&empty);
    let saved_connections: Vec<SavedConnection> = saved.values().cloned().collect();
    let known_ssids: Vec<&[u8]> = saved_connections
        .iter()
        .filter_map(|c| c.ssid.as_deref())
        .collect();

    let mut devices: Vec<Device> = cache
        .with_iface(DEVICE)
        .filter_map(|(path, d)| {
            let kind = DeviceKind::from_nm(d.u32("DeviceType"));
            if kind == DeviceKind::Loopback {
                return None;
            }
            let wired = cache.get(path, WIRED);
            let wifi = cache.get(path, WIRELESS);
            let active_ap = wifi.and_then(|w| w.path("ActiveAccessPoint"));
            let mut access_points: Vec<AccessPoint> = wifi
                .map(|w| w.strs("AccessPoints"))
                .unwrap_or_default()
                .into_iter()
                .filter_map(|ap_path| {
                    let ap = cache.get(&ap_path, AP)?;
                    let ssid_bytes = ap.bytes("Ssid");
                    Some(AccessPoint {
                        ssid: String::from_utf8_lossy(&ssid_bytes).into_owned(),
                        known: known_ssids.contains(&ssid_bytes.as_slice()),
                        ssid_bytes,
                        strength: u8::try_from(ap.u32("Strength")).unwrap_or(100),
                        security: Security::from_flags(
                            ap.u32("Flags"),
                            ap.u32("WpaFlags"),
                            ap.u32("RsnFlags"),
                        ),
                        frequency: ap.u32("Frequency"),
                        bssid: ap.string("HwAddress"),
                        connected: active_ap.as_deref() == Some(ap_path.as_str()),
                        path: ap_path,
                    })
                })
                .collect();
            access_points.sort_by(|a, b| {
                b.strength
                    .cmp(&a.strength)
                    .then_with(|| a.ssid.cmp(&b.ssid))
            });
            let hw = d
                .str("HwAddress")
                .or_else(|| wired.and_then(|w| w.str("HwAddress")))
                .or_else(|| wifi.and_then(|w| w.str("HwAddress")))
                .unwrap_or_default();
            let speed = wired
                .map(|w| w.u32("Speed"))
                .or_else(|| wifi.map(|w| w.u32("Bitrate") / 1000))
                .unwrap_or(0);
            let ip4 = d
                .path("Ip4Config")
                .and_then(|p| ip_config(cache.get(&p, IP4), false));
            let ip6 = d
                .path("Ip6Config")
                .and_then(|p| ip_config(cache.get(&p, IP6), true));
            Some(Device {
                path: path.to_owned(),
                interface: d.string("Interface"),
                state: DeviceState::from_nm(d.u32("State")),
                managed: d.bool("Managed"),
                manager: if d.bool("Managed") {
                    Manager::NetworkManager
                } else {
                    Manager::None
                },
                hw_address: hw,
                speed,
                active_connection: d.path("ActiveConnection"),
                ip4,
                ip6,
                access_points,
                last_scan: wifi.and_then(|w| w.i64("LastScan")).unwrap_or(-1),
                kind,
            })
        })
        .collect();
    devices.sort_by(|a, b| a.interface.cmp(&b.interface));

    let active_connections = cache
        .with_iface(ACTIVE)
        .map(|(path, a)| ActiveConnection {
            path: path.to_owned(),
            connection: a.string("Connection"),
            id: a.string("Id"),
            uuid: a.string("Uuid"),
            kind: a.string("Type"),
            state: ActiveState::from_nm(a.u32("State")),
            vpn: a.bool("Vpn") || cache.get(path, VPN).is_some(),
            default4: a.bool("Default"),
            default6: a.bool("Default6"),
            devices: a.strs("Devices"),
        })
        .collect();

    NetworkState {
        available: Availability::Available,
        state: NmState::from_nm(nm.u32("State")),
        connectivity: Connectivity::from_nm(nm.u32("Connectivity")),
        networking_enabled: nm.bool("NetworkingEnabled"),
        wireless_enabled: nm.bool("WirelessEnabled"),
        wireless_hardware_enabled: nm.bool("WirelessHardwareEnabled"),
        wwan_enabled: nm.bool("WwanEnabled"),
        primary_connection: nm.path("PrimaryConnection"),
        active_connections,
        devices,
        saved_connections,
    }
}

/// Extracts the interesting parts of `GetSettings`.
pub(crate) fn saved_from_settings(path: &str, settings: &SettingsMap) -> SavedConnection {
    let get = |group: &str, key: &str| settings.get(group).and_then(|g| g.get(key)).map(|v| &**v);
    SavedConnection {
        path: path.to_owned(),
        id: get("connection", "id")
            .and_then(dbus::v_str)
            .unwrap_or_default(),
        uuid: get("connection", "uuid")
            .and_then(dbus::v_str)
            .unwrap_or_default(),
        kind: get("connection", "type")
            .and_then(dbus::v_str)
            .unwrap_or_default(),
        ssid: get("802-11-wireless", "ssid").map(dbus::v_bytes),
        // NetworkManager omits default values; autoconnect defaults to on.
        autoconnect: get("connection", "autoconnect")
            .and_then(dbus::v_bool)
            .unwrap_or(true),
        timestamp: get("connection", "timestamp")
            .and_then(dbus::v_i64)
            .and_then(|t| u64::try_from(t).ok())
            .unwrap_or(0),
    }
}

async fn read_saved(conn: &Connection, path: &str) -> Option<SavedConnection> {
    match dbus::call::<_, SettingsMap>(conn, NM, path, SETTINGS_CONN, "GetSettings", &()).await {
        Ok(s) => Some(saved_from_settings(path, &s)),
        Err(e) => {
            // Profiles of other users are not readable; skip them quietly.
            tracing::debug!(path, error = %e, "GetSettings failed");
            None
        }
    }
}

async fn watch(conn: Connection, owner: String, merger: Merger) -> zbus::Result<()> {
    let mut signals = dbus::signals_from(&conn, &owner).await?;
    let mut cache = dbus::managed_objects(&conn, NM, OM_PATH).await?;
    let mut saved = BTreeMap::new();
    let list: Vec<OwnedObjectPath> =
        dbus::call(&conn, NM, SETTINGS_PATH, SETTINGS, "ListConnections", &())
            .await
            .unwrap_or_default();
    for path in list {
        if let Some(c) = read_saved(&conn, path.as_str()).await {
            saved.insert(path.as_str().to_owned(), c);
        }
    }
    merger.network_manager(Some(build_state(&cache, &saved)));
    while let Some(msg) = signals.next().await {
        let msg = msg?;
        let Some((iface, member, path)) = dbus::signal_parts(&msg) else {
            continue;
        };
        let changed = match (iface.as_str(), member.as_str()) {
            (SETTINGS, "NewConnection") | (SETTINGS_CONN, "Updated") => {
                let target = if member == "NewConnection" {
                    msg.body()
                        .deserialize::<OwnedObjectPath>()
                        .map(|p| p.as_str().to_owned())
                        .ok()
                } else {
                    Some(path.clone())
                };
                match target {
                    Some(t) => match read_saved(&conn, &t).await {
                        Some(c) => saved.insert(t, c.clone()) != Some(c),
                        None => false,
                    },
                    None => false,
                }
            }
            (SETTINGS, "ConnectionRemoved") => match msg.body().deserialize::<OwnedObjectPath>() {
                Ok(p) => saved.remove(p.as_str()).is_some(),
                Err(_) => false,
            },
            (SETTINGS_CONN, "Removed") => saved.remove(&path).is_some(),
            _ => cache.apply_signal(&msg),
        };
        if changed {
            merger.network_manager(Some(build_state(&cache, &saved)));
        }
    }
    Ok(())
}

type Reply = Option<HashMap<String, String>>;

/// Connection path and setting of a request, and its answer channel.
type Pending = ((String, String), zruntime::mpmc::Sender<Reply>);

struct AgentShared {
    state: Arc<StateCell<NetworkState>>,
    next: AtomicU64,
    /// Request id -> (connection path and setting, answer channel).
    pending: Mutex<HashMap<u64, Pending>>,
}

/// Secret keys the dialog should ask for, by setting and key management.
pub(crate) fn wanted_keys(setting: &str, connection: &SettingsMap) -> Vec<String> {
    let mgmt = connection
        .get("802-11-wireless-security")
        .and_then(|g| g.get("key-mgmt"))
        .and_then(|v| dbus::v_str(v))
        .unwrap_or_default();
    match setting {
        "802-11-wireless-security" if mgmt == "none" => vec!["wep-key0".into()],
        "802-11-wireless-security" if mgmt == "wpa-eap" => vec!["password".into()],
        "802-11-wireless-security" => vec!["psk".into()],
        "802-1x" => vec!["identity".into(), "password".into()],
        "gsm" | "cdma" | "pppoe" => vec!["password".into()],
        "vpn" => vec!["password".into()],
        _ => Vec::new(),
    }
}

/// The object NetworkManager calls for secrets.
struct SecretAgent {
    shared: Arc<AgentShared>,
}

#[interface(name = "org.freedesktop.NetworkManager.SecretAgent")]
impl SecretAgent {
    async fn get_secrets(
        &self,
        connection: SettingsMap,
        connection_path: OwnedObjectPath,
        setting_name: String,
        hints: Vec<String>,
        flags: u32,
    ) -> Result<HashMap<String, HashMap<String, OwnedVariant>>, AgentError> {
        // Flag 0x1 allows interaction; without it we have nothing stored to
        // give and must not show a dialog.
        if flags & 0x1 == 0 {
            return Err(AgentError::NoSecrets("no stored secrets".into()));
        }
        let saved = saved_from_settings(connection_path.as_str(), &connection);
        let id = self.shared.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = zruntime::mpmc::bounded(std::num::NonZeroUsize::MIN);
        lock(&self.shared.pending).insert(
            id,
            (
                (connection_path.as_str().to_owned(), setting_name.clone()),
                tx,
            ),
        );
        let request = SecretRequest {
            id,
            connection_path: connection_path.as_str().to_owned(),
            connection_id: saved.id,
            connection_type: saved.kind,
            ssid: saved.ssid.map(|s| String::from_utf8_lossy(&s).into_owned()),
            wanted: wanted_keys(&setting_name, &connection),
            setting_name: setting_name.clone(),
            hints,
            retry: flags & 0x2 != 0,
        };
        self.shared
            .state
            .send(Event::Network(NetworkEvent::SecretsRequested(request)));
        let answer = rx.recv().await.ok().flatten();
        lock(&self.shared.pending).remove(&id);
        match answer {
            Some(values) => {
                let group: HashMap<String, OwnedVariant> = values
                    .into_iter()
                    .filter_map(|(k, v)| {
                        OwnedVariant::try_from(Variant::from(v))
                            .ok()
                            .map(|v| (k, v))
                    })
                    .collect();
                Ok(HashMap::from([(setting_name, group)]))
            }
            None => Err(AgentError::UserCanceled("the user cancelled".into())),
        }
    }

    async fn cancel_get_secrets(&self, connection_path: OwnedObjectPath, setting_name: String) {
        let key = (connection_path.as_str().to_owned(), setting_name);
        let ids: Vec<u64> = lock(&self.shared.pending)
            .iter()
            .filter(|(_, (k, _))| *k == key)
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            if let Some((_, tx)) = lock(&self.shared.pending).remove(&id) {
                let _ = tx.try_send(None);
            }
            self.shared
                .state
                .send(Event::Network(NetworkEvent::SecretsCancelled(id)));
        }
    }

    /// Secrets are stored by NetworkManager itself (system-owned); this
    /// agent keeps nothing.
    async fn save_secrets(&self, _connection: SettingsMap, _connection_path: OwnedObjectPath) {}

    async fn delete_secrets(&self, _connection: SettingsMap, _connection_path: OwnedObjectPath) {}
}

/// Errors NetworkManager understands from an agent.
#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.NetworkManager.SecretAgent")]
enum AgentError {
    #[zbus(error)]
    ZBus(zbus::Error),
    UserCanceled(String),
    NoSecrets(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn security_from_flags() {
        assert_eq!(Security::from_flags(0, 0, 0), Security::Open);
        assert_eq!(Security::from_flags(1, 0, 0), Security::Wep);
        assert_eq!(Security::from_flags(1, 0, 0x188), Security::WpaPersonal);
        assert_eq!(Security::from_flags(1, 0, 0x588), Security::Wpa3Personal);
        assert_eq!(Security::from_flags(1, 0x200, 0x288), Security::Enterprise);
        assert_eq!(Security::from_flags(0, 0, 0x800), Security::Owe);
        assert!(Security::WpaPersonal.needs_password());
        assert!(!Security::Owe.needs_password());
    }

    #[test]
    fn wifi_settings_by_security() -> crate::Result<()> {
        let s = wifi_settings(b"home", Security::WpaPersonal, Some("secret"), None)?;
        let sec = &s["802-11-wireless-security"];
        assert_eq!(dbus::v_str(&sec["key-mgmt"]), Some("wpa-psk".into()));
        assert_eq!(dbus::v_str(&sec["psk"]), Some("secret".into()));
        assert_eq!(
            dbus::v_bytes(&s["802-11-wireless"]["ssid"]),
            b"home".to_vec()
        );
        let open = wifi_settings(b"cafe", Security::Open, None, None)?;
        assert!(!open.contains_key("802-11-wireless-security"));
        let wep = wifi_settings(b"old", Security::Wep, Some("abcde"), None)?;
        assert_eq!(
            dbus::v_i64(&wep["802-11-wireless-security"]["wep-key-type"]),
            Some(1)
        );
        assert!(wifi_settings(b"corp", Security::Enterprise, Some("x"), None).is_err());
        let login = Enterprise {
            identity: "example.name@edu.pinkstaros.local".into(),
            password: "geheim".into(),
            ca: CaCertificate::Pem("PEM".into()),
            domain: "musterschule.schule.paedml".into(),
            ..Enterprise::default()
        };
        let s = wifi_settings(b"EDU@X", Security::Enterprise, None, Some(&login))?;
        assert_eq!(
            dbus::v_str(&s["802-11-wireless-security"]["key-mgmt"]),
            Some("wpa-eap".into())
        );
        let x = &s["802-1x"];
        assert_eq!(dbus::v_strs(&x["eap"]), ["peap"]);
        assert_eq!(dbus::v_str(&x["phase2-auth"]), Some("mschapv2".into()));
        assert_eq!(dbus::v_bytes(&x["ca-cert"]), b"PEM");
        assert_eq!(
            dbus::v_str(&x["domain-suffix-match"]),
            Some("musterschule.schule.paedml".into())
        );
        assert!(!x.contains_key("anonymous-identity"));
        assert!(!format!("{login:?}").contains("geheim"));
        Ok(())
    }

    fn ov(v: Variant<'static>) -> OwnedVariant {
        OwnedVariant::try_from(v).unwrap_or_else(|_| OwnedVariant::from(0u32))
    }

    #[test]
    fn saved_connection_defaults() {
        let mut settings: SettingsMap = HashMap::new();
        settings.insert(
            "connection".into(),
            HashMap::from([
                ("id".to_owned(), ov(Variant::from("Home"))),
                ("type".to_owned(), ov(Variant::from("802-11-wireless"))),
            ]),
        );
        settings.insert(
            "802-11-wireless".into(),
            HashMap::from([("ssid".to_owned(), ov(Variant::from(b"home".to_vec())))]),
        );
        let c = saved_from_settings("/p/1", &settings);
        assert_eq!(c.id, "Home");
        assert!(c.autoconnect);
        assert_eq!(c.ssid.as_deref(), Some(&b"home"[..]));
        assert_eq!(
            wanted_keys("802-11-wireless-security", &settings),
            vec!["psk".to_owned()]
        );
    }

    #[test]
    fn wifi_networks_dedupe_by_ssid() {
        let ap = |path: &str, ssid: &str, strength: u8, connected: bool| AccessPoint {
            path: path.into(),
            ssid: ssid.into(),
            ssid_bytes: ssid.as_bytes().to_vec(),
            strength,
            connected,
            ..Default::default()
        };
        let state = NetworkState {
            devices: vec![Device {
                path: "/d/1".into(),
                interface: "wlan0".into(),
                kind: DeviceKind::Wifi,
                state: DeviceState::Activated,
                managed: true,
                manager: Manager::NetworkManager,
                hw_address: String::new(),
                speed: 0,
                active_connection: None,
                ip4: None,
                ip6: None,
                access_points: vec![
                    ap("/a/1", "A", 80, false),
                    ap("/a/2", "A", 40, false),
                    ap("/a/3", "B", 30, true),
                    ap("/a/4", "", 99, false),
                ],
                last_scan: 0,
            }],
            ..Default::default()
        };
        let nets = state.wifi_networks();
        assert_eq!(nets.len(), 2);
        assert_eq!(nets[0].access_point.path, "/a/3");
        assert_eq!(nets[1].access_point.path, "/a/1");
    }
}
