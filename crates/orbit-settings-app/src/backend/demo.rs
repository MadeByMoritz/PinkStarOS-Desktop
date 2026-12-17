// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The made-up system of `--demo` and the screenshots: a notebook with an
//! external screen, a few Wi-Fi networks and Bluetooth devices. All names
//! are invented.

use std::time::Duration;

use orbit_auth::finger::{Reader, Step};
use orbit_automount::bolt::{self, Level, Thunderbolt};
use orbit_i18n::tr;
use orbit_system::audio::{AudioDevice, AudioState, AudioStream, Direction};
use orbit_system::bluetooth::{self, Adapter, BluetoothState};
use orbit_system::network::{
    AccessPoint, ActiveConnection, ActiveState, Device, DeviceKind, DeviceState, IpConfig,
    NetworkState, SavedConnection, Security,
};
use orbit_system::power::{
    Battery, BatteryState, DeviceBattery, DeviceKind as Gear, PowerProfile, PowerState,
};
use orbit_system::time::TimeState;
use orbit_system::Availability;

use super::about::About;
use super::accounts::{Avatar, User};
use super::apps::Apps;
use super::describe_connector;
use super::finger;
use super::locale::LocaleState;
use super::print::{PrintJob, Printer, Printing, State};
use super::security::{self, SecureBoot};
use super::share::{Service, Sharing};
use super::Snapshot;
use crate::model::defaults::{App, Kind};
use crate::model::display::{Mode, Output};
use crate::model::startup::Startup;

const WIFI: &str = "/demo/wifi";
const WIRED: &str = "/demo/wired";
const VPN: &str = "/demo/saved/vpn";

pub fn finger(order: finger::Order) -> finger::Answer {
    match order {
        finger::Order::Learn(_) => finger::Answer::Step(Step::Good { done: 2, of: 5 }),
        _ => finger::Answer::State(Ok(()), Reader::Ready(vec!["right-index-finger".into()])),
    }
}

pub fn security() -> security::Security {
    let device = |name: &str, connected, kept| bolt::Device {
        uid: name.to_owned(),
        name: name.to_owned(),
        vendor: tr("Beispiel").into(),
        connected,
        allowed: connected && kept,
        kept,
        idle: connected && !kept,
    };
    security::Security {
        secure_boot: SecureBoot::Off,
        thunderbolt: Thunderbolt {
            present: true,
            service: true,
            level: Level::User,
            guarded: false,
            devices: vec![
                device("USB4 Dock", true, true),
                device("eGPU Box", true, false),
                device("Portable SSD", false, true),
            ],
        },
    }
}

pub fn sharing() -> Sharing {
    Sharing {
        ssh: Service::Off,
        files: Service::On,
        folders: vec![orbit_admin::share::Share {
            name: tr("Bilder").into(),
            path: "/home/kim/Bilder".into(),
            user: "kim".into(),
            writable: false,
        }],
    }
}

fn ap(n: usize, ssid: &str, strength: u8, security: Security, known: bool) -> AccessPoint {
    AccessPoint {
        path: format!("/demo/ap/{n}"),
        ssid: ssid.into(),
        ssid_bytes: ssid.as_bytes().to_vec(),
        strength,
        security,
        frequency: if n.is_multiple_of(2) { 2437 } else { 5180 },
        bssid: format!("02:00:00:00:00:{n:02X}"),
        connected: false,
        known,
    }
}

fn saved(ssid: &str) -> SavedConnection {
    SavedConnection {
        path: format!("/demo/saved/{ssid}"),
        id: ssid.into(),
        uuid: format!("demo-{ssid}"),
        kind: "802-11-wireless".into(),
        ssid: Some(ssid.as_bytes().to_vec()),
        autoconnect: true,
        timestamp: 0,
    }
}

