// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Battery and line power (UPower), power profiles (power-profiles-daemon)
//! and session and system power actions (logind).

use std::{
    collections::{BTreeMap, HashMap},
    os::fd::OwnedFd,
    sync::Arc,
    time::Duration,
};

use futures_util::StreamExt;
use zbus::{Connection, OwnedObjectPath, OwnedVariant, Variant};

use crate::{
    dbus::{self, Activation, Props},
    event::lock,
    runtime::{Ctx, StateCell},
    ActionId, Availability, Error, Event,
};

const UPOWER: &str = "org.freedesktop.UPower";
const UPOWER_PATH: &str = "/org/freedesktop/UPower";
const UPOWER_DEVICE: &str = "org.freedesktop.UPower.Device";
const DISPLAY_DEVICE: &str = "/org/freedesktop/UPower/devices/DisplayDevice";
const PROFILES_NAMES: &[&str] = &[
    "org.freedesktop.UPower.PowerProfiles",
    "net.hadess.PowerProfiles",
];
const LOGIN: &str = "org.freedesktop.login1";
const LOGIN_PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const SESSION: &str = "org.freedesktop.login1.Session";

/// Charging state of the battery as UPower reports it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BatteryState {
    /// Not known.
    #[default]
    Unknown,
    /// Charging.
    Charging,
    /// Discharging.
    Discharging,
    /// Empty.
    Empty,
    /// Fully charged.
    Full,
    /// Plugged in but waiting to charge (charge threshold).
    PendingCharge,
    /// About to discharge.
    PendingDischarge,
}

impl BatteryState {
    fn from_upower(n: u32) -> Self {
        match n {
            1 => Self::Charging,
            2 => Self::Discharging,
            3 => Self::Empty,
            4 => Self::Full,
            5 => Self::PendingCharge,
            6 => Self::PendingDischarge,
            _ => Self::Unknown,
        }
    }
}

/// Warning level of the composite battery.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WarningLevel {
    /// No warning.
    #[default]
    None,
    /// Running on battery while in a UPS context, or not known.
    Discharging,
    /// Low.
    Low,
    /// Critical: the shell should warn prominently.
    Critical,
    /// The configured critical action is about to run.
    Action,
}

impl WarningLevel {
    fn from_upower(n: u32) -> Self {
        match n {
            2 => Self::Discharging,
            3 => Self::Low,
            4 => Self::Critical,
            5 => Self::Action,
            _ => Self::None,
        }
    }
}

/// The composite battery (UPower's DisplayDevice).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Battery {
    /// Charge in percent, 0 to 100.
    pub percentage: f64,
    /// Charging state.
    pub state: BatteryState,
    /// Estimated time until empty while discharging.
    pub time_to_empty: Option<Duration>,
    /// Estimated time until full while charging.
    pub time_to_full: Option<Duration>,
    /// Icon name suggested by UPower (freedesktop icon naming).
    pub icon_name: String,
    /// Warning level.
    pub warning: WarningLevel,
}

/// What kind of device has a battery of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DeviceKind {
    /// Anything without a kind of its own here.
    #[default]
    Other,
    /// A mouse.
    Mouse,
    /// A keyboard.
    Keyboard,
    /// A phone or media player.
    Phone,
    /// A drawing tablet or its pen.
    Tablet,
    /// A gamepad.
    Gamepad,
    /// A touchpad.
    Touchpad,
    /// Headphones, a headset or a speaker.
    Audio,
}

impl DeviceKind {
    fn from_upower(n: u32) -> Self {
        match n {
            5 => Self::Mouse,
            6 => Self::Keyboard,
            7..=9 => Self::Phone,
            10 | 13 => Self::Tablet,
            12 => Self::Gamepad,
            14 => Self::Touchpad,
            17..=19 | 22 => Self::Audio,
            _ => Self::Other,
        }
    }
}

/// The battery of a connected device such as a mouse or a headset.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeviceBattery {
    /// Object path, stable while the device is connected.
    pub id: String,
    /// Name of the device as it calls itself; may be empty.
    pub name: String,
    /// What it is.
    pub kind: DeviceKind,
    /// Charge in percent, 0 to 100. Many devices only know rough steps.
    pub percentage: f64,
    /// Charging state.
    pub state: BatteryState,
    /// Warning level.
    pub warning: WarningLevel,
}

