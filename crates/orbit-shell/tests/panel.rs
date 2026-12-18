// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The panel driven headless with simulated input; every request lands in
//! a recorder, nothing on the machine is touched.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use orbit_kit::event::{Event, KeyEvent, Keysym, Modifiers, MouseButton, ScrollDelta};
use orbit_kit::geom::{Point, Size};
use orbit_shell::backend::{Backend, NotifyCommand, SystemCommand};
use orbit_shell::cast::{CastCommand, CastEvent, Display, Reason};
use orbit_shell::find::{FileHit, Found, SettingHit, Wanted};
use orbit_shell::headless::Headless;
use orbit_shell::model::start::{Item, Place, Power, StartModel};
use orbit_shell::panel::{Panel, PanelSettings, PopupKind, UserInfo};
use orbit_shell::surface::{SurfaceId, Surfaces};
use orbit_xdg::{BaseDirs, DesktopEntry, Env, RecentApps};

/// A recorder the test can read while the panel owns it.
#[derive(Clone, Default)]
struct Shared(Rc<RefCell<Vec<String>>>);

impl Shared {
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut self.0.borrow_mut())
    }
}

impl Backend for Shared {
    fn compositor(&mut self, action: &str) {
        self.0.borrow_mut().push(format!("comp: {action}"));
    }
    fn system(&mut self, c: SystemCommand) -> Option<orbit_system::ActionId> {
        self.0.borrow_mut().push(format!("system: {c:?}"));
        None
    }
    fn notify(&mut self, c: NotifyCommand) {
        self.0.borrow_mut().push(format!("notify: {c:?}"));
    }
    fn cast(&mut self, c: CastCommand) {
        self.0.borrow_mut().push(format!("cast: {c:?}"));
    }
    fn find(&mut self, w: Option<Wanted>) {
        let mut log = self.0.borrow_mut();
        log.retain(|l| !l.starts_with("find: "));
        if let Some(w) = w {
            log.push(format!("find: {} {} {:?}", w.query, w.settings, w.folders));
        }
    }
    fn open(&mut self, path: &Path) {
        self.0
            .borrow_mut()
            .push(format!("open: {}", path.display()));
    }
    fn launch(&mut self, e: &DesktopEntry, action: Option<&str>, targets: &[String]) {
        self.0.borrow_mut().push(format!(
            "launch: {} {:?} {targets:?}",
            e.id.as_deref().unwrap_or("?"),
            action
        ));
    }
    fn spawn(&mut self, argv: &[String]) {
        self.0
            .borrow_mut()
            .push(format!("spawn: {}", argv.join(" ")));
    }
    fn power(&mut self, p: Power) {
        self.0.borrow_mut().push(format!("power: {p:?}"));
    }
}

fn entry(id: &str, name: &str, cats: &str) -> DesktopEntry {
    let text = format!(
        "[Desktop Entry]\nType=Application\nName={name}\nExec={id}\nCategories={cats}\nIcon={id}\n"
    );
    let mut e = DesktopEntry::parse(text.as_bytes(), Path::new("/x.desktop"), None).unwrap();
    e.id = Some(format!("{id}.desktop"));
    e
}

struct Rig {
    h: Headless,
    p: Panel,
    log: Shared,
    t: Instant,
    _dir: tempfile::TempDir,
}

fn window(id: u64, desktop: u8, title: &str, focused: bool) -> orbit_ipc::WindowInfo {
    orbit_ipc::WindowInfo {
        id,
        title: title.into(),
        app_id: "foot".into(),
        output: "OUT".into(),
        desktop,
        x: 0,
        y: 0,
        width: 10,
        height: 10,
        floating: false,
        fullscreen: false,
        maximized: false,
        minimized: false,
        focused,
        keep_above: false,
        opacity: 1.0,
        urgent: false,
        server_decorations: true,
        xwayland: false,
        pid: 0,
    }
}

fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let env = Env::from_pairs([
        ("HOME", dir.path().to_str().unwrap()),
        ("XDG_CONFIG_HOME", dir.path().join("c").to_str().unwrap()),
        ("XDG_STATE_HOME", dir.path().join("s").to_str().unwrap()),
        ("XDG_DATA_HOME", dir.path().join("d").to_str().unwrap()),
    ]);
    let base = BaseDirs::from_env(&env);
    let entries = vec![
        entry("foot", "Terminal", "System;TerminalEmulator;"),
        entry("browser", "Netz", "Network;WebBrowser;"),
        entry("editor", "Texteditor", "Utility;TextEditor;"),
        entry("calc", "Rechner", "Utility;"),
        entry("files", "Dateien", "System;FileManager;"),
    ];
    let settings = PanelSettings {
        keyboard_layouts: vec!["de".into(), "us".into()],
        ..PanelSettings::default()
    };
    let places = Panel::places(&base, &entries, &settings);
    let model = StartModel::new(
        entries.clone(),
        RecentApps::load(dir.path().join("recent.json")),
        vec!["browser.desktop".into()],
        places,
    );
    let log = Shared::default();
    let user = UserInfo {
        name: "Test Person".into(),
        detail: "test".into(),
        avatar: None,
    };
    let mut h = Headless::new(Size::new(1280.0, 800.0), 1.0, false);
    let mut p = Panel::new(
        Box::new(log.clone()),
        base,
        settings,
        user,
        entries,
        model,
        None,
    );
    p.show(&mut h);
    p.set_compositor_state(
        &mut h,
        orbit_ipc::StateData {
            outputs: vec![orbit_ipc::OutputInfo {
                name: "OUT".into(),
                x: 0,
                y: 0,
                width: 1280,
                height: 800,
                scale: 1.0,
                refresh_mhz: 60_000,
                active_desktop: 1,
                desktops: Vec::new(),
                powered: true,
            }],
            windows: vec![window(1, 1, "Eins", false), window(2, 1, "Zwei", true)],
            focused: Some(2),
            wayland_display: "wayland-1".into(),
            xwayland_display: None,
            sharing: Vec::new(),
            keyboard_layout: 0,
            locked: false,
        },
    );
    h.render_all();
    Rig {
        h,
        p,
        log,
        t: Instant::now(),
        _dir: dir,
    }
}

impl Rig {
    fn later(&mut self) -> Instant {
        self.t += Duration::from_millis(500);
        self.t
    }

    fn click(&mut self, at: Point, b: MouseButton) {
        let t = self.later();
        self.h.click(at, b, t);
        self.p.process(&mut self.h);
        self.h.render_all();
    }

    fn center(&self, s: SurfaceId, w: Option<orbit_kit::WidgetId>) -> Point {
        self.h.widget_center(s, w.unwrap()).unwrap()
    }

    /// Picks something up at `from` and lets it go at `to`, which may only
    /// be there once the drag runs.
    fn drag(&mut self, from: Point, to: impl Fn(&Rig) -> Point) {
        let send = |r: &mut Rig, e: Event| {
            let t = r.later();
            r.h.event(SurfaceId::Panel, e, t);
            r.p.process(&mut r.h);
            r.h.render_all();
        };
        let button = MouseButton::Left;
        send(self, Event::PointerMove(from));
        send(
            self,
            Event::PointerButton {
                pos: from,
                button,
                pressed: true,
            },
        );
        send(self, Event::PointerMove(Point::new(from.x + 8.0, from.y)));
        let pos = to(self);
        send(self, Event::PointerMove(pos));
        send(
            self,
            Event::PointerButton {
                pos,
                button,
                pressed: false,
            },
        );
    }

    fn key(&mut self, s: SurfaceId, k: KeyEvent) {
        let t = self.later();
        self.h.event(s, Event::Key(k), t);
        self.p.process(&mut self.h);
        self.h.render_all();
    }
}

#[test]
fn orb_toggles_the_start_menu() {
    let mut r = rig();
    let orb = r.center(SurfaceId::Panel, r.p.bar_parts().map(|b| b.orb));
    r.click(orb, MouseButton::Left);
    assert!(r.h.is_shown(SurfaceId::StartMenu));
    r.p.toggle_start(&mut r.h, Instant::now());
    assert!(!r.h.is_shown(SurfaceId::StartMenu));
    r.p.compositor_event(
        &mut r.h,
        &orbit_ipc::Event::Custom {
            name: "start-menu-toggle".into(),
        },
    );
    assert!(r.h.is_shown(SurfaceId::StartMenu));
    r.key(
        SurfaceId::StartMenu,
        KeyEvent::press(Keysym::ESCAPE, Modifiers::NONE),
    );
    assert!(!r.h.is_shown(SurfaceId::StartMenu));
}

