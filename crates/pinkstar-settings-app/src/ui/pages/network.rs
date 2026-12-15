// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Airplane mode, the Wi-Fi networks in reach and the wired connections.

use pinkstar_kit::layout::Spacer;
use pinkstar_kit::widgets::{
    Button, ButtonKind, Column, Label, ListView, Switch, TextField, VecModel, VecRow,
};
use pinkstar_kit::{Action, ActionKind, App, WidgetId};
use pinkstar_system::network::{
    Device, DeviceKind, DeviceState, NetworkState, Security, WifiNetwork,
};

use super::{
    list_current, list_height, select_row, set_disabled, set_hidden, set_on, set_rows, set_text,
    Ctx, Page,
};
use crate::ui::form::Builder;

const ROWS_MIN: usize = 4;
const ROWS_MAX: usize = 8;
/// WPA needs at least this many characters.
const WPA_MIN: usize = 8;
const WPA_MAX: usize = 63;

pub fn signal_icon(strength: u8) -> &'static str {
    match strength {
        75.. => "network-wireless-signal-excellent",
        50..=74 => "network-wireless-signal-good",
        25..=49 => "network-wireless-signal-ok",
        1..=24 => "network-wireless-signal-weak",
        0 => "network-wireless-signal-none",
    }
}

pub fn security_label(s: Security) -> &'static str {
    match s {
        Security::Open => "Offen",
        Security::Owe => "Offen, verschlüsselt",
        Security::Wep => "WEP",
        Security::WpaPersonal => "WPA2",
        Security::Wpa3Personal => "WPA3",
        Security::Enterprise => "WPA2 Enterprise",
    }
}

/// Why a password cannot work for `security`, checked before NetworkManager
/// tries for half a minute.
pub fn password_problem(security: Security, password: &str) -> Option<&'static str> {
    let n = password.chars().count();
    match security {
        Security::WpaPersonal | Security::Wpa3Personal if n < WPA_MIN => {
            Some("Das Passwort ist zu kurz, WLAN-Passwörter haben mindestens 8 Zeichen.")
        }
        Security::WpaPersonal | Security::Wpa3Personal if n > WPA_MAX => {
            Some("Das Passwort ist zu lang, WLAN-Passwörter haben höchstens 63 Zeichen.")
        }
        _ if n == 0 => Some("Bitte das Passwort eingeben."),
        _ => None,
    }
}

fn device_of<'a>(n: &'a NetworkState, path: &str) -> Option<&'a Device> {
    n.devices.iter().find(|d| d.path == path)
}

fn busy(state: DeviceState) -> bool {
    matches!(
        state,
        DeviceState::Connecting | DeviceState::NeedAuth | DeviceState::Deactivating
    )
}

fn status(n: &NetworkState, w: &WifiNetwork) -> &'static str {
    let state = device_of(n, &w.device).map_or(DeviceState::Unknown, |d| d.state);
    if w.access_point.connected {
        if busy(state) {
            "Verbindet …"
        } else {
            "Verbunden"
        }
    } else if w.access_point.known {
        "Gespeichert"
    } else {
        ""
    }
}

fn rows(n: &NetworkState, networks: &[WifiNetwork]) -> Vec<VecRow> {
    networks
        .iter()
        .map(|w| {
            let ap = &w.access_point;
            let strength = format!("{} %", ap.strength.min(100));
            VecRow::new(&[
                ap.ssid.as_str(),
                status(n, w),
                strength.as_str(),
                security_label(ap.security),
            ])
            .icon(signal_icon(ap.strength))
        })
        .collect()
}

/// The state line of a wired device.
pub fn wired_status(d: &Device) -> String {
    let base = match d.state {
        DeviceState::Activated if d.speed > 0 => {
            return format!("Verbunden mit {} Mbit/s", d.speed);
        }
        DeviceState::Activated => "Verbunden",
        DeviceState::Unavailable => "Kein Kabel eingesteckt",
        DeviceState::Disconnected => "Getrennt",
        DeviceState::Connecting | DeviceState::NeedAuth => "Verbindet …",
        DeviceState::Deactivating => "Trennt …",
        DeviceState::Unmanaged => "Nicht von NetworkManager verwaltet",
        DeviceState::Failed => "Verbindung fehlgeschlagen",
        DeviceState::Unknown => "Unbekannt",
    };
    base.to_owned()
}

fn wired_address(d: &Device) -> String {
    d.ip4
        .as_ref()
        .and_then(|ip| ip.addresses.first())
        .map(|(addr, prefix)| format!("IPv4-Adresse {addr}/{prefix}"))
        .unwrap_or_default()
}