/// A power profile of power-profiles-daemon.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PowerProfile {
    /// `power-saver`.
    PowerSaver,
    /// `balanced`.
    Balanced,
    /// `performance`.
    Performance,
    /// Anything a future daemon might add.
    Other(String),
}

impl PowerProfile {
    /// Parses the daemon's name for a profile.
    pub fn from_name(name: &str) -> Self {
        match name {
            "power-saver" => Self::PowerSaver,
            "balanced" => Self::Balanced,
            "performance" => Self::Performance,
            other => Self::Other(other.to_owned()),
        }
    }

    /// The daemon's name for the profile.
    pub fn name(&self) -> &str {
        match self {
            Self::PowerSaver => "power-saver",
            Self::Balanced => "balanced",
            Self::Performance => "performance",
            Self::Other(s) => s,
        }
    }
}

/// Answer of logind's `CanX` queries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CanDo {
    /// Not asked yet or the answer was not understood.
    #[default]
    Unknown,
    /// Allowed without asking.
    Yes,
    /// Allowed after authentication.
    Challenge,
    /// Not allowed.
    No,
    /// Not possible on this hardware or configuration.
    NotApplicable,
}

impl CanDo {
    /// Parses logind's answer.
    pub fn from_logind(s: &str) -> Self {
        match s {
            "yes" => Self::Yes,
            "challenge" => Self::Challenge,
            "no" => Self::No,
            "na" => Self::NotApplicable,
            _ => Self::Unknown,
        }
    }

    /// True if the action can be offered to the user.
    pub fn is_possible(self) -> bool {
        matches!(self, Self::Yes | Self::Challenge)
    }
}

/// What logind allows right now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    /// Suspend to RAM.
    pub suspend: CanDo,
    /// Suspend to disk.
    pub hibernate: CanDo,
    /// Both at once.
    pub hybrid_sleep: CanDo,
    /// Suspend, then hibernate after a while.
    pub suspend_then_hibernate: CanDo,
    /// Power off.
    pub power_off: CanDo,
    /// Reboot.
    pub reboot: CanDo,
}

/// An active logind inhibitor lock.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inhibitor {
    /// Colon-separated list such as `sleep:idle`.
    pub what: String,
    /// Program that took the lock.
    pub who: String,
    /// Reason given.
    pub why: String,
    /// `block` or `delay`.
    pub mode: String,
    /// User id of the holder.
    pub uid: u32,
    /// Process id of the holder.
    pub pid: u32,
}

/// Snapshot of the power module.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PowerState {
    /// Whether UPower runs.
    pub upower: Availability,
    /// The composite battery, if the machine has one.
    pub battery: Option<Battery>,
    /// Batteries of connected devices, sorted by name.
    pub devices: Vec<DeviceBattery>,
    /// The system runs on battery.
    pub on_battery: bool,
    /// The lid is closed; `None` without a lid.
    pub lid_closed: Option<bool>,
    /// Whether a power profile daemon runs.
    pub profiles: Availability,
    /// Active profile.
    pub active_profile: Option<PowerProfile>,
    /// Profiles the hardware offers.
    pub available_profiles: Vec<PowerProfile>,
    /// Why performance is degraded (e.g. `lap-detected`), empty if not.
    pub performance_degraded: String,
    /// Whether logind runs.
    pub logind: Availability,
    /// Permitted power actions.
    pub can: Capabilities,
    /// Object path of our logind session, if there is one.
    pub session_path: Option<String>,
    /// The session is the active one on its seat.
    pub session_active: bool,
    /// The session's locked hint.
    pub session_locked: bool,
    /// The session's idle hint.
    pub idle_hint: bool,
    /// Suspend is in progress (between PrepareForSleep true and false).
    pub preparing_for_sleep: bool,
    /// Active inhibitor locks of the whole system.
    pub inhibitors: Vec<Inhibitor>,
}

/// Change events of the power module.
// See `NotificationEvent` for why the snapshot is not boxed.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq)]
pub enum PowerEvent {
    /// New snapshot.
    Changed(PowerState),
    /// logind asks the session to lock (e.g. `loginctl lock-session`).
    Lock,
    /// logind asks the session to unlock.
    Unlock,
    /// The system is about to suspend (`true`) or has resumed (`false`).
    PrepareForSleep(bool),
    /// The system is about to shut down (`true`) or the shutdown was
    /// cancelled (`false`).
    PrepareForShutdown(bool),
}