#[test]
fn typing_in_the_search_field_searches_and_enter_launches() {
    let mut r = rig();
    let field = r.center(SurfaceId::Panel, r.p.bar_parts().map(|b| b.search));
    r.click(field, MouseButton::Left);
    r.key(SurfaceId::Panel, KeyEvent::typed('r'));
    assert!(r.h.is_shown(SurfaceId::StartMenu));
    r.key(SurfaceId::StartMenu, KeyEvent::typed('e'));
    r.key(SurfaceId::StartMenu, KeyEvent::typed('c'));
    assert_eq!(r.p.start_model().query(), "rec");
    assert_eq!(r.p.start_model().results(), ["calc.desktop"]);
    r.key(
        SurfaceId::StartMenu,
        KeyEvent::press(Keysym::RETURN, Modifiers::NONE),
    );
    assert_eq!(r.log.take(), ["launch: calc.desktop None []"]);
    assert!(!r.h.is_shown(SurfaceId::StartMenu));
}

#[test]
fn files_and_settings_are_found_and_opened() {
    let mut r = rig();
    let home = r._dir.path().to_path_buf();
    let found = |query: &str| Found {
        query: query.into(),
        settings: vec![SettingHit {
            target: "clock.seconds".into(),
            icon: "preferences-desktop".into(),
            label: "Sekunden".into(),
            page: "Leiste".into(),
        }],
        files: vec![FileHit {
            path: home.join("qqx.txt"),
            icons: vec!["text-plain".into()],
        }],
    };
    let search = |r: &mut Rig, text: &str| {
        let t = r.later();
        r.p.open_start(&mut r.h, text, t);
        r.h.render_all();
    };
    search(&mut r, "qqx");
    let asked = format!("find: qqx true {:?}", [&home]);
    assert_eq!(r.log.take(), [asked]);
    // Nobody asked for this any more.
    r.p.found(&mut r.h, found("qq"));
    assert!(r.p.start_row(&Item::File(home.join("qqx.txt"))).is_none());
    r.p.found(&mut r.h, found("qqx"));
    r.h.render_all();
    let row = r.p.start_row(&Item::File(home.join("qqx.txt")));
    let at = r.center(SurfaceId::StartMenu, row);
    r.click(at, MouseButton::Left);
    assert_eq!(
        r.log.take(),
        [format!("open: {}", home.join("qqx.txt").display())]
    );
    assert!(!r.h.is_shown(SurfaceId::StartMenu));

    // Enter takes the first row when the text is no command.
    search(&mut r, "qqx");
    r.p.found(&mut r.h, found("qqx"));
    r.key(
        SurfaceId::StartMenu,
        KeyEvent::press(Keysym::RETURN, Modifiers::NONE),
    );
    assert_eq!(r.log.take(), ["spawn: orbit-settings clock.seconds"]);

    // Switched off, nothing is looked for.
    let mut settings = PanelSettings::default();
    settings.search.files = false;
    settings.search.settings = false;
    r.p.set_settings(&mut r.h, settings);
    r.log.take();
    search(&mut r, "qqx");
    assert!(r.log.take().is_empty());
}

#[test]
fn clicking_a_program_and_a_place() {
    let mut r = rig();
    r.p.toggle_start(&mut r.h, Instant::now());
    r.h.render_all();
    let row = r.p.start_row(&Item::App("browser.desktop".into()));
    let at = r.center(SurfaceId::StartMenu, row);
    r.click(at, MouseButton::Left);
    assert_eq!(r.log.take(), ["launch: browser.desktop None []"]);
    r.p.toggle_start(&mut r.h, Instant::now());
    r.h.render_all();
    let row = r.p.start_row(&Item::Place(Place::Home));
    let at = r.center(SurfaceId::StartMenu, row);
    r.click(at, MouseButton::Left);
    let calls = r.log.take();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].starts_with("launch: files.desktop None [\"file://"));
}