fn network() -> NetworkState {
    let mut aps = vec![
        ap(1, "Sternwarte", 82, Security::WpaPersonal, true),
        ap(2, "Café Komet", 64, Security::Open, false),
        ap(3, "Funkhaus 5G", 48, Security::Wpa3Personal, false),
        ap(4, "Gartenlaube", 30, Security::WpaPersonal, true),
        ap(5, "EDU@PinkStar", 72, Security::Enterprise, false),
    ];
    aps[0].connected = true;
    let wifi = Device {
        path: WIFI.into(),
        interface: "wlan0".into(),
        kind: DeviceKind::Wifi,
        state: DeviceState::Activated,
        managed: true,
        manager: orbit_system::network::Manager::NetworkManager,
        hw_address: "02:00:00:00:00:01".into(),
        speed: 0,
        active_connection: Some("/demo/active/1".into()),
        ip4: Some(IpConfig {
            addresses: vec![("192.168.178.42".into(), 24)],
            gateway: Some("192.168.178.1".into()),
            dns: vec!["192.168.178.1".into(), "9.9.9.9".into()],
        }),
        ip6: None,
        access_points: aps,
        last_scan: 0,
    };
    let wired = Device {
        path: WIRED.into(),
        interface: "enp1s0".into(),
        kind: DeviceKind::Ethernet,
        state: DeviceState::Unavailable,
        managed: true,
        manager: orbit_system::network::Manager::NetworkManager,
        hw_address: "02:00:00:00:00:02".into(),
        speed: 0,
        active_connection: None,
        ip4: None,
        ip6: None,
        access_points: Vec::new(),
        last_scan: 0,
    };
    NetworkState {
        available: Availability::Available,
        networking_enabled: true,
        wireless_enabled: true,
        wireless_hardware_enabled: true,
        devices: vec![wifi, wired],
        saved_connections: vec![
            saved("Sternwarte"),
            saved("Gartenlaube"),
            SavedConnection {
                path: VPN.into(),
                id: tr("Büro-VPN").into(),
                uuid: "demo-vpn".into(),
                kind: "wireguard".into(),
                ..SavedConnection::default()
            },
        ],
        ..NetworkState::default()
    }
}

fn make_bt_device(
    n: usize,
    name: &str,
    icon: &str,
    paired: bool,
    connected: bool,
    battery: Option<u8>,
) -> bluetooth::Device {
    bluetooth::Device {
        path: format!("/demo/bt/{n}"),
        adapter: "/demo/hci0".into(),
        address: format!("02:00:00:00:01:{n:02X}"),
        name: name.into(),
        icon: icon.into(),
        kind: bluetooth::DeviceKind::from_icon(icon),
        paired,
        trusted: paired,
        connected,
        rssi: Some(-52 - 6 * n as i16),
        battery,
    }
}

fn bluetooth() -> BluetoothState {
    BluetoothState {
        available: Availability::Available,
        adapters: vec![Adapter {
            path: "/demo/hci0".into(),
            address: "02:00:00:00:01:00".into(),
            name: "notebook".into(),
            powered: true,
            discovering: false,
            discoverable: false,
        }],
        devices: vec![
            make_bt_device(
                1,
                tr("Kopfhörer Studio"),
                "audio-headphones",
                true,
                true,
                Some(80),
            ),
            make_bt_device(2, "Maus Ergo", "input-mouse", true, false, Some(45)),
            make_bt_device(3, tr("Telefon von Kim"), "phone", true, false, None),
            make_bt_device(4, "Lautsprecher Mini", "audio-speakers", false, false, None),
        ],
    }
}

fn audio_device(index: u32, name: &str, description: &str, volume: f64, icon: &str) -> AudioDevice {
    AudioDevice {
        index,
        name: name.into(),
        description: description.into(),
        volume,
        channel_volumes: vec![volume, volume],
        base_volume: 1.0,
        icon_name: icon.into(),
        ..AudioDevice::default()
    }
}