/// Identifies an inhibitor lock taken through [`Power::inhibit`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct InhibitId(pub ActionId);

/// A temporary power-saver request. Dropping it lets the daemon restore
/// the previous profile. Selecting a profile by hand cancels the hold.
pub struct SaverHold(zruntime::Event);

impl Drop for SaverHold {
    fn drop(&mut self) {
        self.0.notify(1);
    }
}

/// Handle of the power module.
#[derive(Clone)]
pub struct Power {
    ctx: Ctx,
    state: Arc<StateCell<PowerState>>,
    // A `None` entry is a lock that is being taken; release before the
    // answer removes the entry and the late fd is closed at once.
    inhibitors: Arc<std::sync::Mutex<HashMap<InhibitId, Option<OwnedFd>>>>,
}

fn wrap(s: PowerState) -> Event {
    Event::Power(PowerEvent::Changed(s))
}

impl Power {
    pub(crate) fn start(ctx: &Ctx, enabled: bool) -> Self {
        let this = Self {
            ctx: ctx.clone(),
            state: StateCell::new(PowerState::default(), ctx.events().clone(), wrap),
            inhibitors: Arc::default(),
        };
        if let (true, Some(conn)) = (enabled, ctx.system()) {
            let s = this.state.clone();
            ctx.spawn(
                "upower",
                dbus::supervise(
                    conn.clone(),
                    &[UPOWER],
                    Activation::Start,
                    {
                        let s = s.clone();
                        move || {
                            s.update(|st| {
                                st.upower = Availability::Unavailable;
                                st.battery = None;
                                st.devices.clear();
                                st.on_battery = false;
                                st.lid_closed = None;
                            })
                        }
                    },
                    move |conn, _, owner| watch_upower(conn, owner, s.clone()),
                ),
            );
            let s = this.state.clone();
            ctx.spawn(
                "power-profiles",
                dbus::supervise(
                    conn.clone(),
                    PROFILES_NAMES,
                    Activation::Never,
                    {
                        let s = s.clone();
                        move || {
                            s.update(|st| {
                                st.profiles = Availability::Unavailable;
                                st.active_profile = None;
                                st.available_profiles.clear();
                                st.performance_degraded.clear();
                            })
                        }
                    },
                    move |conn, name, owner| watch_profiles(conn, name, owner, s.clone()),
                ),
            );
            let s = this.state.clone();
            ctx.spawn(
                "logind",
                dbus::supervise(
                    conn,
                    &[LOGIN],
                    Activation::Never,
                    {
                        let s = s.clone();
                        move || {
                            s.update(|st| {
                                st.logind = Availability::Unavailable;
                                st.can = Capabilities::default();
                                st.session_path = None;
                                st.inhibitors.clear();
                            })
                        }
                    },
                    move |conn, _, owner| watch_logind(conn, owner, s.clone()),
                ),
            );
        }
        this
    }

    /// Current snapshot.
    pub fn state(&self) -> PowerState {
        self.state.get()
    }

    fn logind_call(&self, name: &'static str, method: &'static str, interactive: bool) -> ActionId {
        let conn = self.ctx.system();
        self.ctx.action(name, async move {
            let conn = conn.ok_or(Error::Unavailable)?;
            if interactive {
                dbus::call_interactive::<_, ()>(&conn, LOGIN, LOGIN_PATH, MANAGER, method, &true)
                    .await?;
            } else {
                dbus::call::<_, ()>(&conn, LOGIN, LOGIN_PATH, MANAGER, method, &()).await?;
            }
            Ok(())
        })
    }

    /// Suspends the system.
    pub fn suspend(&self) -> ActionId {
        self.logind_call("suspend", "Suspend", true)
    }

    /// Hibernates the system.
    pub fn hibernate(&self) -> ActionId {
        self.logind_call("hibernate", "Hibernate", true)
    }

    /// Suspends to RAM and disk at once.
    pub fn hybrid_sleep(&self) -> ActionId {
        self.logind_call("hybrid-sleep", "HybridSleep", true)
    }

    /// Suspends, then hibernates after the configured delay.
    pub fn suspend_then_hibernate(&self) -> ActionId {
        self.logind_call("suspend-then-hibernate", "SuspendThenHibernate", true)
    }

    /// Powers the system off.
    pub fn power_off(&self) -> ActionId {
        self.logind_call("power-off", "PowerOff", true)
    }

