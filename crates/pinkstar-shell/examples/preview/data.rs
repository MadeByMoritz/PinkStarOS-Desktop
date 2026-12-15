// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Real data of this machine for the previews, plus clearly named demo
//! data for the parts this machine has nothing of (no Bluetooth adapter,
//! no NetworkManager WLAN, no notifications).

use std::time::{Duration, Instant, SystemTime};

use pinkstar_shell::model::start::{self, StartModel};
use pinkstar_shell::panel::{Panel, PanelSettings, UserInfo};
use pinkstar_system::audio::AudioState;
use pinkstar_system::backlight::BacklightState;
use pinkstar_system::bluetooth::{
    Adapter, BluetoothState, Device as BtDevice, DeviceKind as BtKind,
};
use pinkstar_system::network::{
    AccessPoint, ActiveConnection, ActiveState, Connectivity, Device, DeviceKind, DeviceState,
    NetworkState, NmState, Security,
};
use pinkstar_system::notifications::{Notification, NotificationAction, Urgency};
use pinkstar_system::power::PowerState;
use pinkstar_system::tray::TrayState;
use pinkstar_system::{Availability, Config, System};
use pinkstar_xdg::{AppIndex, BaseDirs, DesktopEntry, Env, RecentApps};

pub struct Snapshots {
    pub power: PowerState,
    pub network: NetworkState,
    pub audio: AudioState,
    pub bluetooth: BluetoothState,
    pub backlight: BacklightState,
    pub tray: TrayState,
}

pub struct Data {
    pub base: BaseDirs,
    /// Base directories whose writable parts point into a scratch
    /// directory, so the previews never change the user's files.
    pub sandbox: BaseDirs,
    pub visible: Vec<DesktopEntry>,
    pub all: Vec<DesktopEntry>,
    pub pins: Vec<String>,
    pub user: UserInfo,
    pub settings: PanelSettings,
    pub system: Snapshots,
    pub compositor: Option<pinkstar_ipc::StateData>,
    _scratch: tempdir::Scratch,
}

/// A scratch directory removed on drop, without extra dependencies.
mod tempdir {
    use std::path::{Path, PathBuf};

    pub struct Scratch(pub PathBuf);

    impl Scratch {
        pub fn new() -> std::io::Result<Self> {
            let dir =
                std::env::temp_dir().join(format!("pinkstar-shell-preview-{}", std::process::id()));
            std::fs::create_dir_all(&dir)?;
            Ok(Scratch(dir))
        }