fn make_stream(index: u32, app: &str, media: &str, icon: &str, volume: f64) -> AudioStream {
    AudioStream {
        index,
        device: 1,
        app_name: app.into(),
        icon_name: icon.into(),
        media_name: media.into(),
        volume,
        channel_volumes: vec![volume, volume],
        volume_writable: true,
        ..AudioStream::default()
    }
}

fn audio() -> AudioState {
    let mut state = AudioState {
        available: Availability::Available,
        server: "Demo".into(),
        sinks: vec![
            audio_device(
                1,
                "speakers",
                "Eingebaute Lautsprecher",
                0.62,
                "audio-speakers",
            ),
            audio_device(
                2,
                "headphones",
                tr("Kopfhörer Studio"),
                0.4,
                "audio-headphones",
            ),
        ],
        sources: vec![audio_device(
            3,
            "microphone",
            "Eingebautes Mikrofon",
            0.8,
            "audio-input-microphone",
        )],
        playback: vec![
            make_stream(
                10,
                "Musikspieler",
                "Sternenstaub",
                "multimedia-audio-player",
                0.9,
            ),
            make_stream(11, "Webbrowser", "Nachrichten", "web-browser", 0.55),
        ],
        ..AudioState::default()
    };
    set_default(&mut state, Direction::Output, "speakers");
    set_default(&mut state, Direction::Input, "microphone");
    state
}

/// The outputs of the demo: a HiDPI notebook panel and a desk screen to
/// its right.
pub fn outputs() -> Vec<Output> {
    [
        ("eDP-1", "", 0, 2880, 1800, 2.0),
        ("HDMI-A-1", "Studio 27", 1440, 2560, 1440, 1.0),
    ]
    .into_iter()
    .map(|(name, model, x, width, height, scale)| Output {
        name: name.into(),
        description: if model.is_empty() {
            describe_connector(name)
        } else {
            model.into()
        },
        x,
        y: 0,
        width,
        height,
        scale,
        refresh_mhz: 60_000,
        edid: String::new(),
        enabled: true,
        mirror: None,
        rotation: 0,
        primary: false,
        colours: Default::default(),
        modes: [
            (width, height, 120_000),
            (width, height, 60_000),
            (width, height, 59_940),
            (1920, 1080, 120_000),
            (1920, 1080, 60_000),
            (1280, 720, 60_000),
        ]
        .into_iter()
        .map(|(width, height, refresh_mhz)| Mode {
            width,
            height,
            refresh_mhz,
        })
        .collect(),
    })
    .collect()
}

pub fn snapshot() -> Snapshot {
    Snapshot {
        power: PowerState {
            upower: Availability::Available,
            battery: Some(Battery {
                percentage: 64.0,
                state: BatteryState::Discharging,
                time_to_empty: Some(Duration::from_secs(3 * 3600 + 12 * 60)),
                time_to_full: None,
                icon_name: "battery-level-60".into(),
                ..Battery::default()
            }),
            devices: vec![DeviceBattery {
                id: "/mouse".into(),
                name: "Funkmaus".into(),
                kind: Gear::Mouse,
                percentage: 70.0,
                state: BatteryState::Discharging,
                ..DeviceBattery::default()
            }],
            on_battery: true,
            profiles: Availability::Available,
            active_profile: Some(PowerProfile::Balanced),
            available_profiles: vec![
                PowerProfile::PowerSaver,
                PowerProfile::Balanced,
                PowerProfile::Performance,
            ],
            ..PowerState::default()
        },
        network: network(),
        bluetooth: bluetooth(),
        audio: audio(),
        time: TimeState {
            timedate: Availability::Available,
            timezone: "Europe/Berlin".into(),
            can_ntp: true,
            ntp: true,
            ntp_synchronized: true,
            ..TimeState::default()
        },
        outputs: outputs(),
        user: user(),
        users: users(),
        locale: locale(),
        locale_loaded: true,
        handling: Some(handling()),
        about: About {
            system: "PinkStarOS (Debian 13)".into(),
            desktop: env!("CARGO_PKG_VERSION").into(),
            kernel: "Linux 6.12".into(),
            device: "Beispiel-Notebook".into(),
            cpu: "Beispiel-Prozessor".into(),
            graphics: "Beispiel-Grafik".into(),
            cores: 8,
            memory: 16 * 1024 * 1024 * 1024,
            disk_total: 512 * 1000 * 1000 * 1000,
            disk_free: 318 * 1000 * 1000 * 1000,
        },
    }
}