    /// Reboots the system.
    pub fn reboot(&self) -> ActionId {
        self.logind_call("reboot", "Reboot", true)
    }

    /// Asks logind again what is permitted. The `CanX` answers have no
    /// change signal, so the shell calls this before it shows its power menu.
    pub fn refresh_capabilities(&self) -> ActionId {
        let conn = self.ctx.system();
        let state = self.state.clone();
        self.ctx.action("power-capabilities", async move {
            let conn = conn.ok_or(Error::Unavailable)?;
            let can = query_capabilities(&conn).await;
            state.update(|s| s.can = can);
            Ok(())
        })
    }

    fn session_call(
        &self,
        name: &'static str,
        method: &'static str,
        arg: Option<bool>,
    ) -> ActionId {
        let conn = self.ctx.system();
        let path = self.state.with(|s| s.session_path.clone());
        self.ctx.action(name, async move {
            let conn = conn.ok_or(Error::Unavailable)?;
            let path = path.ok_or(Error::Unavailable)?;
            match arg {
                Some(b) => dbus::call::<_, ()>(&conn, LOGIN, &path, SESSION, method, &b).await?,
                None => dbus::call::<_, ()>(&conn, LOGIN, &path, SESSION, method, &()).await?,
            }
            Ok(())
        })
    }

    /// Asks logind to lock this session; the lock screen reacts to
    /// [`PowerEvent::Lock`].
    pub fn lock_session(&self) -> ActionId {
        self.session_call("lock-session", "Lock", None)
    }

    /// Tells logind whether the lock screen is up.
    pub fn set_locked_hint(&self, locked: bool) -> ActionId {
        self.session_call("locked-hint", "SetLockedHint", Some(locked))
    }

    /// Tells logind whether the user is idle.
    pub fn set_idle_hint(&self, idle: bool) -> ActionId {
        self.session_call("idle-hint", "SetIdleHint", Some(idle))
    }

    /// Tie the cookie to the unique owner that issued it. Never send an
    /// old cookie to a replacement daemon, even after a delayed reply.
    pub fn hold_saver(&self, reason: String) -> SaverHold {
        let released = zruntime::Event::new();
        let done = released.listen();
        if let Some(conn) = self.ctx.system() {
            self.ctx.spawn("battery-saver", async move {
                for name in PROFILES_NAMES {
                    let Some(owner) = dbus::name_owner(&conn, name).await else {
                        continue;
                    };
                    let path = profiles_path(name);
                    let args = ("power-saver", reason.as_str(), "orbit-panel");
                    let cookie: u32 =
                        match dbus::call(&conn, &owner, path, name, "HoldProfile", &args).await {
                            Ok(cookie) => cookie,
                            Err(e) => {
                                tracing::warn!("cannot hold power-saver: {e}");
                                return;
                            }
                        };
                    done.await;
                    // A manual selection may already have released it.
                    if let Err(e) =
                        dbus::call::<_, ()>(&conn, &owner, path, name, "ReleaseProfile", &cookie)
                            .await
                    {
                        tracing::debug!("power-saver release: {e}");
                    }
                    break;
                }
            });
        }
        SaverHold(released)
    }

    /// Switches the power profile.
    pub fn set_profile(&self, profile: PowerProfile) -> ActionId {
        let conn = self.ctx.system();
        self.ctx.action("power-profile", async move {
            let conn = conn.ok_or(Error::Unavailable)?;
            for name in PROFILES_NAMES {
                if dbus::name_owner(&conn, name).await.is_some() {
                    let path = profiles_path(name);
                    dbus::set_property(
                        &conn,
                        name,
                        path,
                        name,
                        "ActiveProfile",
                        Variant::from(profile.name()),
                        true,
                    )
                    .await?;
                    return Ok(());
                }
            }
            Err(Error::Unavailable)
        })
    }