        pub fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

/// Read every snapshot once, without serving anything: no notification
/// server, tray only as host.
fn system_snapshots() -> Snapshots {
    let config = Config {
        notifications: None,
        tray: Some(pinkstar_system::tray::TrayMode::HostOnly),
        ..Config::default()
    };
    let started = System::start(config);
    let Ok((system, events)) = started else {
        return Snapshots {
            power: PowerState::default(),
            network: NetworkState::default(),
            audio: AudioState::default(),
            bluetooth: BluetoothState::default(),
            backlight: BacklightState::default(),
            tray: TrayState::default(),
        };
    };
    // Wait until the services went quiet.
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        if events.recv_timeout(Duration::from_millis(600)).is_none() {
            break;
        }
        events.drain();
    }
    Snapshots {
        power: system.power().state(),
        network: system.network().state(),
        audio: system.audio().state(),
        bluetooth: system.bluetooth().state(),
        backlight: system.backlight().state(),
        tray: system.tray().state(),
    }
}

fn compositor_state() -> Option<pinkstar_ipc::StateData> {
    let path = pinkstar_ipc::socket_path()?;
    let mut c = pinkstar_ipc::client::Client::connect(&path).ok()?;
    let r = c.request(&pinkstar_ipc::Request::State).ok()?;
    serde_json::from_value(r.data?).ok()
}

pub fn load() -> std::io::Result<Data> {
    let env = Env::from_process();
    let base = BaseDirs::from_env(&env);
    let scratch = tempdir::Scratch::new()?;
    let mut sandbox = base.clone();
    sandbox.config_home = scratch.path().join("config");
    sandbox.state_home = scratch.path().join("state");
    std::fs::create_dir_all(&sandbox.config_home)?;
    let dirs = base.config_home.join("user-dirs.dirs");
    if dirs.exists() {
        std::fs::copy(&dirs, sandbox.config_home.join("user-dirs.dirs"))?;
    }
    let recent_src = RecentApps::default_path(&base);
    let recent_dst = RecentApps::default_path(&sandbox);
    if let Some(d) = recent_dst.parent() {
        std::fs::create_dir_all(d)?;
    }
    if recent_src.exists() {
        std::fs::copy(&recent_src, &recent_dst)?;
    }
    let index = AppIndex::load(&base, &env);
    let visible = StartModel::entries_of(&index);
    let all = index.all().to_vec();
    let pins = start::load_pins(&start::pins_path(&base.config_home))
        .unwrap_or_else(|| start::default_pins(&visible));
    let store = pinkstar_settings::Store::from_base(&base);
    let desktop: pinkstar_settings::DesktopSettings = store.load().value;
    let input: pinkstar_settings::InputSettings = store.load().value;
    let settings = PanelSettings {
        clock_24h: desktop.panel.clock_24h,
        clock_seconds: desktop.panel.clock_seconds,
        clock_date: desktop.panel.clock_date,
        animations: desktop.appearance.animations,
        keyboard_layouts: input.keyboard.layouts.clone(),
        terminal: desktop.default_apps.terminal.clone(),
        file_manager: desktop.default_apps.file_manager.clone(),
    };
    Ok(Data {
        user: pinkstar_shell::user::current_user(),
        settings,
        system: system_snapshots(),
        compositor: compositor_state(),
        base,
        sandbox,
        visible,
        all,
        pins,
        _scratch: scratch,
    })
}

impl Data {
    pub fn panel(&self, backend: Box<dyn pinkstar_shell::backend::Backend>) -> Panel {
        let recent = RecentApps::load(RecentApps::default_path(&self.sandbox));
        let places = Panel::places(&self.base, &self.all, &self.settings);
        let model = StartModel::new(self.visible.clone(), recent, self.pins.clone(), places);
        Panel::new(
            backend,
            self.sandbox.clone(),
            self.settings.clone(),
            self.user.clone(),
            self.all.clone(),
            model,
            None,
        )
    }
}

// --- demo data ---------------------------------------------------------

fn ap(
    path: &str,
    ssid: &str,
    strength: u8,
    security: Security,
    connected: bool,
    known: bool,
) -> AccessPoint {
    AccessPoint {
        path: path.into(),
        ssid: ssid.into(),
        ssid_bytes: ssid.as_bytes().to_vec(),
        strength,
        security,
        frequency: 2412,
        bssid: String::new(),
        connected,
        known,
    }
}

/// A laptop with NetworkManager in charge of its WLAN.
pub fn demo_network() -> NetworkState {
    let dev = "/demo/wifi";
    NetworkState {
        available: Availability::Available,
        state: NmState::ConnectedGlobal,
        connectivity: Connectivity::Full,
        networking_enabled: true,
        wireless_enabled: true,
        wireless_hardware_enabled: true,
        wwan_enabled: true,
        primary_connection: Some("/demo/active".into()),
        active_connections: vec![ActiveConnection {
            path: "/demo/active".into(),
            id: "Zuhause".into(),
            kind: "802-11-wireless".into(),
            state: ActiveState::Activated,
            ..ActiveConnection::default()
        }],
        devices: vec![Device {
            path: dev.into(),
            interface: "wlan0".into(),
            kind: DeviceKind::Wifi,
            state: DeviceState::Activated,
            managed: true,
            hw_address: String::new(),
            speed: 0,
            active_connection: Some("/demo/active".into()),
            ip4: None,
            ip6: None,
            access_points: vec![
                ap(
                    "/demo/ap/1",
                    "Zuhause",
                    82,
                    Security::WpaPersonal,
                    true,
                    true,
                ),
                ap(
                    "/demo/ap/2",
                    "Nachbarn 5G",
                    64,
                    Security::WpaPersonal,
                    false,
                    false,
                ),
                ap(
                    "/demo/ap/3",
                    "Café am Markt",
                    47,
                    Security::Open,
                    false,
                    false,
                ),
                ap(
                    "/demo/ap/4",
                    "FRITZ!Box 7590 XY",
                    31,
                    Security::WpaPersonal,
                    false,
                    true,
                ),
                ap(
                    "/demo/ap/5",
                    "Druckerei",
                    12,
                    Security::WpaPersonal,
                    false,
                    false,
                ),
            ],
            last_scan: 0,
        }],
        saved_connections: Vec::new(),
    }
}

pub fn demo_bluetooth() -> BluetoothState {
    let dev =
        |name: &str, icon: &str, kind: BtKind, connected: bool, battery: Option<u8>| BtDevice {
            path: format!("/demo/bt/{name}"),
            adapter: "/demo/hci0".into(),
            address: String::new(),
            name: name.into(),
            icon: icon.into(),
            kind,
            paired: true,
            trusted: true,
            connected,
            rssi: None,
            battery,
        };
    BluetoothState {
        available: Availability::Available,
        adapters: vec![Adapter {
            path: "/demo/hci0".into(),
            address: String::new(),
            name: "Laptop".into(),
            powered: true,
            discovering: false,
            discoverable: false,
        }],
        devices: vec![
            dev(
                "Kopfhörer",
                "audio-headphones",
                BtKind::Audio,
                true,
                Some(70),
            ),
            dev("Maus", "input-mouse", BtKind::Mouse, false, None),
            dev("Telefon", "phone", BtKind::Phone, false, None),
        ],
    }
}

#[allow(clippy::too_many_arguments)]
pub fn note(
    id: u32,
    app: &str,
    icon: &str,
    summary: &str,
    body: &str,
    urgency: Urgency,
    actions: &[(&str, &str)],
    age: u64,
) -> Notification {
    Notification {
        id,
        app_name: app.into(),
        app_icon: icon.into(),
        summary: summary.into(),
        body: body.into(),
        actions: actions
            .iter()
            .map(|(k, l)| NotificationAction {
                key: (*k).into(),
                label: (*l).into(),
            })
            .collect(),
        urgency,
        category: None,
        desktop_entry: None,
        image: None,
        action_icons: false,
        transient: false,
        resident: false,
        suppress_sound: false,
        sound_file: None,
        sound_name: None,
        expire_timeout: -1,
        received: SystemTime::now() - Duration::from_secs(age),
    }
}

pub fn demo_notes() -> Vec<Notification> {
    vec![
        note(
            11,
            "Mail",
            "mail-unread",
            "Neue Nachricht von Oma",
            "<b>Betreff:</b> Sonntag Kuchen? Wir backen den <i>Apfelkuchen</i> wie letztes Jahr, bring bitte die Sahne mit.",
            Urgency::Normal,
            &[("default", ""), ("reply", "Antworten"), ("read", "Gelesen")],
            40,
        ),
        note(
            12,
            "Akku",
            "battery-level-10",
            "Akku fast leer",
            "Noch 9 % – bitte das Netzteil anschließen.",
            Urgency::Critical,
            &[],
            5,
        ),
        note(
            13,
            "Downloads",
            "folder-download",
            "Download abgeschlossen",
            "debian-13.iso wurde in <a href=\"file:///tmp\">Downloads</a> gespeichert.",
            Urgency::Low,
            &[("open", "Öffnen")],
            700,
        ),
    ]
}

pub fn demo_tray() -> TrayState {
    use pinkstar_system::tray::{Icon, ItemStatus, TrayItem};
    let item = |key: &str, icon: &str, title: &str| TrayItem {
        key: key.into(),
        id: key.into(),
        title: title.into(),
        status: ItemStatus::Active,
        icon: Icon {
            name: icon.into(),
            pixmaps: Vec::new(),
        },
        ..TrayItem::default()
    };
    TrayState {
        watcher: Availability::Available,
        own_watcher: false,
        items: vec![
            item("demo-1", "software-update-available", "Aktualisierungen"),
            item("demo-2", "weather-few-clouds", "Wetter"),
        ],
    }
}