fn user() -> User {
    User {
        login: "kim".into(),
        real_name: "Kim Beispiel".into(),
        avatar: Avatar::Builtin("planet"),
        uid: 1000,
        admin: true,
    }
}

pub fn handling() -> super::logind::Handling {
    super::logind::Handling {
        lid: Some("suspend".into()),
        lid_plugged_in: None,
        power_key: Some("poweroff".into()),
    }
}

pub fn locale() -> LocaleState {
    LocaleState {
        available: true,
        entries: vec!["LANG=de_DE.UTF-8".into()],
    }
}

/// The accounts of the demo machine.
pub fn users() -> Vec<User> {
    vec![
        user(),
        User {
            login: "robin".into(),
            real_name: "Robin Muster".into(),
            avatar: Avatar::Builtin("cat"),
            uid: 1001,
            admin: false,
        },
        User {
            login: "gast".into(),
            real_name: String::new(),
            avatar: Avatar::Builtin("star"),
            uid: 1002,
            admin: false,
        },
    ]
}

fn app(id: &str, name: &str, icon: &str, categories: &[&str], types: &[&str]) -> App {
    App {
        id: id.into(),
        name: name.into(),
        icon: Some(icon.into()),
        categories: categories.iter().map(|s| (*s).to_owned()).collect(),
        mime_types: types.iter().map(|s| (*s).to_owned()).collect(),
    }
}

/// Printers of the demo.
pub fn printing() -> Printing {
    let printer = |name: &str, location: &str, state, troubles: &[&str], default| Printer {
        name: name.into(),
        title: name.into(),
        location: location.into(),
        model: String::new(),
        state,
        troubles: troubles.iter().map(|t| (*t).to_owned()).collect(),
        default,
    };
    Printing {
        available: true,
        printers: vec![
            printer(
                "Laser",
                "Flur",
                State::Printing,
                &["toner-low-warning"],
                true,
            ),
            printer("Fotodrucker", "Arbeitszimmer", State::Idle, &[], false),
        ],
        jobs: vec![PrintJob {
            id: 7,
            title: "Einladung.pdf".into(),
            printer: "Laser".into(),
            user: "kim".into(),
            printing: true,
        }],
    }
}

/// Programs that start with the demo session.
pub fn privacy() -> super::privacy::Privacy {
    use super::privacy::{Access, Permission, Privacy};
    let permission = |app: &str, access, allowed| Permission {
        app: app.to_owned(),
        access,
        allowed,
    };
    Privacy {
        permissions: vec![
            permission("org.example.Meet", Access::Camera, true),
            permission("org.example.Meet", Access::Microphone, true),
            permission("org.example.Weather", Access::Location, false),
        ],
        remember: Some(true),
    }
}

pub fn storage(order: &super::storage::Order) -> super::storage::Answer {
    use super::storage::{Answer, Drive, Order, Part, Share};
    const GIB: u64 = 1 << 30;
    match order {
        Order::Drives => Answer::Drives(vec![Drive {
            path: "/".into(),
            total: 475 * GIB,
            free: 291 * GIB,
        }]),
        Order::Home(_) => {
            let share = |part, mib: u64| Share {
                part,
                path: None,
                bytes: mib << 20,
            };
            Answer::Home(vec![
                share(Part::Videos, 41_300),
                share(Part::Pictures, 18_200),
                share(Part::Programs, 9_700),
                share(Part::Download, 6_400),
                share(Part::Music, 3_900),
                share(Part::Cache, 2_100),
                share(Part::Documents, 830),
                share(Part::Trash, 410),
                share(Part::Other, 120),
                share(Part::Desktop, 4),
            ])
        }
        Order::EmptyTrash | Order::ClearPreviews => Answer::Cleared(Ok(())),
    }
}