    /// Takes a logind inhibitor lock (`what` such as `sleep`, `idle`,
    /// `handle-lid-switch`; `mode` `block` or `delay`). The lock is held until
    /// [`Power::release_inhibit`]; the action result tells whether it worked.
    pub fn inhibit(&self, what: &str, who: &str, why: &str, mode: &str) -> InhibitId {
        let conn = self.ctx.system();
        let args = (
            what.to_owned(),
            who.to_owned(),
            why.to_owned(),
            mode.to_owned(),
        );
        let store = self.inhibitors.clone();
        let id = InhibitId(self.ctx.next_id());
        lock(&self.inhibitors).insert(id, None);
        self.ctx.run_action(id.0, "inhibit", async move {
            let conn = conn.ok_or(Error::Unavailable)?;
            let fd: zbus::OwnedFd =
                dbus::call(&conn, LOGIN, LOGIN_PATH, MANAGER, "Inhibit", &args).await?;
            if let Some(slot) = lock(&store).get_mut(&id) {
                *slot = Some(fd.into());
            }
            Ok(())
        });
        id
    }

    /// Releases a lock taken with [`Power::inhibit`].
    pub fn release_inhibit(&self, id: InhibitId) {
        lock(&self.inhibitors).remove(&id);
    }
}

fn profiles_path(name: &str) -> &'static str {
    if name == "net.hadess.PowerProfiles" {
        "/net/hadess/PowerProfiles"
    } else {
        "/org/freedesktop/UPower/PowerProfiles"
    }
}

/// Charge samples for one physical system battery, oldest first.
/// Timestamps are Unix seconds, levels are percentages.
#[derive(Clone, Debug)]
pub struct ChargeHistory {
    pub name: String,
    pub samples: Vec<(u32, f64)>,
}

/// Read one day on a worker thread. The composite DisplayDevice and
/// peripheral batteries do not represent a physical laptop battery.
pub fn charge_history(bus: &crate::Bus) -> Vec<ChargeHistory> {
    zruntime::block_on(async {
        let Some(conn) = dbus::connect(bus).await else {
            return Vec::new();
        };
        let paths: Vec<OwnedObjectPath> =
            dbus::call_quick(&conn, UPOWER, UPOWER_PATH, UPOWER, "EnumerateDevices", &())
                .await
                .unwrap_or_default();
        let mut history = Vec::new();
        for path in paths {
            let path = path.as_str();
            let Ok(props) = dbus::get_all(&conn, UPOWER, path, UPOWER_DEVICE).await else {
                continue;
            };
            if props.u32("Type") != 2
                || !props.bool("PowerSupply")
                || !props.bool("IsPresent")
                || !props.bool("HasHistory")
            {
                continue;
            }
            let readings: Vec<(u32, f64, u32)> = dbus::call_quick(
                &conn,
                UPOWER,
                path,
                UPOWER_DEVICE,
                "GetHistory",
                &("charge", 86400u32, 96u32),
            )
            .await
            .unwrap_or_default();
            let mut samples: Vec<_> = readings
                .into_iter()
                .filter(|(time, level, state)| {
                    *time > 0 && *state != 0 && (0.0..=100.0).contains(level)
                })
                .map(|(time, level, _)| (time, level))
                .collect();
            samples.sort_by_key(|s| s.0);
            samples.dedup_by_key(|s| s.0);
            if !samples.is_empty() {
                let name = props
                    .str("NativePath")
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| path.rsplit('/').next().unwrap_or_default().into());
                history.push(ChargeHistory { name, samples });
            }
        }
        history
    })
}

/// Builds the battery from the DisplayDevice properties.
pub(crate) fn battery_from(props: &Props) -> Option<Battery> {
    // Type 2 is battery; a DisplayDevice without battery reports 0 and
    // IsPresent false.
    if !props.bool("IsPresent") || props.u32("Type") != 2 {
        return None;
    }
    let secs = |key| {
        props
            .i64(key)
            .filter(|s| *s > 0)
            .map(|s| Duration::from_secs(s.unsigned_abs()))
    };
    Some(Battery {
        percentage: props.f64("Percentage").unwrap_or(0.0),
        state: BatteryState::from_upower(props.u32("State")),
        time_to_empty: secs("TimeToEmpty"),
        time_to_full: secs("TimeToFull"),
        icon_name: props.string("IconName"),
        warning: WarningLevel::from_upower(props.u32("WarningLevel")),
    })
}

/// The battery of a connected device; `None` for what powers the machine.
fn device_from(id: &str, props: &Props) -> Option<DeviceBattery> {
    // Types 1 to 3 are line power, batteries of the machine and a UPS.
    let kind = props.u32("Type");
    if props.bool("PowerSupply") || kind <= 3 || !props.bool("IsPresent") {
        return None;
    }
    Some(DeviceBattery {
        id: id.to_owned(),
        name: props.string("Model").trim().to_owned(),
        kind: DeviceKind::from_upower(kind),
        percentage: props.f64("Percentage")?,
        state: BatteryState::from_upower(props.u32("State")),
        warning: WarningLevel::from_upower(props.u32("WarningLevel")),
    })
}