fn list_rows(len: usize) -> usize {
    len.clamp(ROWS_MIN, ROWS_MAX)
}

/// What decides the widgets of the page.
#[derive(Debug, Default, PartialEq)]
struct Shape {
    available: bool,
    wifi: bool,
    wifi_on: bool,
    hardware: bool,
    wired: Vec<String>,
}

fn shape(n: &NetworkState) -> Shape {
    Shape {
        available: n.available.is_available(),
        wifi: n.devices.iter().any(|d| d.kind == DeviceKind::Wifi),
        wifi_on: n.wireless_enabled,
        hardware: n.wireless_hardware_enabled,
        wired: n
            .devices
            .iter()
            .filter(|d| d.kind == DeviceKind::Ethernet)
            .map(|d| d.path.clone())
            .collect(),
    }
}

/// The line that asks for a Wi-Fi password.
#[derive(Debug, Clone, Copy)]
struct Ask {
    line: WidgetId,
    label: WidgetId,
    field: WidgetId,
    ok: WidgetId,
    cancel: WidgetId,
}

#[derive(Default)]
pub struct Network {
    shape: Shape,
    networks: Vec<WifiNetwork>,
    airplane: Option<WidgetId>,
    wifi: Option<WidgetId>,
    list: Option<WidgetId>,
    connect: Option<WidgetId>,
    disconnect: Option<WidgetId>,
    forget: Option<WidgetId>,
    scan: Option<WidgetId>,
    ask: Option<Ask>,
    /// The network waiting for its password.
    asking: Option<WifiNetwork>,
    /// Status labels of wired devices by device path.
    wired: Vec<(String, WidgetId, WidgetId)>,
}

impl Network {
    fn selected(&self, app: &App) -> Option<&WifiNetwork> {
        self.list
            .and_then(|l| list_current(app, l))
            .and_then(|i| self.networks.get(i))
    }

    fn saved_path(n: &NetworkState, w: &WifiNetwork) -> Option<String> {
        n.saved_connections
            .iter()
            .find(|c| c.ssid.as_deref() == Some(w.access_point.ssid_bytes.as_slice()))
            .map(|c| c.path.clone())
    }

    fn update_buttons(&self, app: &mut App, n: &NetworkState) {
        let sel = self.selected(app).cloned();
        let connected = sel.as_ref().is_some_and(|w| w.access_point.connected);
        let can_connect = sel.as_ref().is_some_and(|w| {
            !w.access_point.connected
                && (w.access_point.known || w.access_point.security != Security::Enterprise)
        });
        let saved = sel.as_ref().and_then(|w| Self::saved_path(n, w)).is_some();
        for (id, enabled) in [
            (self.connect, can_connect),
            (self.disconnect, connected),
            (self.forget, saved),
            (self.scan, n.wireless_enabled),
        ] {
            if let Some(id) = id {
                set_disabled(app, id, !enabled);
            }
        }
    }

    fn connect(&mut self, app: &mut App, cx: &mut Ctx<'_>, w: WifiNetwork) {
        let ap = &w.access_point;
        if ap.connected {
            return;
        }
        if ap.known || !ap.security.needs_password() {
            let now = cx.backend.connect_wifi(&w.device, &ap.path, None);
            cx.changed(now);
            cx.note(format!("Verbinde mit „{}“ …", ap.ssid));
            return;
        }
        if ap.security == Security::Enterprise {
            cx.note("Netze mit Firmenanmeldung (802.1X) lassen sich hier nicht einrichten.");
            return;
        }
        let Some(ask) = self.ask else {
            return;
        };
        set_text(app, ask.label, &format!("Passwort für „{}“", ap.ssid));
        app.with_widget::<TextField, _>(ask.field, |f, c| f.set_text(c, ""));
        set_hidden(app, ask.line, false);
        app.set_focus(Some(ask.field));
        self.asking = Some(w);
    }

    fn close_ask(&mut self, app: &mut App) {
        self.asking = None;
        if let Some(ask) = self.ask {
            app.with_widget::<TextField, _>(ask.field, |f, c| f.set_text(c, ""));
            set_hidden(app, ask.line, true);
        }
    }

    fn submit(&mut self, app: &mut App, cx: &mut Ctx<'_>) {
        let (Some(ask), Some(w)) = (self.ask, self.asking.clone()) else {
            return;
        };
        let password = app
            .widget::<TextField>(ask.field)
            .map(|f| f.text().to_owned())
            .unwrap_or_default();
        if let Some(problem) = password_problem(w.access_point.security, &password) {
            cx.note(problem);
            return;
        }
        let now = cx
            .backend
            .connect_wifi(&w.device, &w.access_point.path, Some(password));
        cx.changed(now);
        cx.note(format!("Verbinde mit „{}“ …", w.access_point.ssid));
        self.close_ask(app);
    }