pub fn startup() -> Vec<Startup> {
    let entry = |file: &str, name: &str, icon: &str, command: &str, enabled, own| Startup {
        file: file.into(),
        name: name.into(),
        icon: Some(icon.into()),
        command: command.into(),
        enabled,
        own,
    };
    vec![
        entry(
            "print-applet.desktop",
            "Druckerstatus",
            "printer",
            "system-config-printer-applet",
            true,
            false,
        ),
        entry(
            "notizen.desktop",
            "Notizen",
            "notes-app",
            "notizen --leise",
            false,
            true,
        ),
    ]
}

pub fn apps() -> Apps {
    let web = [
        "x-scheme-handler/http",
        "x-scheme-handler/https",
        "text/html",
    ];
    let list = vec![
        app(
            "web.desktop",
            "Webbrowser",
            "web-browser",
            &["Network"],
            &web,
        ),
        app(
            "surf.desktop",
            "Surfbrett",
            "web-browser",
            &["Network"],
            &web,
        ),
        app(
            "mail.desktop",
            "Post",
            "internet-mail",
            &["Network"],
            &["x-scheme-handler/mailto"],
        ),
        app(
            "files.desktop",
            "Dateien",
            "system-file-manager",
            &["System"],
            &["inode/directory"],
        ),
        app(
            "editor.desktop",
            "Texteditor",
            "accessories-text-editor",
            &["Utility"],
            &["text/plain"],
        ),
        app(
            "imageview.desktop",
            "Bildbetrachter",
            "image-viewer",
            &["Graphics"],
            &["image/png", "image/jpeg"],
        ),
        app(
            "music.desktop",
            "Musikspieler",
            "multimedia-audio-player",
            &["AudioVideo"],
            &["audio/mpeg", "audio/flac"],
        ),
        app(
            "video.desktop",
            "Videospieler",
            "multimedia-video-player",
            &["AudioVideo"],
            &["video/mp4", "video/webm"],
        ),
        app(
            "komet.desktop",
            "Komet",
            "utilities-terminal",
            &["System", "TerminalEmulator"],
            &[],
        ),
        app(
            "foot.desktop",
            "Foot",
            "utilities-terminal",
            &["System", "TerminalEmulator"],
            &[],
        ),
    ];
    Apps::memory(
        list,
        &[
            (Kind::Browser, "web.desktop"),
            (Kind::Mail, "mail.desktop"),
            (Kind::Files, "files.desktop"),
            (Kind::Editor, "editor.desktop"),
            (Kind::Images, "imageview.desktop"),
            (Kind::Music, "music.desktop"),
            (Kind::Video, "video.desktop"),
            (Kind::Terminal, "komet.desktop"),
        ],
    )
}

pub fn dns() -> super::dns::DnsState {
    super::dns::DnsState {
        dns: orbit_netd::dns::Dns::default(),
        available: true,
        current: Some("85.121.53.68".into()),
    }
}

pub fn set_wifi(snap: &mut Snapshot, on: bool) {
    snap.network.wireless_enabled = on;
    for d in &mut snap.network.devices {
        if d.kind == DeviceKind::Wifi {
            if on {
                d.state = DeviceState::Disconnected;
            } else {
                d.state = DeviceState::Unavailable;
                d.active_connection = None;
                d.access_points.iter_mut().for_each(|a| a.connected = false);
            }
        }
    }
}