#[test]
fn right_click_pins_a_program() {
    let mut r = rig();
    r.p.toggle_start(&mut r.h, Instant::now());
    r.h.render_all();
    // Open "Zubehör" and pin the calculator from its context menu.
    let cat =
        r.p.start_row(&Item::Category(orbit_xdg::MenuCategory::Accessories));
    let at = r.center(SurfaceId::StartMenu, cat);
    r.click(at, MouseButton::Left);
    let row = r.p.start_row(&Item::App("calc.desktop".into()));
    let at = r.center(SurfaceId::StartMenu, row);
    r.click(at, MouseButton::Right);
    assert_eq!(r.h.app(SurfaceId::StartMenu).unwrap().popup_count(), 1);
    // Second entry of the menu is "Anheften".
    let menu_y = at.y + 4.0 + 24.0 + 12.0;
    r.click(Point::new(at.x + 20.0, menu_y), MouseButton::Left);
    assert!(r.p.start_model().is_pinned("calc.desktop"));
    assert!(r.log.take().is_empty());
}

#[test]
fn logout_asks_and_cancel_does_nothing() {
    let mut r = rig();
    r.p.toggle_start(&mut r.h, Instant::now());
    r.h.render_all();
    let row = r.p.start_row(&Item::Power(Power::Shutdown));
    let at = r.center(SurfaceId::StartMenu, row);
    r.click(at, MouseButton::Left);
    assert_eq!(r.p.confirm_open(), Some(Power::Shutdown));
    assert!(r.log.take().is_empty());
    r.p.cancel_confirm(&mut r.h);
    assert!(!r.h.is_shown(SurfaceId::Confirm));
    assert!(r.log.take().is_empty());
    r.p.toggle_start(&mut r.h, Instant::now());
    r.h.render_all();
    let row = r.p.start_row(&Item::Power(Power::Logout));
    let at = r.center(SurfaceId::StartMenu, row);
    r.click(at, MouseButton::Left);
    r.key(
        SurfaceId::Confirm,
        KeyEvent::press(Keysym::RETURN, Modifiers::NONE),
    );
    assert_eq!(r.log.take(), ["power: Logout"]);
    assert!(!r.h.is_shown(SurfaceId::Confirm));
}

#[test]
fn lock_needs_no_question() {
    let mut r = rig();
    r.p.toggle_start(&mut r.h, Instant::now());
    r.h.render_all();
    let row = r.p.start_row(&Item::Power(Power::Lock));
    let at = r.center(SurfaceId::StartMenu, row);
    r.click(at, MouseButton::Left);
    assert_eq!(r.log.take(), ["power: Lock"]);
}

#[test]
fn window_list_and_desktop_switcher_send_actions() {
    let mut r = rig();
    let tasks = r.p.bar_parts().unwrap().tasks;
    let rect = r.h.app(SurfaceId::Panel).unwrap().rect(tasks).unwrap();
    let first = Point::new(rect.x + 20.0, rect.y + rect.h / 2.0);
    r.click(first, MouseButton::Left);
    assert_eq!(r.log.take(), ["comp: window 1 activate"]);
    let second = Point::new(rect.x + rect.w * 0.75, rect.y + rect.h / 2.0);
    r.click(second, MouseButton::Left);
    assert_eq!(r.log.take(), ["comp: window 2 minimize"]);
    r.click(first, MouseButton::Middle);
    assert_eq!(r.log.take(), ["comp: window 1 close"]);
    r.click(first, MouseButton::Right);
    assert_eq!(r.h.app(SurfaceId::Panel).unwrap().popup_count(), 1);
    let sw = r.p.bar_parts().unwrap().switcher;
    let srect = r.h.app(SurfaceId::Panel).unwrap().rect(sw).unwrap();
    let third = Point::new(srect.x + 2.0 + 2.5 * 15.0, srect.y + srect.h / 2.0);
    r.click(third, MouseButton::Left);
    r.click(third, MouseButton::Left);
    assert_eq!(r.log.take(), ["comp: desktop 3"]);
}