async fn watch_upower(
    conn: Connection,
    owner: String,
    state: Arc<StateCell<PowerState>>,
) -> zbus::Result<()> {
    let mut signals = dbus::signals_from(&conn, &owner).await?;
    let mut daemon = dbus::get_all(&conn, UPOWER, UPOWER_PATH, UPOWER).await?;
    let mut display = dbus::get_all(&conn, UPOWER, DISPLAY_DEVICE, UPOWER_DEVICE).await?;
    let mut devices: BTreeMap<String, Props> = BTreeMap::new();
    let apply = |daemon: &Props, display: &Props, devices: &BTreeMap<String, Props>| {
        let mut list: Vec<DeviceBattery> = devices
            .iter()
            .filter_map(|(path, props)| device_from(path, props))
            .collect();
        list.sort_by_key(|d| d.name.to_lowercase());
        state.update(|s| {
            s.upower = Availability::Available;
            s.on_battery = daemon.bool("OnBattery");
            s.lid_closed = daemon
                .bool("LidIsPresent")
                .then(|| daemon.bool("LidIsClosed"));
            s.battery = battery_from(display).or_else(|| {
                devices
                    .values()
                    .filter(|props| props.bool("PowerSupply"))
                    .find_map(battery_from)
            });
            s.devices = list;
        })
    };
    apply(&daemon, &display, &devices);
    // Devices are an extra: without them the battery still shows.
    let paths: Vec<OwnedObjectPath> =
        dbus::call(&conn, UPOWER, UPOWER_PATH, UPOWER, "EnumerateDevices", &())
            .await
            .unwrap_or_default();
    for path in paths {
        if let Ok(props) = dbus::get_all(&conn, UPOWER, path.as_str(), UPOWER_DEVICE).await {
            devices.insert(path.as_str().to_owned(), props);
        }
    }
    apply(&daemon, &display, &devices);
    while let Some(msg) = signals.next().await {
        let msg = msg?;
        let Some((iface, member, path)) = dbus::signal_parts(&msg) else {
            continue;
        };
        if iface == UPOWER && (member == "DeviceAdded" || member == "DeviceRemoved") {
            let Ok(device) = msg.body().deserialize::<OwnedObjectPath>() else {
                continue;
            };
            devices.remove(device.as_str());
            if member == "DeviceAdded" {
                let read = dbus::get_all(&conn, UPOWER, device.as_str(), UPOWER_DEVICE).await;
                if let Ok(props) = read {
                    devices.insert(device.as_str().to_owned(), props);
                }
            }
            apply(&daemon, &display, &devices);
            continue;
        }
        if iface != dbus::PROPS_IFACE || member != "PropertiesChanged" {
            continue;
        }
        type Changed = (String, HashMap<String, OwnedVariant>, Vec<String>);
        let Ok((target, changed, invalidated)) = msg.body().deserialize::<Changed>() else {
            continue;
        };
        if path == UPOWER_PATH && target == UPOWER {
            daemon.merge(changed, &invalidated);
        } else if path == DISPLAY_DEVICE && target == UPOWER_DEVICE {
            display.merge(changed, &invalidated);
        } else if let Some(props) = devices.get_mut(&path).filter(|_| target == UPOWER_DEVICE) {
            props.merge(changed, &invalidated);
        } else {
            continue;
        }
        apply(&daemon, &display, &devices);
    }
    Ok(())
}

pub(crate) fn profiles_from(props: &Props) -> (Option<PowerProfile>, Vec<PowerProfile>, String) {
    let active = props
        .str("ActiveProfile")
        .map(|p| PowerProfile::from_name(&p));
    let list = props
        .get("Profiles")
        .map(dbus::v_array)
        .unwrap_or_default()
        .iter()
        .filter_map(|entry| {
            dbus::v_dict(entry)
                .into_iter()
                .find(|(k, _)| k == "Profile")
                .and_then(|(_, v)| dbus::v_str(v))
        })
        .map(|p| PowerProfile::from_name(&p))
        .collect();
    (active, list, props.string("PerformanceDegraded"))
}

