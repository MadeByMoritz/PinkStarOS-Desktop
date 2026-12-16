// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Wi-Fi without NetworkManager, against mock services: ConnMan with its
//! password agent, and `pinkstar-netd`.

mod common;

use std::collections::HashMap;

use common::*;
use pinkstar_system::{
    network::{DeviceState, Enterprise, Manager, NetworkState, Security},
    Error, System,
};
use zbus::{
    interface, message::Header, object_server::SignalEmitter, OwnedObjectPath, OwnedVariant,
    Variant,
};

const HOME: &str = "/net/connman/service/wifi_020000000001_486f6d65_managed_psk";

type Props = HashMap<String, OwnedVariant>;

fn ov<'a>(v: impl Into<Variant<'a>>) -> OwnedVariant {
    OwnedVariant::try_from(v.into()).unwrap_or_else(|e| panic!("{e}"))
}

fn path(p: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(p).unwrap_or_else(|e| panic!("{e}"))
}

fn service(state: &str, known: bool) -> Props {
    let ethernet = HashMap::from([("Interface", Variant::from("wlan7"))]);
    HashMap::from([
        ("Type".to_owned(), ov("wifi")),
        ("Name".to_owned(), ov("Home")),
        ("State".to_owned(), ov(state)),
        ("Strength".to_owned(), ov(71u8)),
        ("Favorite".to_owned(), ov(known)),
        ("AutoConnect".to_owned(), ov(known)),
        ("Security".to_owned(), ov(vec!["psk"])),
        ("Ethernet".to_owned(), ov(ethernet)),
    ])
}

/// Who registered as agent: bus name and path.
type AgentSlot = std::sync::Arc<std::sync::Mutex<Option<(String, String)>>>;

struct ConnMan {
    agent: AgentSlot,
}

#[interface(name = "net.connman.Manager")]
impl ConnMan {
    fn get_services(&self) -> Vec<(OwnedObjectPath, Props)> {
        vec![(path(HOME), service("idle", false))]
    }
    fn register_agent(&self, #[zbus(header)] h: Header<'_>, agent: OwnedObjectPath) {
        let sender = h.sender().map(|s| s.to_string()).unwrap_or_default();
        *self.agent.lock().unwrap_or_else(|e| panic!("{e}")) =
            Some((sender, agent.as_str().to_owned()));
    }
    fn unregister_agent(&self, _agent: OwnedObjectPath) {
        *self.agent.lock().unwrap_or_else(|e| panic!("{e}")) = None;
    }
}

struct Service {
    agent: AgentSlot,
    calls: Calls,
}

#[interface(name = "net.connman.Service")]
impl Service {
    async fn connect(&self, #[zbus(connection)] conn: &zbus::Connection) -> zbus::fdo::Result<()> {
        let agent = self
            .agent
            .lock()
            .unwrap_or_else(|e| panic!("{e}"))
            .clone()
            .ok_or_else(|| zbus::fdo::Error::Failed("no agent".into()))?;
        let fields: Props = HashMap::from([("Passphrase".to_owned(), ov("psk"))]);
        let reply = conn
            .call_method(
                Some(agent.0.as_str()),
                agent.1.as_str(),
                Some("net.connman.Agent"),
                "RequestInput",
                &(path(HOME), fields),
            )
            .await?;
        let given: Props = reply.body().deserialize()?;
        let password = given
            .get("Passphrase")
            .and_then(|v| String::try_from(v.clone()).ok())
            .unwrap_or_default();
        record(&self.calls, format!("password {password}"));
        if password != "richtig1" {
            conn.call_method(
                Some(agent.0.as_str()),
                agent.1.as_str(),
                Some("net.connman.Agent"),
                "ReportError",
                &(path(HOME), "invalid-key"),
            )
            .await?;
            return Err(zbus::fdo::Error::Failed("aborted".into()));
        }
        conn.emit_signal(
            None::<&str>,
            HOME,
            "net.connman.Service",
            "PropertyChanged",
            &("State", Variant::from("online")),
        )
        .await?;
        Ok(())
    }
}

fn network(state: &NetworkState) -> Option<pinkstar_system::network::AccessPoint> {
    state
        .wifi_networks()
        .into_iter()
        .next()
        .map(|w| w.access_point)
}