    fn build_wifi(&mut self, b: &mut Builder<'_>, page: WidgetId, n: &NetworkState) {
        let s = b.section(page, "WLAN-Netze");
        self.networks = n.wifi_networks();
        let placeholder = if n.wireless_enabled {
            "Keine Netze in Reichweite."
        } else {
            "WLAN ist ausgeschaltet."
        };
        let list = b.add(
            s,
            ListView::new(VecModel::new(rows(n, &self.networks)))
                .columns(vec![
                    Column::new("Netz", 232.0),
                    Column::new("Status", 112.0),
                    Column::new("Signal", 72.0),
                    Column::new("Sicherheit", 128.0),
                ])
                .placeholder(placeholder),
        );
        list_height(b.app, list, list_rows(self.networks.len()), true);
        b.mark("net.networks", list);
        self.list = Some(list);

        let line = b.line(s);
        self.connect = Some(b.add(line, Button::new("Verbinden")));
        self.disconnect = Some(b.add(line, Button::new("Trennen")));
        self.forget = Some(b.add(line, Button::new("Vergessen")));
        b.add(line, Spacer::flexible());
        self.scan = Some(b.add(line, Button::new("Neu suchen")));

        let line = b.line(s);
        let label = b.add(line, Label::new("Passwort"));
        let field = b.add(line, TextField::new("").password(true).width(240.0));
        let ok = b.add(line, Button::new("Verbinden").kind(ButtonKind::Default));
        let cancel = b.add(line, Button::new("Abbrechen"));
        set_hidden(b.app, line, true);
        self.ask = Some(Ask {
            line,
            label,
            field,
            ok,
            cancel,
        });
        self.update_buttons(b.app, n);
    }
}

impl Page for Network {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let n = &cx.backend.snap.network;
        *self = Network {
            shape: shape(n),
            ..Network::default()
        };
        if !n.available.is_available() {
            let s = b.section(page, "Netzwerk");
            b.hint(
                s,
                "NetworkManager läuft nicht, deshalb lassen sich Verbindungen hier nicht verwalten.",
            );
            return;
        }
        let s = b.section(page, "Funk");
        let row = b.row(s, "net.airplane");
        self.airplane = Some(b.add(row, Switch::new("").on(n.airplane_mode())));
        b.hint(row, "Schaltet WLAN und Mobilfunk ab.");
        if self.shape.wifi {
            let row = b.row(s, "net.wifi");
            let wifi = b.add(row, Switch::new("").on(n.wireless_enabled));
            if !n.wireless_hardware_enabled {
                set_disabled(b.app, wifi, true);
                b.hint(row, "Der Funkschalter am Gerät ist aus.");
            }
            self.wifi = Some(wifi);
            self.build_wifi(b, page, n);
        }