async fn watch_profiles(
    conn: Connection,
    name: &'static str,
    owner: String,
    state: Arc<StateCell<PowerState>>,
) -> zbus::Result<()> {
    let path = profiles_path(name);
    let mut signals = dbus::signals_from(&conn, &owner).await?;
    let mut props = dbus::get_all(&conn, name, path, name).await?;
    let apply = |props: &Props| {
        let (active, list, degraded) = profiles_from(props);
        state.update(|s| {
            s.profiles = Availability::Available;
            s.active_profile = active;
            s.available_profiles = list;
            s.performance_degraded = degraded;
        })
    };
    apply(&props);
    while let Some(msg) = signals.next().await {
        let msg = msg?;
        let Some((iface, member, sig_path)) = dbus::signal_parts(&msg) else {
            continue;
        };
        if iface != dbus::PROPS_IFACE || member != "PropertiesChanged" || sig_path != path {
            continue;
        }
        type Changed = (String, HashMap<String, OwnedVariant>, Vec<String>);
        if let Ok((_, changed, invalidated)) = msg.body().deserialize::<Changed>() {
            props.merge(changed, &invalidated);
            apply(&props);
        }
    }
    Ok(())
}

async fn query_capabilities(conn: &Connection) -> Capabilities {
    let ask = |method: &'static str| async move {
        dbus::call::<_, String>(conn, LOGIN, LOGIN_PATH, MANAGER, method, &())
            .await
            .map(|s| CanDo::from_logind(&s))
            .unwrap_or_default()
    };
    Capabilities {
        suspend: ask("CanSuspend").await,
        hibernate: ask("CanHibernate").await,
        hybrid_sleep: ask("CanHybridSleep").await,
        suspend_then_hibernate: ask("CanSuspendThenHibernate").await,
        power_off: ask("CanPowerOff").await,
        reboot: ask("CanReboot").await,
    }
}

async fn list_inhibitors(conn: &Connection) -> Vec<Inhibitor> {
    type Row = (String, String, String, String, u32, u32);
    match dbus::call::<_, Vec<Row>>(conn, LOGIN, LOGIN_PATH, MANAGER, "ListInhibitors", &()).await {
        Ok(rows) => rows
            .into_iter()
            .map(|(what, who, why, mode, uid, pid)| Inhibitor {
                what,
                who,
                why,
                mode,
                uid,
                pid,
            })
            .collect(),
        Err(e) => {
            tracing::debug!(error = %e, "ListInhibitors failed");
            Vec::new()
        }
    }
}

/// Finds the logind session of this process: `XDG_SESSION_ID` if set,
/// otherwise the session of our PID, otherwise the user's display session.
pub(crate) async fn session_path(conn: &Connection) -> Option<String> {
    if let Ok(id) = std::env::var("XDG_SESSION_ID") {
        if let Ok(p) = dbus::call::<_, zbus::OwnedObjectPath>(
            conn,
            LOGIN,
            LOGIN_PATH,
            MANAGER,
            "GetSession",
            &id,
        )
        .await
        {
            return Some(p.as_str().to_owned());
        }
    }
    let pid = std::process::id();
    if let Ok(p) = dbus::call::<_, zbus::OwnedObjectPath>(
        conn,
        LOGIN,
        LOGIN_PATH,
        MANAGER,
        "GetSessionByPID",
        &pid,
    )
    .await
    {
        return Some(p.as_str().to_owned());
    }
    let uid = rustix::process::getuid().as_raw();
    let user: zbus::OwnedObjectPath = dbus::call(conn, LOGIN, LOGIN_PATH, MANAGER, "GetUser", &uid)
        .await
        .ok()?;
    let props = dbus::get_all(conn, LOGIN, user.as_str(), "org.freedesktop.login1.User")
        .await
        .ok()?;
    props
        .get("Display")
        .map(dbus::v_fields)
        .and_then(|f| f.get(1).and_then(dbus::v_str))
        .filter(|p| p != "/")
}