fn start(bus: &TestBus) -> (System, pinkstar_system::EventReceiver) {
    System::start(pinkstar_system::Config {
        network: true,
        ..bus.config()
    })
    .unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn connman_connects_with_a_password() {
    let Some(bus) = TestBus::start() else { return };
    let calls = calls();
    let (sys, rx) = start(&bus);
    let net = sys.network();
    assert!(!net.state().available.is_available());

    let (address, c) = (bus.address.clone(), calls.clone());
    let _mock = Mock::start(move || async move {
        let conn = connect(&address).await;
        let agent = AgentSlot::default();
        let s = conn.object_server();
        s.at(
            "/",
            ConnMan {
                agent: agent.clone(),
            },
        )
        .await
        .ok();
        s.at(HOME, Service { agent, calls: c }).await.ok();
        conn.request_name("net.connman")
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        conn
    });
    wait_until(&rx, "services", || network(&net.state()).is_some());
    let state = net.state();
    assert!(state.available.is_available());
    let device = &state.devices[0];
    assert_eq!(
        (device.interface.as_str(), device.manager),
        ("wlan7", Manager::ConnMan)
    );
    let ap = network(&state).unwrap_or_default();
    assert_eq!(ap.ssid_bytes, b"Home");
    assert_eq!((ap.strength, ap.security), (71, Security::WpaPersonal));
    assert!(!ap.known && !ap.connected);

    let connect = |password: &str| net.connect_wifi(&device.path, &ap.path, Some(password.into()));
    assert_eq!(
        action_result(&rx, connect("falsch12")),
        Err(Error::WrongPassword)
    );
    assert_eq!(action_result(&rx, connect("richtig1")), Ok(()));
    wait_until(&rx, "connected", || {
        network(&net.state()).is_some_and(|a| a.connected)
    });
    assert_eq!(net.state().devices[0].state, DeviceState::Activated);
    assert!(has_call(&calls, "password falsch12") && has_call(&calls, "password richtig1"));
}

struct Netd {
    calls: Calls,
}

const NETD_STATE: &str = r#"{"interfaces":[{"name":"wlan7","address":"02:aa","link":"LINK","bssid":"02:01","saves":true,"saved":[],"access_points":[{"bssid":"02:01","ssid":[69,68,85],"frequency":2412,"strength":60,"security":"enterprise"}]}]}"#;

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.pinkstaros.Net.Error")]
enum NetdError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Certificate(String),
}

#[interface(name = "org.pinkstaros.Net1")]
impl Netd {
    fn get_state(&self) -> String {
        NETD_STATE.replace("LINK", "disconnected")
    }
    async fn connect(
        &self,
        interface: String,
        ssid: Vec<u8>,
        security: String,
        options: HashMap<String, String>,
        #[zbus(signal_emitter)] e: SignalEmitter<'_>,
    ) -> Result<(), NetdError> {
        let get = |k: &str| options.get(k).cloned().unwrap_or_default();
        record(
            &self.calls,
            format!(
                "{interface} {} {security} {} {}",
                String::from_utf8_lossy(&ssid),
                get("eap"),
                get("identity")
            ),
        );
        if get("domain").is_empty() {
            return Err(NetdError::Certificate("Domain suffix mismatch".into()));
        }
        Self::changed(&e, &NETD_STATE.replace("LINK", "connected")).await?;
        Ok(())
    }
    #[zbus(signal)]
    async fn changed(e: &SignalEmitter<'_>, state: &str) -> zbus::Result<()>;
}

#[test]
fn netd_connects_to_an_enterprise_network() {
    let Some(bus) = TestBus::start() else { return };
    let calls = calls();
    let (address, c) = (bus.address.clone(), calls.clone());
    let _mock = Mock::start(move || async move {
        let conn = connect(&address).await;
        conn.object_server()
            .at("/org/pinkstaros/Net", Netd { calls: c })
            .await
            .ok();
        conn.request_name("org.pinkstaros.Net")
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        conn
    });
    let (sys, rx) = start(&bus);
    let net = sys.network();
    wait_until(&rx, "netd", || network(&net.state()).is_some());
    let state = net.state();
    let device = &state.devices[0];
    assert_eq!(device.manager, Manager::Supplicant { saves: true });
    let ap = network(&state).unwrap_or_default();
    let mut login = Enterprise {
        identity: "example.name@edu.pinkstaros.local".into(),
        password: "geheim".into(),
        ..Enterprise::default()
    };
    assert_eq!(
        action_result(
            &rx,
            net.connect_enterprise(&device.path, &ap.path, login.clone())
        ),
        Err(Error::Certificate("Domain suffix mismatch".into()))
    );
    login.domain = "schule.pinkstaros.local".into();
    assert_eq!(
        action_result(&rx, net.connect_enterprise(&device.path, &ap.path, login)),
        Ok(())
    );
    wait_until(&rx, "connected", || {
        network(&net.state()).is_some_and(|a| a.connected)
    });
    assert!(has_call(
        &calls,
        "wlan7 EDU enterprise peap example.name@edu.pinkstaros.local"
    ));
}