#[test]
fn volume_wheel_and_popups() {
    let mut r = rig();
    let mut audio = orbit_system::audio::AudioState {
        available: orbit_system::Availability::Available,
        default_sink: Some("s".into()),
        ..Default::default()
    };
    audio.sinks.push(orbit_system::audio::AudioDevice {
        name: "s".into(),
        description: "Lautsprecher".into(),
        volume: 0.5,
        is_default: true,
        ..Default::default()
    });
    r.p.system_event(&mut r.h, orbit_system::Event::Audio(audio));
    r.h.render_all();
    let vol = r.center(SurfaceId::Panel, r.p.status_button(PopupKind::Volume));
    let t = r.later();
    r.h.pointer(vol, t);
    r.h.event(
        SurfaceId::Panel,
        Event::Scroll {
            pos: vol,
            delta: ScrollDelta::Lines { x: 0.0, y: 1.0 },
        },
        t,
    );
    r.p.process(&mut r.h);
    assert_eq!(r.log.take(), ["system: OutputVolume(0.55)"]);
    r.click(vol, MouseButton::Left);
    assert_eq!(r.p.popup_kind(), Some(PopupKind::Volume));
    let clock = r.center(SurfaceId::Panel, r.p.status_button(PopupKind::Clock));
    // A click outside closes the volume popup first, the next opens the
    // calendar.
    r.click(clock, MouseButton::Left);
    r.click(clock, MouseButton::Left);
    assert_eq!(r.p.popup_kind(), Some(PopupKind::Clock));
    // Layout indicator shows with two layouts.
    assert!(
        !r.h.app(SurfaceId::Panel)
            .unwrap()
            .props(r.p.status_button(PopupKind::Layout).unwrap())
            .unwrap()
            .hidden
    );
}

fn with_backlight(value: u32) -> orbit_system::Event {
    orbit_system::Event::Backlight(orbit_system::backlight::BacklightState {
        available: orbit_system::Availability::Available,
        devices: vec![orbit_system::backlight::BacklightDevice {
            name: "panel".into(),
            kind: orbit_system::backlight::BacklightKind::Raw,
            brightness: value,
            max_brightness: 100,
        }],
    })
}

/// Every step of a drag comes back as an event; the thumb stays in the hand.
#[test]
fn brightness_follows_the_whole_drag() {
    let mut r = rig();
    r.p.system_event(&mut r.h, with_backlight(50));
    r.p.open_popup(&mut r.h, PopupKind::Battery);
    r.h.render_all();
    let row = r.p.level_slider().unwrap();
    let rect = r.h.app(SurfaceId::Panel).unwrap().rect(row).unwrap();
    let y = rect.y + rect.h / 2.0;
    let t = r.later();
    r.h.button(
        Point::new(rect.x + rect.w * 0.5, y),
        MouseButton::Left,
        true,
        t,
    );
    r.p.process(&mut r.h);
    let mut last = 0.0;
    for i in 1..=8 {
        let t = r.later();
        r.h.pointer(Point::new(rect.x + rect.w * (0.5 + 0.05 * i as f32), y), t);
        r.p.process(&mut r.h);
        let calls = r.log.take();
        let call = calls.iter().find_map(|c| {
            let v = c.strip_prefix("system: Brightness(")?;
            v.trim_end_matches(')').parse::<f64>().ok()
        });
        let v = call.unwrap_or_else(|| panic!("step {i}: {calls:?}"));
        assert!(v > last, "step {i}: {v} after {last}");
        last = v;
        r.p.system_event(&mut r.h, with_backlight((v * 100.0) as u32));
    }
    assert!(last > 0.85, "{last}");
    assert_eq!(r.p.level_slider(), Some(row));
}

fn bluetooth(devices: &[(&str, &str, bool)]) -> orbit_system::bluetooth::BluetoothState {
    use orbit_system::bluetooth::{Adapter, BluetoothState, Device, DeviceKind};
    BluetoothState {
        available: orbit_system::Availability::Available,
        adapters: vec![Adapter {
            path: "/hci0".into(),
            powered: true,
            ..Adapter::default()
        }],
        devices: devices
            .iter()
            .map(|(path, name, paired)| Device {
                path: (*path).into(),
                adapter: "/hci0".into(),
                address: "AA:BB:CC:DD:EE:FF".into(),
                name: (*name).into(),
                icon: String::new(),
                kind: DeviceKind::Other(String::new()),
                paired: *paired,
                trusted: false,
                connected: false,
                rssi: None,
                battery: None,
            })
            .collect(),
    }
}

