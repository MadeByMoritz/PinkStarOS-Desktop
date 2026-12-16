// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The network module from the command line, for tests with virtual radios:
//! `net BUS_ADDRESS COMMAND…`
//!
//! - `show`
//! - `scan`, `disconnect`, `forget SSID`
//! - `connect SSID [PASSWORD]`
//! - `login SSID IDENTITY PASSWORD DOMAIN CA_FILE`

use std::time::{Duration, Instant};

use pinkstar_system::{
    network::{CaCertificate, DeviceKind, Enterprise, Network, NetworkState},
    ActionId, Bus, Config, Event, EventReceiver, System,
};

type Failure = Box<dyn std::error::Error>;

fn show(n: &NetworkState) {
    println!(
        "available={} wifi={} state={:?}",
        n.available.is_available(),
        n.wireless_enabled,
        n.state
    );
    for d in &n.devices {
        let ip = d.ip4.as_ref().map(|i| (&i.addresses, &i.gateway));
        println!(
            "{} {:?} {:?} {:?} managed={} {ip:?}",
            d.interface, d.kind, d.state, d.manager, d.managed
        );
    }
    for w in n.wifi_networks() {
        let a = w.access_point;
        println!(
            "  {:<16} {:>3} % {:?} connected={} known={}",
            a.ssid, a.strength, a.security, a.connected, a.known
        );
    }
    for c in &n.saved_connections {
        println!("  saved {} auto={}", c.id, c.autoconnect);
    }
}

fn result(events: &EventReceiver, id: ActionId) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(90) {
        if let Some(Event::ActionFinished { id: i, result }) =
            events.recv_timeout(Duration::from_secs(1))
        {
            if i == id {
                println!("{result:?} after {} s", start.elapsed().as_secs());
                return;
            }
        }
    }
    println!("no result");
}

fn main() -> Result<(), Failure> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).map(String::as_str);
    let address = arg(0).ok_or("no bus address")?;
    let (system, events) = System::start(Config {
        system_bus: Bus::Address(address.to_owned()),
        session_bus: Bus::None,
        power: false,
        backlight: false,
        bluetooth: false,
        audio: None,
        time: false,
        notifications: None,
        tray: None,
        ..Config::default()
    })?;
    let net: &Network = system.network();
    // Long enough for the services to answer and pinkstar-netd to start.
    std::thread::sleep(Duration::from_secs(3));
    let state = net.state();
    let device = state
        .devices
        .iter()
        .find(|d| d.kind == DeviceKind::Wifi)
        .map(|d| d.path.clone())
        .unwrap_or_default();
    let network = || {
        state
            .wifi_networks()
            .into_iter()
            .map(|w| w.access_point)
            .find(|a| Some(a.ssid.as_str()) == arg(2))
            .ok_or("no such network")
    };
    let id = match arg(1).unwrap_or("show") {
        "scan" => net.request_scan(&device),
        "disconnect" => net.disconnect_device(&device),
        "forget" => {
            let saved = state
                .saved_connections
                .iter()
                .find(|c| Some(c.id.as_str()) == arg(2));
            net.delete_connection(&saved.ok_or("not saved")?.path)
        }
        "connect" => net.connect_wifi(&device, &network()?.path, arg(3).map(str::to_owned)),
        "login" => {
            let file = std::fs::read(arg(6).ok_or("no CA file")?)?;
            let login = Enterprise {
                identity: arg(3).unwrap_or_default().to_owned(),
                password: arg(4).unwrap_or_default().to_owned(),
                domain: arg(5).unwrap_or_default().to_owned(),
                ca: CaCertificate::Pem(pinkstar_system::certificate::read(&file)?.pem),
                ..Enterprise::default()
            };
            net.connect_enterprise(&device, &network()?.path, login)
        }
        _ => {
            show(&state);
            return Ok(());
        }
    };
    result(&events, id);
    std::thread::sleep(Duration::from_secs(1));
    show(&net.state());
    Ok(())
}
