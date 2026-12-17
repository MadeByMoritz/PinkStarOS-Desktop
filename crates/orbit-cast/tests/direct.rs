// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Wi-Fi Direct against a NetworkManager of our own on a private bus. No
//! radio takes part.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use orbit_cast::direct::Radio;
use orbit_cast::wfd;
use zbus::{interface, ObjectPath, OwnedObjectPath, OwnedVariant, Variant};

const ROOT: &str = "/org/freedesktop/NetworkManager";
const DEVICE: &str = "/org/freedesktop/NetworkManager/Devices/7";
const TV: &str = "/org/freedesktop/NetworkManager/WifiP2PPeer/1";
const PHONE: &str = "/org/freedesktop/NetworkManager/WifiP2PPeer/2";
const ACTIVE: &str = "/org/freedesktop/NetworkManager/ActiveConnection/3";
const CONFIG: &str = "/org/freedesktop/NetworkManager/IP4Config/4";
const ADDRESS: &str = "AA:BB:CC:00:11:22";

type Log = Arc<Mutex<Vec<String>>>;

fn note(log: &Log, text: String) {
    log.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(text);
}

fn path(p: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(p.to_owned()).unwrap_or_else(|e| panic!("{e}"))
}

struct Manager(Log);

#[interface(name = "org.freedesktop.NetworkManager")]
impl Manager {
    fn get_all_devices(&self) -> Vec<OwnedObjectPath> {
        vec![path(DEVICE)]
    }

    fn add_and_activate_connection2(
        &self,
        profile: HashMap<String, HashMap<String, OwnedVariant>>,
        device: ObjectPath<'_>,
        peer: ObjectPath<'_>,
        options: HashMap<String, OwnedVariant>,
    ) -> (
        OwnedObjectPath,
        OwnedObjectPath,
        HashMap<String, OwnedVariant>,
    ) {
        let text = |group: &str, key: &str| {
            let value = profile.get(group).and_then(|g| g.get(key));
            value
                .and_then(|v| v.downcast_ref::<&str>().ok())
                .unwrap_or_default()
                .to_owned()
        };
        note(
            &self.0,
            format!(
                "join {} {} {device} {peer} {}",
                text("connection", "type"),
                text("wifi-p2p", "peer"),
                options.len()
            ),
        );
        // The display comes to us once the network stands.
        std::thread::spawn(|| {
            for _ in 0..50 {
                std::thread::sleep(Duration::from_millis(100));
                if let Ok(mut s) = TcpStream::connect(("127.0.0.1", wfd::PORT)) {
                    let _ = s.write_all(b"hello");
                    return;
                }
            }
        });
        (path("/"), path(ACTIVE), HashMap::new())
    }

    fn deactivate_connection(&self, active: ObjectPath<'_>) {
        note(&self.0, format!("leave {active}"));
    }
}

struct Device;

#[interface(name = "org.freedesktop.NetworkManager.Device")]
impl Device {
    #[zbus(property)]
    fn device_type(&self) -> u32 {
        30
    }
}

struct Air(Log);

#[interface(name = "org.freedesktop.NetworkManager.Device.WifiP2P")]
impl Air {
    fn start_find(&self, options: HashMap<String, OwnedVariant>) {
        note(&self.0, format!("find {}", options.contains_key("timeout")));
    }

    fn stop_find(&self) {
        note(&self.0, "rest".into());
    }

    #[zbus(property)]
    fn peers(&self) -> Vec<OwnedObjectPath> {
        vec![path(PHONE), path(TV)]
    }
}

struct Peer {
    name: &'static str,
    address: &'static str,
    parts: Vec<u8>,
}

#[interface(name = "org.freedesktop.NetworkManager.WifiP2PPeer")]
impl Peer {
    #[zbus(property)]
    fn name(&self) -> String {
        self.name.into()
    }

    #[zbus(property)]
    fn model(&self) -> String {
        "Modell".into()
    }

    #[zbus(property)]
    fn hw_address(&self) -> String {
        self.address.into()
    }

    #[zbus(property, name = "WfdIEs")]
    fn parts(&self) -> Vec<u8> {
        self.parts.clone()
    }
}

/// Stands after it was asked twice.
struct Active(Mutex<u32>);

#[interface(name = "org.freedesktop.NetworkManager.Connection.Active")]
impl Active {
    #[zbus(property(emits_changed_signal = "false"))]
    fn state(&self) -> u32 {
        let mut asked = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        *asked += 1;
        if *asked > 2 {
            2
        } else {
            1
        }
    }

    #[zbus(property)]
    fn ip4_config(&self) -> OwnedObjectPath {
        path(CONFIG)
    }
}

struct Config;

#[interface(name = "org.freedesktop.NetworkManager.IP4Config")]
impl Config {
    #[zbus(property)]
    fn address_data(&self) -> Vec<HashMap<String, OwnedVariant>> {
        let address = OwnedVariant::try_from(Variant::from("127.0.0.1"));
        vec![HashMap::from([(
            "address".to_owned(),
            address.unwrap_or_else(|e| panic!("{e}")),
        )])]
    }
}

struct Bus(Child, String);

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn bus() -> Option<Bus> {
    let dir = std::env::temp_dir().join(format!("orbit-direct-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).ok()?;
    let mut child = Command::new("dbus-daemon")
        .args(["--session", "--nofork", "--print-address=1"])
        .arg(format!("--address=unix:path={}", dir.join("bus").display()))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut line = String::new();
    BufReader::new(child.stdout.take()?)
        .read_line(&mut line)
        .ok()?;
    Some(Bus(child, line.trim().to_owned()))
}

#[test]
fn a_display_is_found_joined_and_left() {
    let Some(bus) = bus() else {
        eprintln!("dbus-daemon is not installed, test skipped");
        return;
    };
    let log = Log::default();
    let display = vec![0, 0, 6, 0, 0x11, 0x1C, 0x44, 0, 50];
    let peer = |name, address, parts| Peer {
        name,
        address,
        parts,
    };
    let serve = async {
        zbus::connection::Builder::address(bus.1.as_str())
            .name("org.freedesktop.NetworkManager")
            .serve_at(ROOT, Manager(log.clone()))
            .serve_at(DEVICE, Device)
            .serve_at(DEVICE, Air(log.clone()))
            .serve_at(TV, peer("Wohnzimmer", ADDRESS, display))
            .serve_at(PHONE, peer("Telefon", "AA:BB:CC:00:11:33", Vec::new()))
            .serve_at(ACTIVE, Active(Mutex::new(0)))
            .serve_at(CONFIG, Config)
            .build()
            .await
    };
    let _server = zbus::block_on(serve).unwrap_or_else(|e: zbus::Error| panic!("{e}"));

    let radio = Radio::open_at(&bus.1).unwrap_or_else(|| panic!("no radio"));
    let found = radio.displays().unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(found.len(), 1, "the phone is no display: {found:?}");
    assert_eq!(found[0].1.name, "Wohnzimmer");
    let (link, stream) = radio
        .connect(ADDRESS, || false)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(stream.local_addr().map(|a| a.port()).ok(), Some(wfd::PORT));
    drop(link);
    let log = log.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(
        *log,
        [
            "find true".to_owned(),
            format!("join wifi-p2p {ADDRESS} {DEVICE} {TV} 2"),
            format!("leave {ACTIVE}"),
        ]
    );
}

#[test]
fn without_a_radio_there_is_nothing() {
    assert!(Radio::open_at("unix:path=/nonexistent/bus").is_none());
}