pub fn set_vpn(snap: &mut Snapshot, connection: &str, on: bool) {
    let active = &mut snap.network.active_connections;
    active.retain(|a| a.connection != connection);
    if on {
        active.push(ActiveConnection {
            path: "/demo/active/vpn".into(),
            connection: connection.to_owned(),
            id: tr("Büro-VPN").into(),
            kind: "wireguard".into(),
            state: ActiveState::Activated,
            vpn: true,
            ..ActiveConnection::default()
        });
    }
}

pub fn connect(snap: &mut Snapshot, access_point: &str) {
    for d in &mut snap.network.devices {
        if d.access_points.iter().any(|a| a.path == access_point) {
            for a in &mut d.access_points {
                a.connected = a.path == access_point;
                if a.connected {
                    a.known = true;
                    let ssid = a.ssid.clone();
                    if !snap.network.saved_connections.iter().any(|c| c.id == ssid) {
                        snap.network.saved_connections.push(saved(&ssid));
                    }
                }
            }
            d.state = DeviceState::Activated;
            d.active_connection = Some("/demo/active/1".into());
        }
    }
}

pub fn disconnect(snap: &mut Snapshot, device: &str) {
    for d in snap.network.devices.iter_mut().filter(|d| d.path == device) {
        d.state = DeviceState::Disconnected;
        d.active_connection = None;
        d.access_points.iter_mut().for_each(|a| a.connected = false);
    }
}

pub fn forget(snap: &mut Snapshot, connection: &str) {
    let Some(pos) = snap
        .network
        .saved_connections
        .iter()
        .position(|c| c.path == connection)
    else {
        return;
    };
    let gone = snap.network.saved_connections.remove(pos);
    for d in &mut snap.network.devices {
        for a in &mut d.access_points {
            if Some(&a.ssid_bytes) == gone.ssid.as_ref() {
                a.known = false;
            }
        }
    }
}

pub fn bt_device(snap: &mut Snapshot, path: &str, change: impl FnOnce(&mut bluetooth::Device)) {
    if let Some(d) = snap.bluetooth.devices.iter_mut().find(|d| d.path == path) {
        change(d);
    }
}

pub fn device(
    snap: &mut Snapshot,
    dir: Direction,
    index: u32,
    change: impl FnOnce(&mut AudioDevice),
) {
    let list = match dir {
        Direction::Output => &mut snap.audio.sinks,
        Direction::Input => &mut snap.audio.sources,
    };
    if let Some(d) = list.iter_mut().find(|d| d.index == index) {
        change(d);
    }
}

pub fn set_default(state: &mut AudioState, dir: Direction, name: &str) {
    let (list, default) = match dir {
        Direction::Output => (&mut state.sinks, &mut state.default_sink),
        Direction::Input => (&mut state.sources, &mut state.default_source),
    };
    for d in list.iter_mut() {
        d.is_default = d.name == name;
    }
    *default = Some(name.to_owned());
}

pub fn stream(snap: &mut Snapshot, index: u32, change: impl FnOnce(&mut AudioStream)) {
    if let Some(s) = snap.audio.playback.iter_mut().find(|s| s.index == index) {
        change(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connecting_remembers_the_network() {
        let mut snap = snapshot();
        connect(&mut snap, "/demo/ap/2");
        let wifi = &snap.network.devices[0];
        assert!(wifi.access_points[1].connected);
        assert!(!wifi.access_points[0].connected);
        assert!(snap
            .network
            .saved_connections
            .iter()
            .any(|c| c.id == "Café Komet"));
        forget(&mut snap, "/demo/saved/Café Komet");
        assert!(!snap.network.devices[0].access_points[1].known);
    }

    #[test]
    fn one_default_device_per_direction() {
        let mut snap = snapshot();
        set_default(&mut snap.audio, Direction::Output, "headphones");
        let defaults: Vec<bool> = snap.audio.sinks.iter().map(|d| d.is_default).collect();
        assert_eq!(defaults, [false, true]);
        assert_eq!(snap.audio.default_sink.as_deref(), Some("headphones"));
    }
}