#[test]
fn bluetooth_popup_searches_pairs_and_asks() {
    use orbit_system::bluetooth::{AgentRequest, AgentRequestKind, BluetoothEvent};
    use orbit_system::Event as E;
    let mut r = rig();
    let devices = [
        ("/a", "Maus", true),
        ("/b", "Kopfhörer", false),
        ("/c", "AA-BB-CC-DD-EE-FF", false),
    ];
    r.p.system_event(
        &mut r.h,
        E::Bluetooth(BluetoothEvent::Changed(bluetooth(&devices))),
    );
    assert_eq!(r.log.take(), ["system: BluetoothAgent"]);
    r.p.open_popup(&mut r.h, PopupKind::Bluetooth);
    r.h.render_all();
    assert_eq!(
        r.log.take(),
        ["system: BluetoothDiscovery { adapter: \"/hci0\", on: true }"]
    );
    // A device without a name is not offered.
    assert_eq!(r.p.bluetooth_row_of("/c"), None);
    let at = r.center(SurfaceId::Panel, r.p.bluetooth_row_of("/b"));
    r.click(at, MouseButton::Left);
    assert_eq!(r.log.take(), ["system: BluetoothPair { device: \"/b\" }"]);
    r.p.system_event(
        &mut r.h,
        E::Bluetooth(BluetoothEvent::AgentRequest(AgentRequest {
            id: 7,
            device: "/b".into(),
            device_name: "Kopfhörer".into(),
            kind: AgentRequestKind::Confirm(1234),
        })),
    );
    r.h.render_all();
    let yes = r.center(SurfaceId::Panel, r.p.bluetooth_answer_button(true));
    r.click(yes, MouseButton::Left);
    assert_eq!(
        r.log.take(),
        ["system: BluetoothReply { id: 7, reply: Accept }"]
    );
    // Closing the popup ends the search.
    r.p.close_popup(&mut r.h);
    assert_eq!(
        r.log.take(),
        ["system: BluetoothDiscovery { adapter: \"/hci0\", on: false }"]
    );
    // A question opens the popup; closing it says no.
    r.p.system_event(
        &mut r.h,
        E::Bluetooth(BluetoothEvent::AgentRequest(AgentRequest {
            id: 8,
            device: "/b".into(),
            device_name: String::new(),
            kind: AgentRequestKind::Authorize,
        })),
    );
    assert_eq!(r.p.popup_kind(), Some(PopupKind::Bluetooth));
    r.log.take();
    r.p.close_popup(&mut r.h);
    assert!(r
        .log
        .take()
        .contains(&"system: BluetoothReply { id: 8, reply: Reject }".to_owned()));
}

#[test]
fn enterprise_networks_open_the_settings_and_others_ask_here() {
    use orbit_system::network::{
        AccessPoint, Device, DeviceKind, DeviceState, Manager, NetworkEvent, NetworkState, Security,
    };
    let ap = |path: &str, ssid: &str, security| AccessPoint {
        path: path.into(),
        ssid: ssid.into(),
        ssid_bytes: ssid.into(),
        strength: 80,
        security,
        ..AccessPoint::default()
    };
    let mut r = rig();
    let state = NetworkState {
        available: orbit_system::Availability::Available,
        wireless_enabled: true,
        devices: vec![Device {
            path: "netd:wlan0".into(),
            interface: "wlan0".into(),
            kind: DeviceKind::Wifi,
            state: DeviceState::Disconnected,
            managed: true,
            manager: Manager::Supplicant { saves: true },
            hw_address: String::new(),
            speed: 0,
            active_connection: None,
            ip4: None,
            ip6: None,
            access_points: vec![
                ap("/edu", "EDU", Security::Enterprise),
                ap("/home", "Home", Security::WpaPersonal),
            ],
            last_scan: -1,
        }],
        ..NetworkState::default()
    };
    let event = orbit_system::Event::Network(NetworkEvent::Changed(state));
    r.p.system_event(&mut r.h, event.clone());
    r.p.open_popup(&mut r.h, PopupKind::Network);
    r.h.render_all();
    assert_eq!(
        r.log.take(),
        ["system: ScanWifi { device: \"netd:wlan0\" }"]
    );
    let home = r.center(SurfaceId::Panel, r.p.wifi_row("/home"));
    r.click(home, MouseButton::Left);
    for c in "geheim123".chars() {
        r.key(SurfaceId::Panel, KeyEvent::typed(c));
    }
    r.key(
        SurfaceId::Panel,
        KeyEvent::press(Keysym::RETURN, Modifiers::NONE),
    );
    let calls = r.log.take();
    assert!(calls[0].contains("ConnectWifi") && calls[0].contains("geheim123"));
    r.p.close_popup(&mut r.h);
    // Still connecting: nothing else starts.
    r.p.open_popup(&mut r.h, PopupKind::Network);
    r.h.render_all();
    r.log.take();
    let edu = r.center(SurfaceId::Panel, r.p.wifi_row("/edu"));
    r.click(edu, MouseButton::Left);
    assert!(r.log.take().is_empty());

    let mut r = rig();
    r.p.system_event(&mut r.h, event);
    r.p.open_popup(&mut r.h, PopupKind::Network);
    r.h.render_all();
    r.log.take();
    let edu = r.center(SurfaceId::Panel, r.p.wifi_row("/edu"));
    r.click(edu, MouseButton::Left);
    assert_eq!(r.log.take(), ["spawn: orbit-settings network"]);
    assert_eq!(r.p.popup_kind(), None);
}