async fn watch_logind(
    conn: Connection,
    owner: String,
    state: Arc<StateCell<PowerState>>,
) -> zbus::Result<()> {
    let mut signals = dbus::signals_from(&conn, &owner).await?;
    let session = session_path(&conn).await;
    let can = query_capabilities(&conn).await;
    let inhibitors = list_inhibitors(&conn).await;
    let mut session_props = match &session {
        Some(p) => dbus::get_all(&conn, LOGIN, p, SESSION)
            .await
            .unwrap_or_default(),
        None => Props::default(),
    };
    let apply_session = |s: &mut PowerState, props: &Props| {
        s.session_active = props.bool("Active");
        s.session_locked = props.bool("LockedHint");
        s.idle_hint = props.bool("IdleHint");
    };
    tracing::debug!(?session, ?can, "logind ready");
    state.update(|s| {
        s.logind = Availability::Available;
        s.can = can;
        s.session_path = session.clone();
        s.inhibitors = inhibitors;
        // Together with the path: nobody may see a session without its state.
        apply_session(s, &session_props);
    });
    while let Some(msg) = signals.next().await {
        let msg = msg?;
        let Some((iface, member, path)) = dbus::signal_parts(&msg) else {
            continue;
        };
        match (iface.as_str(), member.as_str()) {
            (MANAGER, "PrepareForSleep") => {
                let going = msg.body().deserialize::<bool>().unwrap_or(false);
                state.update(|s| s.preparing_for_sleep = going);
                state.send(Event::Power(PowerEvent::PrepareForSleep(going)));
            }
            (MANAGER, "PrepareForShutdown") => {
                let going = msg.body().deserialize::<bool>().unwrap_or(false);
                state.send(Event::Power(PowerEvent::PrepareForShutdown(going)));
            }
            (SESSION, "Lock") if Some(&path) == session.as_ref() => {
                state.send(Event::Power(PowerEvent::Lock));
            }
            (SESSION, "Unlock") if Some(&path) == session.as_ref() => {
                state.send(Event::Power(PowerEvent::Unlock));
            }
            (dbus::PROPS_IFACE, "PropertiesChanged") => {
                type Changed = (String, HashMap<String, OwnedVariant>, Vec<String>);
                let Ok((target, changed, invalidated)) = msg.body().deserialize::<Changed>() else {
                    continue;
                };
                if target == SESSION && Some(&path) == session.as_ref() {
                    session_props.merge(changed, &invalidated);
                    state.update(|s| apply_session(s, &session_props));
                } else if target == MANAGER
                    && (changed.contains_key("BlockInhibited")
                        || changed.contains_key("DelayInhibited"))
                {
                    let list = list_inhibitors(&conn).await;
                    state.update(|s| s.inhibitors = list);
                }
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::OwnedVariant;

    fn props(pairs: Vec<(&str, Variant<'static>)>) -> Props {
        Props(
            pairs
                .into_iter()
                .filter_map(|(k, v)| OwnedVariant::try_from(v).ok().map(|v| (k.to_owned(), v)))
                .collect(),
        )
    }

    #[test]
    fn battery_needs_present_battery() {
        let p = props(vec![
            ("IsPresent", Variant::from(false)),
            ("Type", Variant::from(2u32)),
        ]);
        assert_eq!(battery_from(&p), None);
        let p = props(vec![
            ("IsPresent", Variant::from(true)),
            ("Type", Variant::from(2u32)),
            ("Percentage", Variant::from(42.5f64)),
            ("State", Variant::from(2u32)),
            ("TimeToEmpty", Variant::from(3600i64)),
            ("TimeToFull", Variant::from(0i64)),
            ("IconName", Variant::from("battery-good-symbolic")),
            ("WarningLevel", Variant::from(3u32)),
        ]);
        let b = battery_from(&p);
        assert_eq!(
            b,
            Some(Battery {
                percentage: 42.5,
                state: BatteryState::Discharging,
                time_to_empty: Some(Duration::from_secs(3600)),
                time_to_full: None,
                icon_name: "battery-good-symbolic".into(),
                warning: WarningLevel::Low,
            })
        );
    }

    #[test]
    fn can_do_parsing() {
        assert_eq!(CanDo::from_logind("yes"), CanDo::Yes);
        assert_eq!(CanDo::from_logind("challenge"), CanDo::Challenge);
        assert_eq!(CanDo::from_logind("na"), CanDo::NotApplicable);
        assert_eq!(CanDo::from_logind("??"), CanDo::Unknown);
        assert!(CanDo::Challenge.is_possible());
        assert!(!CanDo::No.is_possible());
    }

    #[test]
    fn profile_names_round_trip() {
        for name in ["power-saver", "balanced", "performance", "quiet"] {
            assert_eq!(PowerProfile::from_name(name).name(), name);
        }
    }
}
