// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Network module against a mock NetworkManager. Writing actions are only
//! ever exercised here, never against the real system.

mod common;

use std::collections::HashMap;

use common::*;
use pinkstar_system::{
    network::{Connectivity, DeviceKind, NetworkEvent, NmState, Security},
    Availability, Event, System,
};
use zbus::{interface, message::Header, ObjectServer, OwnedObjectPath, OwnedVariant, Variant};

fn p(s: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(s).unwrap_or_else(|e| panic!("{e}"))
}

fn ov<'a>(v: impl Into<Variant<'a>>) -> OwnedVariant {
    OwnedVariant::try_from(v.into()).unwrap_or_else(|e| panic!("{e}"))
}

const NM: &str = "/org/freedesktop/NetworkManager";
const DEV: &str = "/org/freedesktop/NetworkManager/Devices/1";
const AC: &str = "/org/freedesktop/NetworkManager/ActiveConnection/1";
const SAVED: &str = "/org/freedesktop/NetworkManager/Settings/1";

type Settings = HashMap<String, HashMap<String, OwnedVariant>>;

struct Manager {
    calls: Calls,
    wireless: bool,
}

#[interface(name = "org.freedesktop.NetworkManager")]
impl Manager {
    #[zbus(property)]
    fn state(&self) -> u32 {
        70
    }
    #[zbus(property)]
    fn connectivity(&self) -> u32 {
        4
    }
    #[zbus(property)]
    fn networking_enabled(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn wireless_enabled(&self) -> bool {
        self.wireless
    }
    #[zbus(property)]
    async fn set_wireless_enabled(&mut self, on: bool) {
        record(&self.calls, format!("WirelessEnabled {on}"));
        self.wireless = on;
    }
    #[zbus(property)]
    fn wireless_hardware_enabled(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn wwan_enabled(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn set_wwan_enabled(&mut self, on: bool) {
        record(&self.calls, format!("WwanEnabled {on}"));
    }
    #[zbus(property)]
    fn primary_connection(&self) -> OwnedObjectPath {
        p(AC)
    }
    #[zbus(property)]
    fn active_connections(&self) -> Vec<OwnedObjectPath> {
        vec![p(AC)]
    }
    #[zbus(property)]
    fn devices(&self) -> Vec<OwnedObjectPath> {
        vec![p(DEV)]
    }
    fn activate_connection(
        &self,
        conn: OwnedObjectPath,
        dev: OwnedObjectPath,
        ap: OwnedObjectPath,
    ) -> OwnedObjectPath {
        record(
            &self.calls,
            format!(
                "Activate {} {} {}",
                conn.as_str(),
                dev.as_str(),
                ap.as_str()
            ),
        );
        p(AC)
    }
    fn add_and_activate_connection(
        &self,
        settings: Settings,
        dev: OwnedObjectPath,
        ap: OwnedObjectPath,
    ) -> (OwnedObjectPath, OwnedObjectPath) {
        let psk = settings
            .get("802-11-wireless-security")
            .and_then(|s| s.get("psk"))
            .and_then(|v| String::try_from(v.clone()).ok())
            .unwrap_or_default();
        let mgmt = settings
            .get("802-11-wireless-security")
            .and_then(|s| s.get("key-mgmt"))
            .and_then(|v| String::try_from(v.clone()).ok())
            .unwrap_or_default();
        record(
            &self.calls,
            format!(
                "AddAndActivate {mgmt} {psk} {} {}",
                dev.as_str(),
                ap.as_str()
            ),
        );
        (p(SAVED), p(AC))
    }
    fn deactivate_connection(&self, ac: OwnedObjectPath) {
        record(&self.calls, format!("Deactivate {}", ac.as_str()));
    }
    async fn test_add_ap(&self, #[zbus(object_server)] server: &ObjectServer, ssid: String) {
        let path = "/org/freedesktop/NetworkManager/AccessPoint/3";
        server
            .at(
                path,
                Ap {
                    ssid: ssid.into_bytes(),
                    strength: 90,
                    rsn: 0x588,
                },
            )
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        let dev = server
            .interface::<_, Wireless>(DEV)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        let mut w = dev.get_mut().await;
        w.aps.push(p(path));
        let _ = w.access_points_changed(dev.signal_emitter()).await;
    }
}

struct Device;

#[interface(name = "org.freedesktop.NetworkManager.Device")]
impl Device {
    #[zbus(property)]
    fn interface(&self) -> String {
        "wlan0".into()
    }
    #[zbus(property)]
    fn device_type(&self) -> u32 {
        2
    }
    #[zbus(property)]
    fn state(&self) -> u32 {
        100
    }
    #[zbus(property)]
    fn managed(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn active_connection(&self) -> OwnedObjectPath {
        p(AC)
    }
    #[zbus(property)]
    fn ip4_config(&self) -> OwnedObjectPath {
        p("/org/freedesktop/NetworkManager/IP4Config/1")
    }
    #[zbus(property)]
    fn ip6_config(&self) -> OwnedObjectPath {
        p("/")
    }
    #[zbus(property)]
    fn hw_address(&self) -> String {
        "02:00:00:00:00:01".into()
    }
    fn disconnect(&self) {}
}

struct Wireless {
    calls: Calls,
    aps: Vec<OwnedObjectPath>,
}

#[interface(name = "org.freedesktop.NetworkManager.Device.Wireless")]
impl Wireless {
    #[zbus(property)]
    fn access_points(&self) -> Vec<OwnedObjectPath> {
        self.aps.clone()
    }
    #[zbus(property)]
    fn active_access_point(&self) -> OwnedObjectPath {
        p("/org/freedesktop/NetworkManager/AccessPoint/1")
    }
    #[zbus(property)]
    fn bitrate(&self) -> u32 {
        144_000
    }
    #[zbus(property)]
    fn last_scan(&self) -> i64 {
        1234
    }
    fn request_scan(&self, _options: HashMap<String, OwnedVariant>) {
        record(&self.calls, "RequestScan");
    }
}

struct Ap {
    ssid: Vec<u8>,
    strength: u8,
    rsn: u32,
}

#[interface(name = "org.freedesktop.NetworkManager.AccessPoint")]
impl Ap {
    #[zbus(property)]
    fn ssid(&self) -> Vec<u8> {
        self.ssid.clone()
    }
    #[zbus(property)]
    fn strength(&self) -> u8 {
        self.strength
    }
    #[zbus(property)]
    fn flags(&self) -> u32 {
        u32::from(self.rsn != 0)
    }
    #[zbus(property)]
    fn wpa_flags(&self) -> u32 {
        0
    }
    #[zbus(property)]
    fn rsn_flags(&self) -> u32 {
        self.rsn
    }
    #[zbus(property)]
    fn frequency(&self) -> u32 {
        2412
    }
    #[zbus(property)]
    fn hw_address(&self) -> String {
        "AA:BB:CC:DD:EE:FF".into()
    }
}

struct Active;

#[interface(name = "org.freedesktop.NetworkManager.Connection.Active")]
impl Active {
    #[zbus(property)]
    fn connection(&self) -> OwnedObjectPath {
        p(SAVED)
    }
    #[zbus(property)]
    fn id(&self) -> String {
        "home".into()
    }
    #[zbus(property)]
    fn uuid(&self) -> String {
        "1111".into()
    }
    #[zbus(property, name = "Type")]
    fn kind(&self) -> String {
        "802-11-wireless".into()
    }
    #[zbus(property)]
    fn state(&self) -> u32 {
        2
    }
    #[zbus(property)]
    fn default(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn vpn(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn devices(&self) -> Vec<OwnedObjectPath> {
        vec![p(DEV)]
    }
}

struct Ip4;

#[interface(name = "org.freedesktop.NetworkManager.IP4Config")]
impl Ip4 {
    #[zbus(property)]
    fn address_data(&self) -> Vec<HashMap<String, OwnedVariant>> {
        vec![HashMap::from([
            ("address".to_owned(), ov("192.168.1.5")),
            ("prefix".to_owned(), ov(24u32)),
        ])]
    }
    #[zbus(property)]
    fn gateway(&self) -> String {
        "192.168.1.1".into()
    }
    #[zbus(property)]
    fn nameserver_data(&self) -> Vec<HashMap<String, OwnedVariant>> {
        vec![HashMap::from([("address".to_owned(), ov("192.168.1.1"))])]
    }
}

struct SettingsRoot;

#[interface(name = "org.freedesktop.NetworkManager.Settings")]
impl SettingsRoot {
    fn list_connections(&self) -> Vec<OwnedObjectPath> {
        vec![p(SAVED)]
    }
}

struct Saved {
    calls: Calls,
}

#[interface(name = "org.freedesktop.NetworkManager.Settings.Connection")]
impl Saved {
    fn get_settings(&self) -> Settings {
        HashMap::from([
            (
                "connection".to_owned(),
                HashMap::from([
                    ("id".to_owned(), ov("home")),
                    ("uuid".to_owned(), ov("1111")),
                    ("type".to_owned(), ov("802-11-wireless")),
                ]),
            ),
            (
                "802-11-wireless".to_owned(),
                HashMap::from([("ssid".to_owned(), ov(b"home".to_vec()))]),
            ),
        ])
    }
    fn delete(&self) {
        record(&self.calls, "Delete");
    }
}

struct AgentManager {
    calls: Calls,
}

#[interface(name = "org.freedesktop.NetworkManager.AgentManager")]
impl AgentManager {
    fn register(&self, #[zbus(header)] h: Header<'_>, identifier: String) {
        let sender = h.sender().map(|s| s.to_string()).unwrap_or_default();
        record(&self.calls, format!("Register {identifier}"));
        record(&self.calls, format!("agent={sender}"));
    }
}

fn start_nm(address: &str, calls: &Calls) -> Mock {
    let address = address.to_owned();
    let calls = calls.clone();
    Mock::start(move || async move {
        let conn = connect(&address).await;
        let s = conn.object_server();
        s.at("/org/freedesktop", zbus::fdo::ObjectManager)
            .await
            .ok();
        s.at(
            NM,
            Manager {
                calls: calls.clone(),
                wireless: true,
            },
        )
        .await
        .ok();
        s.at(DEV, Device).await.ok();
        s.at(
            DEV,
            Wireless {
                calls: calls.clone(),
                aps: vec![
                    p("/org/freedesktop/NetworkManager/AccessPoint/1"),
                    p("/org/freedesktop/NetworkManager/AccessPoint/2"),
                ],
            },
        )
        .await
        .ok();
        s.at(
            "/org/freedesktop/NetworkManager/AccessPoint/1",
            Ap {
                ssid: b"home".to_vec(),
                strength: 70,
                rsn: 0x188,
            },
        )
        .await
        .ok();
        s.at(
            "/org/freedesktop/NetworkManager/AccessPoint/2",
            Ap {
                ssid: b"cafe".to_vec(),
                strength: 40,
                rsn: 0,
            },
        )
        .await
        .ok();
        s.at(AC, Active).await.ok();
        s.at("/org/freedesktop/NetworkManager/IP4Config/1", Ip4)
            .await
            .ok();
        s.at("/org/freedesktop/NetworkManager/Settings", SettingsRoot)
            .await
            .ok();
        s.at(
            SAVED,
            Saved {
                calls: calls.clone(),
            },
        )
        .await
        .ok();
        s.at(
            "/org/freedesktop/NetworkManager/AgentManager",
            AgentManager { calls },
        )
        .await
        .ok();
        conn.request_name("org.freedesktop.NetworkManager")
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        conn
    })
}

fn agent_name(calls: &Calls) -> String {
    calls
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .find_map(|c| c.strip_prefix("agent=").map(str::to_owned))
        .unwrap_or_else(|| panic!("agent not registered"))
}

/// Calls GetSecrets on the agent like NetworkManager does; returns the
/// secrets or the D-Bus error name.
fn get_secrets(address: String, agent: String) -> std::thread::JoinHandle<Result<String, String>> {
    std::thread::spawn(move || {
        zbus::block_on(async move {
            let conn = connect(&address).await;
            let settings: Settings = HashMap::from([
                (
                    "connection".to_owned(),
                    HashMap::from([
                        ("id".to_owned(), ov("home")),
                        ("type".to_owned(), ov("802-11-wireless")),
                    ]),
                ),
                (
                    "802-11-wireless".to_owned(),
                    HashMap::from([("ssid".to_owned(), ov(b"home".to_vec()))]),
                ),
                (
                    "802-11-wireless-security".to_owned(),
                    HashMap::from([("key-mgmt".to_owned(), ov("wpa-psk"))]),
                ),
            ]);
            let reply = conn
                .call_method(
                    Some(agent.as_str()),
                    "/org/freedesktop/NetworkManager/SecretAgent",
                    Some("org.freedesktop.NetworkManager.SecretAgent"),
                    "GetSecrets",
                    &(
                        settings,
                        p(SAVED),
                        "802-11-wireless-security",
                        Vec::<String>::new(),
                        1u32,
                    ),
                )
                .await;
            match reply {
                Ok(m) => {
                    let s: Settings = m.body().deserialize().map_err(|e| e.to_string())?;
                    Ok(s.get("802-11-wireless-security")
                        .and_then(|g| g.get("psk"))
                        .and_then(|v| String::try_from(v.clone()).ok())
                        .unwrap_or_default())
                }
                Err(zbus::Error::MethodError(name, _, _)) => Err(name.to_string()),
                Err(e) => Err(e.to_string()),
            }
        })
    })
}

#[test]
fn network_snapshot_and_actions() {
    let Some(bus) = TestBus::start() else { return };
    let calls = calls();
    let _nm = start_nm(&bus.address, &calls);
    let (sys, rx) = System::start(pinkstar_system::Config {
        network: true,
        ..bus.config()
    })
    .unwrap_or_else(|e| panic!("{e}"));
    let net = sys.network();
    wait_until(&rx, "network available", || {
        let s = net.state();
        s.available == Availability::Available
            && !s.saved_connections.is_empty()
            && !s.devices.is_empty()
    });
    let s = net.state();
    assert_eq!(s.state, NmState::ConnectedGlobal);
    assert_eq!(s.connectivity, Connectivity::Full);
    assert_eq!(s.primary().map(|c| c.id.as_str()), Some("home"));
    let dev = &s.devices[0];
    assert_eq!(dev.kind, DeviceKind::Wifi);
    assert_eq!(dev.speed, 144);
    let ip4 = dev.ip4.clone().unwrap_or_else(|| panic!("no ip4"));
    assert_eq!(ip4.addresses, vec![("192.168.1.5".to_owned(), 24)]);
    assert_eq!(ip4.gateway.as_deref(), Some("192.168.1.1"));
    assert_eq!(ip4.dns, vec!["192.168.1.1".to_owned()]);
    let nets = s.wifi_networks();
    assert_eq!(nets.len(), 2);
    assert_eq!(nets[0].access_point.ssid, "home");
    assert!(nets[0].access_point.connected && nets[0].access_point.known);
    assert_eq!(nets[0].access_point.security, Security::WpaPersonal);
    assert_eq!(nets[1].access_point.security, Security::Open);
    assert!(!s.airplane_mode());

    // A new AP arrives through InterfacesAdded plus a property change.
    drive(
        &bus.address,
        "org.freedesktop.NetworkManager",
        NM,
        "org.freedesktop.NetworkManager",
        "TestAddAp",
        &"office",
    );
    wait_until(&rx, "new access point", || {
        net.state().wifi_networks().len() == 3
    });
    assert_eq!(
        net.state().wifi_networks()[1].access_point.security,
        Security::Wpa3Personal
    );

    let ap1 = "/org/freedesktop/NetworkManager/AccessPoint/1";
    let ap2 = "/org/freedesktop/NetworkManager/AccessPoint/2";
    assert_eq!(action_result(&rx, net.connect_wifi(DEV, ap1, None)), Ok(()));
    assert!(has_call(&calls, &format!("Activate {SAVED} {DEV} {ap1}")));
    assert_eq!(
        action_result(&rx, net.connect_wifi(DEV, ap1, Some("pw".into()))),
        Ok(())
    );
    assert!(has_call(
        &calls,
        &format!("AddAndActivate wpa-psk pw {DEV} {ap1}")
    ));
    assert_eq!(action_result(&rx, net.connect_wifi(DEV, ap2, None)), Ok(()));
    assert!(has_call(&calls, &format!("AddAndActivate   {DEV} {ap2}")));
    assert!(matches!(
        action_result(&rx, net.connect_wifi(DEV, "/nope", None)),
        Err(pinkstar_system::Error::InvalidArgument(_))
    ));
    assert_eq!(action_result(&rx, net.request_scan(DEV)), Ok(()));
    assert!(has_call(&calls, "RequestScan"));
    assert_eq!(action_result(&rx, net.deactivate(AC)), Ok(()));
    assert!(has_call(&calls, &format!("Deactivate {AC}")));
    assert_eq!(action_result(&rx, net.delete_connection(SAVED)), Ok(()));
    assert!(has_call(&calls, "Delete"));
    assert_eq!(action_result(&rx, net.set_airplane_mode(true)), Ok(()));
    assert!(has_call(&calls, "WirelessEnabled false") && has_call(&calls, "WwanEnabled false"));

    // Secret agent: a request is answered by the dialog ...
    assert_eq!(
        action_result(&rx, net.register_secret_agent("org.pinkstaros.test")),
        Ok(())
    );
    assert!(has_call(&calls, "Register org.pinkstaros.test"));
    let agent = agent_name(&calls);
    let pending = get_secrets(bus.address.clone(), agent.clone());
    let req = wait_for(&rx, "secret request", |e| match e {
        Event::Network(NetworkEvent::SecretsRequested(r)) => Some(r.clone()),
        _ => None,
    });
    assert_eq!(req.ssid.as_deref(), Some("home"));
    assert_eq!(req.wanted, vec!["psk".to_owned()]);
    net.provide_secrets(
        req.id,
        Some(HashMap::from([("psk".to_owned(), "hunter22".to_owned())])),
    );
    assert_eq!(
        pending.join().unwrap_or_else(|_| Err("thread".into())),
        Ok("hunter22".into())
    );

    // ... cancelled by the user ...
    let pending = get_secrets(bus.address.clone(), agent.clone());
    let req = wait_for(&rx, "secret request", |e| match e {
        Event::Network(NetworkEvent::SecretsRequested(r)) => Some(r.clone()),
        _ => None,
    });
    net.provide_secrets(req.id, None);
    assert_eq!(
        pending.join().unwrap_or_else(|_| Err("thread".into())),
        Err("org.freedesktop.NetworkManager.SecretAgent.UserCanceled".into())
    );

    // ... or withdrawn by NetworkManager.
    let pending = get_secrets(bus.address.clone(), agent.clone());
    let req = wait_for(&rx, "secret request", |e| match e {
        Event::Network(NetworkEvent::SecretsRequested(r)) => Some(r.clone()),
        _ => None,
    });
    drive(
        &bus.address,
        &agent,
        "/org/freedesktop/NetworkManager/SecretAgent",
        "org.freedesktop.NetworkManager.SecretAgent",
        "CancelGetSecrets",
        &(p(SAVED), "802-11-wireless-security"),
    );
    let cancelled = wait_for(&rx, "cancel", |e| match e {
        Event::Network(NetworkEvent::SecretsCancelled(id)) => Some(*id),
        _ => None,
    });
    assert_eq!(cancelled, req.id);
    assert!(pending
        .join()
        .unwrap_or_else(|_| Ok(String::new()))
        .is_err());
}