#[test]
fn a_wireless_display_is_found_used_and_left() {
    let mut r = rig();
    let key = orbit_ipc::Event::Custom {
        name: "cast-menu".into(),
    };
    let symbol = |r: &mut Rig| {
        let id = r.p.status_button(PopupKind::Cast).unwrap();
        r.h.render_all();
        let app = r.h.app(SurfaceId::Panel).unwrap();
        !app.props(id).is_some_and(|p| p.hidden)
    };
    assert!(!symbol(&mut r));
    r.p.compositor_event(&mut r.h, &key);
    assert_eq!(r.p.popup_kind(), Some(PopupKind::Cast));
    assert_eq!(r.log.take(), ["cast: Search(true)"]);
    let tv = Display {
        id: "1".into(),
        name: "Fernseher".into(),
        model: "TV".into(),
        address: "10.0.0.2:8009".into(),
    };
    r.p.cast_event(&mut r.h, CastEvent::Found(tv.clone()));
    r.p.cast_event(&mut r.h, CastEvent::Found(tv));
    r.h.render_all();
    let row = r.center(SurfaceId::Panel, r.p.cast_row_of("1"));
    r.click(row, MouseButton::Left);
    let log = r.log.take();
    assert_eq!(log.len(), 1, "{log:?}");
    assert!(
        log[0].contains("Show") && log[0].contains("screen:OUT") && log[0].contains("sound: true")
    );
    r.p.cast_event(&mut r.h, CastEvent::Showing);
    // The sound follows once, then it is the user's.
    let mut audio = orbit_system::audio::AudioState::default();
    audio.sinks.push(orbit_system::audio::AudioDevice {
        name: "orbit-cast".into(),
        ..Default::default()
    });
    for _ in 0..2 {
        r.p.system_event(&mut r.h, orbit_system::Event::Audio(audio.clone()));
    }
    assert_eq!(r.log.take(), ["system: DefaultOutput(\"orbit-cast\")"]);
    r.p.compositor_event(&mut r.h, &key);
    assert_eq!(r.p.popup_kind(), None);
    assert_eq!(r.log.take(), ["cast: Search(false)"]);
    assert!(symbol(&mut r), "stays while the display is in use");
    r.p.cast_event(&mut r.h, CastEvent::Ended(Reason::Display));
    assert!(!symbol(&mut r));
}

