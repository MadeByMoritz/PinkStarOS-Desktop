// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Bluetooth module against a mock BlueZ.

mod common;

use common::*;
use pinkstar_system::{
    bluetooth::{AgentReply, AgentRequestKind, BluetoothEvent, DeviceKind},
    Availability, Event, System,
};
use zbus::{interface, message::Header, object_server::SignalEmitter, OwnedObjectPath};

const HCI: &str = "/org/bluez/hci0";
const DEV: &str = "/org/bluez/hci0/dev_11_22_33_44_55_66";

struct Adapter {
    powered: bool,
    calls: Calls,
}

#[interface(name = "org.bluez.Adapter1")]
impl Adapter {
    #[zbus(property)]
    fn address(&self) -> String {
        "00:11:22:33:44:55".into()
    }
    #[zbus(property)]
    fn alias(&self) -> String {
        "laptop".into()
    }
    #[zbus(property)]
    fn powered(&self) -> bool {
        self.powered
    }
    #[zbus(property)]
    async fn set_powered(&mut self, on: bool, #[zbus(signal_emitter)] e: SignalEmitter<'_>) {
        self.powered = on;
        let _ = self.powered_changed(&e).await;
    }
    #[zbus(property)]
    fn discovering(&self) -> bool {
        false
    }
    fn start_discovery(&self) {
        record(&self.calls, "StartDiscovery");
    }
    fn remove_device(&self, dev: OwnedObjectPath) {
        record(&self.calls, format!("RemoveDevice {}", dev.as_str()));
    }
}

struct Device {
    connected: bool,
    calls: Calls,
}

#[interface(name = "org.bluez.Device1")]
impl Device {
    #[zbus(property)]
    fn address(&self) -> String {
        "11:22:33:44:55:66".into()
    }
    #[zbus(property)]
    fn alias(&self) -> String {
        "Headphones".into()
    }
    #[zbus(property)]
    fn icon(&self) -> String {
        "audio-headphones".into()
    }
    #[zbus(property)]
    fn adapter(&self) -> OwnedObjectPath {
        OwnedObjectPath::try_from(HCI).unwrap_or_else(|e| panic!("{e}"))
    }
    #[zbus(property)]
    fn paired(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn connected(&self) -> bool {
        self.connected
    }
    #[zbus(property, name = "RSSI")]
    fn rssi(&self) -> i16 {
        -60
    }
    async fn connect(&mut self, #[zbus(signal_emitter)] e: SignalEmitter<'_>) {
        record(&self.calls, "Connect");
        self.connected = true;
        let _ = self.connected_changed(&e).await;
    }
}

struct Battery;

#[interface(name = "org.bluez.Battery1")]
impl Battery {
    #[zbus(property)]
    fn percentage(&self) -> u8 {
        64
    }
}

struct AgentManager {
    calls: Calls,
}

#[interface(name = "org.bluez.AgentManager1")]
impl AgentManager {
    fn register_agent(
        &self,
        #[zbus(header)] h: Header<'_>,
        path: OwnedObjectPath,
        capability: String,
    ) {
        let sender = h.sender().map(|s| s.to_string()).unwrap_or_default();
        record(&self.calls, format!("RegisterAgent {capability}"));
        record(&self.calls, format!("agent={sender}{}", path.as_str()));
    }
    fn request_default_agent(&self, _path: OwnedObjectPath) {
        record(&self.calls, "RequestDefaultAgent");
    }
}

#[test]
fn bluetooth_devices_actions_and_agent() {
    let Some(bus) = TestBus::start() else { return };
    let calls = calls();
    let (sys, rx) = System::start(pinkstar_system::Config {
        bluetooth: true,
        ..bus.config()
    })
    .unwrap_or_else(|e| panic!("{e}"));
    let bt = sys.bluetooth();
    assert_eq!(bt.state().available, Availability::Unavailable);

    let address = bus.address.clone();
    let c = calls.clone();
    let mock = Mock::start(move || async move {
        let conn = connect(&address).await;
        let s = conn.object_server();
        s.at("/", zbus::fdo::ObjectManager).await.ok();
        s.at("/org/bluez", AgentManager { calls: c.clone() })
            .await
            .ok();
        s.at(
            HCI,
            Adapter {
                powered: false,
                calls: c.clone(),
            },
        )
        .await
        .ok();
        s.at(
            DEV,
            Device {
                connected: false,
                calls: c,
            },
        )
        .await
        .ok();
        s.at(DEV, Battery).await.ok();
        conn.request_name("org.bluez")
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        conn
    });
    wait_until(&rx, "bluez", || {
        bt.state().available.is_available() && !bt.state().devices.is_empty()
    });
    let s = bt.state();
    assert!(!s.powered());
    let d = &s.devices[0];
    assert_eq!(d.name, "Headphones");
    assert_eq!(d.kind, DeviceKind::Audio);
    assert_eq!(d.battery, Some(64));
    assert_eq!(d.rssi, Some(-60));
    assert!(d.paired && !d.connected);

    assert_eq!(action_result(&rx, bt.set_powered(HCI, true)), Ok(()));
    wait_until(&rx, "powered", || bt.state().powered());
    assert_eq!(action_result(&rx, bt.connect(DEV)), Ok(()));
    wait_until(&rx, "connected", || {
        bt.state().devices.first().is_some_and(|d| d.connected)
    });
    assert_eq!(action_result(&rx, bt.start_discovery(HCI)), Ok(()));
    assert!(has_call(&calls, "StartDiscovery"));
    assert_eq!(action_result(&rx, bt.remove(DEV)), Ok(()));
    assert!(has_call(&calls, &format!("RemoveDevice {DEV}")));

    assert_eq!(action_result(&rx, bt.register_agent()), Ok(()));
    assert!(
        has_call(&calls, "RegisterAgent KeyboardDisplay")
            && has_call(&calls, "RequestDefaultAgent")
    );
    let agent = calls
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .find_map(|c| c.strip_prefix("agent=").map(str::to_owned))
        .unwrap_or_default();
    let (agent_bus, agent_path) = agent.split_at(agent.find('/').unwrap_or(0));
    let (agent_bus, agent_path) = (agent_bus.to_owned(), agent_path.to_owned());
    let address = bus.address.clone();
    let confirm = std::thread::spawn(move || {
        zbus::block_on(async move {
            let conn = connect(&address).await;
            let dev = OwnedObjectPath::try_from(DEV).unwrap_or_else(|e| panic!("{e}"));
            conn.call_method(
                Some(agent_bus.as_str()),
                agent_path.as_str(),
                Some("org.bluez.Agent1"),
                "RequestConfirmation",
                &(dev, 123456u32),
            )
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
        })
    });
    let req = wait_for(&rx, "agent request", |e| match e {
        Event::Bluetooth(BluetoothEvent::AgentRequest(r)) => Some(r.clone()),
        _ => None,
    });
    assert_eq!(req.kind, AgentRequestKind::Confirm(123456));
    assert_eq!(req.device_name, "Headphones");
    bt.agent_reply(req.id, AgentReply::Accept);
    assert_eq!(
        confirm.join().unwrap_or_else(|_| Err("thread".into())),
        Ok(())
    );

    drop(mock);
    wait_until(&rx, "bluez gone", || {
        !bt.state().available.is_available() && bt.state().devices.is_empty()
    });
}
