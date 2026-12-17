// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Power module against mock UPower, power-profiles-daemon and logind.

mod common;

use std::collections::HashMap;

use common::*;
use orbit_system::{
    power::{BatteryState, CanDo, DeviceKind, PowerEvent, PowerProfile},
    Availability, Event, System,
};
use zbus::{interface, object_server::SignalEmitter, OwnedObjectPath, OwnedVariant, Variant};

const BAT: &str = "/org/freedesktop/UPower/devices/battery_BAT0";

struct Battery;

#[interface(name = "org.freedesktop.UPower.Device")]
impl Battery {
    #[zbus(property, name = "Type")]
    fn kind(&self) -> u32 {
        2
    }
    #[zbus(property)]
    fn is_present(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn power_supply(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn has_history(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn native_path(&self) -> String {
        "BAT0".into()
    }
    fn get_history(&self, kind: String, span: u32, resolution: u32) -> Vec<(u32, f64, u32)> {
        if kind != "charge" || span != 86400 || resolution != 96 {
            return vec![];
        }
        vec![
            (3, 43.0, 2),
            (1, 45.0, 2),
            (1, 45.0, 2),
            (2, 0.0, 0),
            (4, 101.0, 2),
        ]
    }
}

struct UPower;

const MOUSE: &str = "/org/freedesktop/UPower/devices/mouse_1";

struct Mouse;

#[interface(name = "org.freedesktop.UPower.Device")]
impl Mouse {
    #[zbus(property, name = "Type")]
    fn kind(&self) -> u32 {
        5
    }
    #[zbus(property)]
    fn is_present(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn power_supply(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn model(&self) -> String {
        "Test Mouse".into()
    }
    #[zbus(property)]
    fn percentage(&self) -> f64 {
        70.0
    }
}

#[interface(name = "org.freedesktop.UPower")]
impl UPower {
    fn enumerate_devices(&self) -> Vec<OwnedObjectPath> {
        [MOUSE, BAT]
            .into_iter()
            .map(|name| OwnedObjectPath::try_from(name).unwrap_or_else(|e| panic!("{e}")))
            .collect()
    }
    #[zbus(signal)]
    async fn device_removed(e: &SignalEmitter<'_>, path: OwnedObjectPath) -> zbus::Result<()>;
    async fn test_remove(&self, #[zbus(signal_emitter)] e: SignalEmitter<'_>) {
        let path = OwnedObjectPath::try_from(MOUSE).unwrap_or_else(|e| panic!("{e}"));
        let _ = Self::device_removed(&e, path).await;
    }
    #[zbus(property)]
    fn on_battery(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn lid_is_present(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn lid_is_closed(&self) -> bool {
        false
    }
}

struct DisplayDevice {
    percentage: f64,
}

#[interface(name = "org.freedesktop.UPower.Device")]
impl DisplayDevice {
    #[zbus(property, name = "Type")]
    fn kind(&self) -> u32 {
        2
    }
    #[zbus(property)]
    fn is_present(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn percentage(&self) -> f64 {
        self.percentage
    }
    #[zbus(property)]
    fn state(&self) -> u32 {
        2
    }
    #[zbus(property)]
    fn time_to_empty(&self) -> i64 {
        5400
    }
    #[zbus(property)]
    fn time_to_full(&self) -> i64 {
        0
    }
    #[zbus(property)]
    fn icon_name(&self) -> String {
        "battery-good-symbolic".into()
    }
    #[zbus(property)]
    fn warning_level(&self) -> u32 {
        1
    }
    async fn test_set_percentage(&mut self, #[zbus(signal_emitter)] e: SignalEmitter<'_>, p: f64) {
        self.percentage = p;
        let _ = self.percentage_changed(&e).await;
    }
}

struct Profiles {
    calls: Calls,
    active: String,
}

#[interface(name = "org.freedesktop.UPower.PowerProfiles")]
impl Profiles {
    fn hold_profile(&self, profile: String, reason: String, app: String) -> u32 {
        record(&self.calls, format!("hold {profile} {reason} {app}"));
        101
    }
    fn release_profile(&self, cookie: u32) {
        record(&self.calls, format!("release {cookie}"));
    }
    #[zbus(property)]
    fn active_profile(&self) -> String {
        self.active.clone()
    }
    #[zbus(property)]
    fn set_active_profile(&mut self, p: String) {
        self.active = p;
    }
    #[zbus(property)]
    fn profiles(&self) -> Vec<HashMap<String, OwnedVariant>> {
        ["power-saver", "balanced", "performance"]
            .iter()
            .filter_map(|p| OwnedVariant::try_from(Variant::from(*p)).ok())
            .map(|v| HashMap::from([("Profile".to_owned(), v)]))
            .collect()
    }
    #[zbus(property)]
    fn performance_degraded(&self) -> String {
        String::new()
    }
}

struct Manager {
    calls: Calls,
}

const SESSION: &str = "/org/freedesktop/login1/session/_31";

#[interface(name = "org.freedesktop.login1.Manager")]
impl Manager {
    fn can_suspend(&self) -> String {
        "yes".into()
    }
    fn can_hibernate(&self) -> String {
        "na".into()
    }
    fn can_hybrid_sleep(&self) -> String {
        "no".into()
    }
    fn can_suspend_then_hibernate(&self) -> String {
        "no".into()
    }
    fn can_power_off(&self) -> String {
        "challenge".into()
    }
    fn can_reboot(&self) -> String {
        "yes".into()
    }
    fn suspend(&self, interactive: bool) {
        record(&self.calls, format!("Suspend {interactive}"));
    }
    fn get_session(&self, _id: String) -> OwnedObjectPath {
        OwnedObjectPath::try_from(SESSION).unwrap_or_else(|e| panic!("{e}"))
    }
    #[zbus(name = "GetSessionByPID")]
    fn get_session_by_pid(&self, _pid: u32) -> OwnedObjectPath {
        OwnedObjectPath::try_from(SESSION).unwrap_or_else(|e| panic!("{e}"))
    }
    fn list_inhibitors(&self) -> Vec<(String, String, String, String, u32, u32)> {
        vec![(
            "sleep".into(),
            "Player".into(),
            "Playing".into(),
            "block".into(),
            1000,
            42,
        )]
    }
    fn inhibit(&self, what: String, _who: String, _why: String, mode: String) -> zbus::OwnedFd {
        record(&self.calls, format!("Inhibit {what} {mode}"));
        let file = std::fs::File::open("/dev/null").unwrap_or_else(|e| panic!("{e}"));
        zbus::OwnedFd::from(std::os::fd::OwnedFd::from(file))
    }
    #[zbus(property)]
    fn block_inhibited(&self) -> String {
        "sleep".into()
    }
    #[zbus(signal)]
    async fn prepare_for_sleep(e: &SignalEmitter<'_>, start: bool) -> zbus::Result<()>;
    async fn test_sleep(&self, #[zbus(signal_emitter)] e: SignalEmitter<'_>, start: bool) {
        let _ = Self::prepare_for_sleep(&e, start).await;
    }
}

struct Session {
    idle: bool,
}

#[interface(name = "org.freedesktop.login1.Session")]
impl Session {
    #[zbus(property)]
    fn active(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn idle_hint(&self) -> bool {
        self.idle
    }
    #[zbus(property)]
    fn locked_hint(&self) -> bool {
        false
    }
    async fn set_idle_hint(&mut self, #[zbus(signal_emitter)] e: SignalEmitter<'_>, idle: bool) {
        self.idle = idle;
        let _ = self.idle_hint_changed(&e).await;
    }
    async fn lock(&self, #[zbus(signal_emitter)] e: SignalEmitter<'_>) {
        let _ = Self::lock_signal(&e).await;
    }
    #[zbus(signal, name = "Lock")]
    async fn lock_signal(e: &SignalEmitter<'_>) -> zbus::Result<()>;
}

fn start_mocks(address: &str, calls: &Calls) -> Mock {
    let address = address.to_owned();
    let calls = calls.clone();
    Mock::start(move || async move {
        let conn = connect(&address).await;
        let server = conn.object_server();
        server.at("/org/freedesktop/UPower", UPower).await.ok();
        server.at(MOUSE, Mouse).await.ok();
        server.at(BAT, Battery).await.ok();
        server
            .at(
                "/org/freedesktop/UPower/devices/DisplayDevice",
                DisplayDevice { percentage: 50.0 },
            )
            .await
            .ok();
        server
            .at(
                "/org/freedesktop/UPower/PowerProfiles",
                Profiles {
                    calls: calls.clone(),
                    active: "balanced".into(),
                },
            )
            .await
            .ok();
        server
            .at("/org/freedesktop/login1", Manager { calls })
            .await
            .ok();
        server.at(SESSION, Session { idle: false }).await.ok();
        for name in [
            "org.freedesktop.UPower",
            "org.freedesktop.UPower.PowerProfiles",
            "org.freedesktop.login1",
        ] {
            conn.request_name(name)
                .await
                .unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        conn
    })
}

#[test]
fn power_follows_services() {
    let Some(bus) = TestBus::start() else { return };
    let calls = calls();
    let (sys, rx) = System::start(orbit_system::Config {
        power: true,
        ..bus.config()
    })
    .unwrap_or_else(|e| panic!("{e}"));
    let power = sys.power();
    assert_eq!(power.state().upower, Availability::Unavailable);
    assert_eq!(power.state().logind, Availability::Unavailable);

    let mock = start_mocks(&bus.address, &calls);
    wait_until(&rx, "services available", || {
        let s = power.state();
        s.upower.is_available()
            && s.logind.is_available()
            && s.profiles.is_available()
            && s.session_path.is_some()
            && s.session_active
            && !s.inhibitors.is_empty()
    });
    let s = power.state();
    let battery = s.battery.clone().unwrap_or_else(|| panic!("no battery"));
    assert_eq!(battery.percentage, 50.0);
    assert_eq!(battery.state, BatteryState::Discharging);
    assert_eq!(
        battery.time_to_empty,
        Some(std::time::Duration::from_secs(5400))
    );
    assert!(s.on_battery);
    assert_eq!(s.lid_closed, Some(false));
    assert_eq!(s.can.suspend, CanDo::Yes);
    assert_eq!(s.can.hibernate, CanDo::NotApplicable);
    assert_eq!(s.can.power_off, CanDo::Challenge);
    assert_eq!(s.active_profile, Some(PowerProfile::Balanced));
    assert_eq!(s.available_profiles.len(), 3);
    assert_eq!(s.inhibitors.len(), 1);
    assert!(s.session_active);

    drive(
        &bus.address,
        "org.freedesktop.UPower",
        "/org/freedesktop/UPower/devices/DisplayDevice",
        "org.freedesktop.UPower.Device",
        "TestSetPercentage",
        &20.0f64,
    );
    wait_until(&rx, "battery update", || {
        power.state().battery.is_some_and(|b| b.percentage == 20.0)
    });
    let devices = power.state().devices;
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].name, "Test Mouse");
    assert_eq!(devices[0].kind, DeviceKind::Mouse);
    assert_eq!(devices[0].percentage, 70.0);
    drive(
        &bus.address,
        "org.freedesktop.UPower",
        "/org/freedesktop/UPower",
        "org.freedesktop.UPower",
        "TestRemove",
        &(),
    );
    wait_until(&rx, "device gone", || power.state().devices.is_empty());

    drive(
        &bus.address,
        "org.freedesktop.login1",
        SESSION,
        "org.freedesktop.login1.Session",
        "Lock",
        &(),
    );
    wait_for(&rx, "lock signal", |e| {
        matches!(e, Event::Power(PowerEvent::Lock)).then_some(())
    });

    drive(
        &bus.address,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
        "TestSleep",
        &true,
    );
    wait_for(&rx, "prepare for sleep", |e| {
        matches!(e, Event::Power(PowerEvent::PrepareForSleep(true))).then_some(())
    });
    assert!(power.state().preparing_for_sleep);

    let id = power.set_profile(PowerProfile::PowerSaver);
    assert_eq!(action_result(&rx, id), Ok(()));
    // The mock does not emit PropertiesChanged for the setter, so read it
    // back through the bus.
    let active = zbus::block_on(async {
        let conn = connect(&bus.address).await;
        let reply = conn
            .call_method(
                Some("org.freedesktop.UPower.PowerProfiles"),
                "/org/freedesktop/UPower/PowerProfiles",
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &("org.freedesktop.UPower.PowerProfiles", "ActiveProfile"),
            )
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        let v: OwnedVariant = reply.body().deserialize().unwrap_or_else(|e| panic!("{e}"));
        String::try_from(v).unwrap_or_default()
    });
    assert_eq!(active, "power-saver");

    // Suspend only ever reaches the mock.
    let id = power.suspend();
    assert_eq!(action_result(&rx, id), Ok(()));
    assert!(has_call(&calls, "Suspend true"));

    let id = power.set_idle_hint(true);
    assert_eq!(action_result(&rx, id), Ok(()));
    wait_until(&rx, "idle hint", || power.state().idle_hint);

    let inhibit = power.inhibit("sleep", "test", "testing", "delay");
    assert_eq!(action_result(&rx, inhibit.0), Ok(()));
    assert!(has_call(&calls, "Inhibit sleep delay"));
    power.release_inhibit(inhibit);

    drop(mock);
    wait_until(&rx, "services gone", || {
        let s = power.state();
        !s.upower.is_available()
            && !s.logind.is_available()
            && !s.profiles.is_available()
            && s.battery.is_none()
    });
}

#[test]
fn no_bus_means_unavailable_without_events() {
    let (sys, rx) = System::start(orbit_system::Config {
        system_bus: orbit_system::Bus::None,
        session_bus: orbit_system::Bus::None,
        audio: None,
        backlight: false,
        ..orbit_system::Config::default()
    })
    .unwrap_or_else(|e| panic!("{e}"));
    assert!(rx
        .recv_timeout(std::time::Duration::from_millis(300))
        .is_none());
    assert_eq!(sys.power().state().upower, Availability::Unavailable);
    assert_eq!(sys.network().state().available, Availability::Unavailable);
    assert_eq!(sys.bluetooth().state().available, Availability::Unavailable);
    assert_eq!(sys.audio().state().available, Availability::Unavailable);
    let id = sys.power().suspend();
    assert_eq!(
        action_result(&rx, id),
        Err(orbit_system::Error::Unavailable)
    );
}

#[test]
fn charge_history_and_a_temporary_profile_use_the_private_bus() {
    let Some(bus) = TestBus::start() else { return };
    let calls = calls();
    let _mock = start_mocks(&bus.address, &calls);
    let history = orbit_system::power::charge_history(&bus.config().system_bus);
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].name, "BAT0");
    assert_eq!(history[0].samples, [(1, 45.0), (3, 43.0)]);
    let (sys, _events) = System::start(orbit_system::Config {
        power: true,
        ..bus.config()
    })
    .unwrap_or_else(|e| panic!("{e}"));
    let hold = sys.power().hold_saver("low".into());
    wait_call(&calls, "hold power-saver low orbit-panel");
    assert!(!has_call(&calls, "release 101"));
    drop(hold);
    wait_call(&calls, "release 101");
}