fn symbol(key: &str, id: &str, title: &str) -> orbit_system::tray::TrayItem {
    orbit_system::tray::TrayItem {
        key: key.into(),
        id: id.into(),
        title: title.into(),
        icon: orbit_system::tray::Icon {
            name: "mail-unread".into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

#[test]
fn symbols_hide_behind_the_arrow_and_can_be_dragged() {
    use orbit_system::{tray::ItemStatus, Event as Sys};
    let mut r = rig();
    let items = vec![
        symbol(":1.1", "chat", "Chat"),
        symbol(":1.2", "chrome_status_icon_1", "Notizen"),
    ];
    let tray = orbit_system::tray::TrayState {
        items,
        ..Default::default()
    };
    assert_eq!(r.p.tray_arrow(), None);
    r.p.system_event(&mut r.h, Sys::Tray(tray.clone()));
    r.h.render_all();
    assert_eq!(r.p.visible_symbols(), Vec::<String>::new());
    let arrow = r.center(SurfaceId::Panel, r.p.tray_arrow());
    r.click(arrow, MouseButton::Left);
    assert_eq!(r.p.popup_kind(), Some(PopupKind::Tray));

    // Out of the field into the bar, right of the arrow.
    let from = r.center(SurfaceId::Panel, r.p.symbol(":1.2"));
    r.drag(from, |r| {
        let arrow = r.center(SurfaceId::Panel, r.p.tray_arrow());
        Point::new(arrow.x + 20.0, arrow.y)
    });
    assert_eq!(r.p.visible_symbols(), ["Notizen"]);
    let file = r._dir.path().join("c/pinkstaros/desktop.toml");
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(saved.contains("tray = [\"Notizen\"]"), "{saved}");

    // One that needs attention shows up by itself.
    let mut urgent = tray;
    urgent.items[0].status = ItemStatus::NeedsAttention;
    r.p.system_event(&mut r.h, Sys::Tray(urgent.clone()));
    assert_eq!(r.p.visible_symbols(), ["chat", "Notizen"]);
    assert_eq!(r.p.popup_kind(), None, "nothing left behind the arrow");
    assert_eq!(r.p.tray_arrow(), None);

    // And back: the arrow comes out while something is dragged.
    urgent.items.remove(0);
    r.p.system_event(&mut r.h, Sys::Tray(urgent));
    r.h.render_all();
    let from = r.center(SurfaceId::Panel, r.p.symbol(":1.2"));
    r.drag(from, |r| r.center(SurfaceId::Panel, r.p.tray_arrow()));
    assert_eq!(r.p.visible_symbols(), Vec::<String>::new());
    assert!(r.p.tray_arrow().is_some());
}

#[test]
fn saving_follows_the_threshold_and_releases_on_mains_or_session_switch() {
    use orbit_system::{
        power::{Battery, PowerEvent, PowerProfile, PowerState},
        Availability::Available,
    };
    let mut r = rig();
    let mut p = PowerState {
        on_battery: true,
        session_active: true,
        logind: Available,
        upower: Available,
        profiles: Available,
        available_profiles: vec![PowerProfile::PowerSaver, PowerProfile::Balanced],
        battery: Some(Battery {
            percentage: 19.0,
            ..Battery::default()
        }),
        ..PowerState::default()
    };
    let send = |r: &mut Rig, p: &PowerState| {
        r.p.system_event(
            &mut r.h,
            orbit_system::Event::Power(PowerEvent::Changed(p.clone())),
        );
        r.log
            .take()
            .into_iter()
            .filter(|s| s.contains("HoldSaver"))
            .collect::<Vec<_>>()
    };
    assert!(send(&mut r, &p).is_empty());
    let mut settings = r.p.settings().clone();
    settings.saver_below = 20;
    r.p.set_settings(&mut r.h, settings.clone());
    assert!(r.log.take().iter().any(|s| s == "system: HoldSaver(true)"));
    p.active_profile = Some(PowerProfile::Balanced);
    assert!(send(&mut r, &p).is_empty());
    p.on_battery = false;
    assert_eq!(send(&mut r, &p), ["system: HoldSaver(false)"]);
    p.on_battery = true;
    p.battery.as_mut().unwrap().percentage = 20.0;
    assert!(send(&mut r, &p).is_empty());
    p.battery.as_mut().unwrap().percentage = 19.9;
    assert_eq!(send(&mut r, &p), ["system: HoldSaver(true)"]);
    p.session_active = false;
    assert_eq!(send(&mut r, &p), ["system: HoldSaver(false)"]);
    p.session_active = true;
    assert_eq!(send(&mut r, &p), ["system: HoldSaver(true)"]);
    settings.saver_below = 0;
    r.p.set_settings(&mut r.h, settings);
    assert!(r.log.take().iter().any(|s| s == "system: HoldSaver(false)"));
}

#[test]
fn scaled_panel_keeps_working_hit_targets() {
    let mut r = rig();
    let mut settings = r.p.settings().clone();
    settings.height = 54;
    r.p.set_settings(&mut r.h, settings);
    r.h.render_all();
    let scale = r.h.scale();
    let app = r.h.app(SurfaceId::Panel).unwrap();
    assert_eq!(app.scale(), 1.5 * scale);
    let orb = r.center(SurfaceId::Panel, r.p.bar_parts().map(|b| b.orb));
    r.click(orb, MouseButton::Left);
    assert!(r.h.is_shown(SurfaceId::StartMenu));
}