        let wired: Vec<&Device> = n
            .devices
            .iter()
            .filter(|d| d.kind == DeviceKind::Ethernet)
            .collect();
        if !wired.is_empty() {
            let s = b.section(page, "Kabelgebunden");
            for (i, d) in wired.iter().enumerate() {
                let content = if i == 0 {
                    b.row(s, "net.wired")
                } else {
                    b.row_with(s, &d.interface).1
                };
                let state = b.add(content, Label::new(&wired_status(d)));
                let address = b.hint(content, &wired_address(d));
                set_hidden(b.app, address, wired_address(d).is_empty());
                self.wired.push((d.path.clone(), state, address));
            }
        }
    }

    fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let src = Some(a.source);
        let ask = self.ask;
        match &a.kind {
            ActionKind::Toggled(on) if src == self.airplane => {
                let now = cx.backend.set_airplane(*on);
                cx.changed(now);
            }
            ActionKind::Toggled(on) if src == self.wifi => {
                let now = cx.backend.set_wifi(*on);
                cx.changed(now);
            }
            ActionKind::Selected(_) if src == self.list => {
                let n = &cx.backend.snap.network;
                self.update_buttons(app, n);
            }
            ActionKind::Activated(i) if src == self.list => {
                if let Some(w) = self.networks.get(*i).cloned() {
                    self.connect(app, cx, w);
                }
            }
            ActionKind::Clicked if src == self.connect => {
                if let Some(w) = self.selected(app).cloned() {
                    self.connect(app, cx, w);
                }
            }
            ActionKind::Clicked if src == self.disconnect => {
                if let Some(w) = self.selected(app).cloned() {
                    let now = cx.backend.disconnect(&w.device);
                    cx.changed(now);
                }
            }
            ActionKind::Clicked if src == self.forget => {
                let n = &cx.backend.snap.network;
                if let Some(path) = self.selected(app).and_then(|w| Self::saved_path(n, w)) {
                    let now = cx.backend.forget(&path);
                    cx.changed(now);
                }
            }
            ActionKind::Clicked if src == self.scan => {
                let devices: Vec<String> = cx
                    .backend
                    .snap
                    .network
                    .devices
                    .iter()
                    .filter(|d| d.kind == DeviceKind::Wifi)
                    .map(|d| d.path.clone())
                    .collect();
                for d in devices {
                    let now = cx.backend.scan(&d);
                    cx.changed(now);
                }
                cx.note("Suche nach Netzen …");
            }
            ActionKind::Submitted(_) if src == ask.map(|a| a.field) => self.submit(app, cx),
            ActionKind::Clicked if src == ask.map(|a| a.ok) => self.submit(app, cx),
            ActionKind::Clicked if src == ask.map(|a| a.cancel) => self.close_ask(app),
            _ => return false,
        }
        true
    }

    fn refresh(&mut self, app: &mut App, cx: &mut Ctx<'_>) {
        let n = &cx.backend.snap.network;
        if shape(n) != self.shape {
            cx.out.rebuild = true;
            return;
        }
        if let Some(id) = self.airplane {
            set_on(app, id, n.airplane_mode());
        }
        if let Some(id) = self.wifi {
            set_on(app, id, n.wireless_enabled);
        }
        if let Some(list) = self.list {
            let previous = self
                .selected(app)
                .map(|w| w.access_point.ssid_bytes.clone());
            let networks = n.wifi_networks();
            set_rows(app, list, rows(n, &networks));
            let again = previous.and_then(|p| {
                networks
                    .iter()
                    .position(|w| w.access_point.ssid_bytes == p)
            });
            self.networks = networks;
            select_row(app, list, again);
            list_height(app, list, list_rows(self.networks.len()), true);
            self.update_buttons(app, n);
        }
        for (path, state, address) in &self.wired {
            if let Some(d) = device_of(n, path) {
                set_text(app, *state, &wired_status(d));
                let addr = wired_address(d);
                set_text(app, *address, &addr);
                set_hidden(app, *address, addr.is_empty());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::demo;

    #[test]
    fn signal_bars_follow_strength() {
        assert_eq!(signal_icon(90), "network-wireless-signal-excellent");
        assert_eq!(signal_icon(50), "network-wireless-signal-good");
        assert_eq!(signal_icon(30), "network-wireless-signal-ok");
        assert_eq!(signal_icon(5), "network-wireless-signal-weak");
        assert_eq!(signal_icon(0), "network-wireless-signal-none");
    }

    #[test]
    fn passwords_are_checked_before_connecting() {
        assert!(password_problem(Security::WpaPersonal, "kurz").is_some());
        assert!(password_problem(Security::WpaPersonal, "lang genug").is_none());
        assert!(password_problem(Security::Wpa3Personal, &"x".repeat(64)).is_some());
        assert!(password_problem(Security::Wep, "").is_some());
        assert!(password_problem(Security::Wep, "abcde").is_none());
    }

    #[test]
    fn rows_show_state_and_security() {
        let n = demo::snapshot().network;
        let networks = n.wifi_networks();
        let r = rows(&n, &networks);
        assert_eq!(
            r[0],
            VecRow::new(&["Sternwarte", "Verbunden", "82 %", "WPA2"])
                .icon("network-wireless-signal-excellent")
        );
        let garden = networks
            .iter()
            .position(|w| w.access_point.ssid == "Gartenlaube")
            .unwrap_or_else(|| panic!("network"));
        assert_eq!(status(&n, &networks[garden]), "Gespeichert");
    }

    #[test]
    fn wired_states_read_well() {
        let mut d = demo::snapshot().network.devices[1].clone();
        assert_eq!(wired_status(&d), "Kein Kabel eingesteckt");
        d.state = DeviceState::Activated;
        d.speed = 1000;
        assert_eq!(wired_status(&d), "Verbunden mit 1000 Mbit/s");
        assert_eq!(wired_address(&d), "");
    }

    #[test]
    fn scan_results_keep_the_shape() {
        let mut n = demo::snapshot().network;
        let before = shape(&n);
        n.devices[0].access_points.pop();
        assert_eq!(shape(&n), before);
        n.wireless_enabled = false;
        assert_ne!(shape(&n), before);
    }
}
