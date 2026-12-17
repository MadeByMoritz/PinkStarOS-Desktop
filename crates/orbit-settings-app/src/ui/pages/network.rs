// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Airplane mode, the Wi-Fi networks in reach and the wired connections.

use orbit_i18n::tr;
use orbit_kit::layout::Spacer;
use orbit_kit::widgets::{
    Button, ButtonKind, Column, Label, ListView, Switch, TextField, VecModel, VecRow,
};
use orbit_kit::{Action, ActionKind, App, WidgetId};
use orbit_system::network::{
    Device, DeviceKind, DeviceState, Manager, NetworkState, Security, WifiNetwork,
};

use super::dns::DnsForm;
use super::net_more::MoreForm;
use super::proxy::ProxyForm;
use super::wifi_login::LoginForm;
use super::{
    ellipsize, list_current, list_height, select_row, set_disabled, set_hidden, set_on, set_rows,
    set_text, Ctx, Page,
};
use crate::backend::Done;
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
        Security::Open => tr("Offen"),
        Security::Owe => tr("Offen, verschlüsselt"),
        Security::Wep => "WEP",
        Security::WpaPersonal => "WPA2",
        Security::Wpa3Personal => "WPA3",
        Security::Enterprise => tr("WPA2 Enterprise"),
    }
}

/// Why a password cannot work for `security`, checked before NetworkManager
/// tries for half a minute.
pub fn password_problem(security: Security, password: &str) -> Option<&'static str> {
    let n = password.chars().count();
    match security {
        Security::WpaPersonal | Security::Wpa3Personal if n < WPA_MIN => Some(tr(
            "Das Passwort ist zu kurz: WLAN-Passwörter haben mindestens 8 Zeichen.",
        )),
        Security::WpaPersonal | Security::Wpa3Personal if n > WPA_MAX => Some(tr(
            "Das Passwort ist zu lang: WLAN-Passwörter haben höchstens 63 Zeichen.",
        )),
        _ if n == 0 => Some(tr("Passwort eingeben.")),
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
            tr("Verbindet …")
        } else {
            tr("Verbunden")
        }
    } else if w.access_point.known {
        tr("Gespeichert")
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
            return tr!("Verbunden mit {n} Mbit/s", n = d.speed);
        }
        DeviceState::Activated => tr("Verbunden"),
        DeviceState::Unavailable => tr("Kein Kabel eingesteckt"),
        DeviceState::Disconnected => tr("Getrennt"),
        DeviceState::Connecting | DeviceState::NeedAuth => tr("Verbindet …"),
        DeviceState::Deactivating => tr("Trennt …"),
        DeviceState::Unmanaged => tr("Von einem anderen Dienst verwaltet"),
        DeviceState::Failed => tr("Verbindung fehlgeschlagen"),
        DeviceState::Unknown => tr("Unbekannt"),
    };
    base.to_owned()
}

fn wired_address(d: &Device) -> String {
    d.ip4
        .as_ref()
        .and_then(|ip| ip.addresses.first())
        .map(|(addr, prefix)| {
            tr!(
                "IPv4-Adresse {adresse}/{praefix}",
                adresse = addr,
                praefix = prefix
            )
        })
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
    /// Interface and address lines of the connected devices.
    details: Vec<(String, Vec<String>)>,
    /// Saved VPN profiles: path, name, active.
    vpns: Vec<(String, String, bool)>,
}

/// Whether a saved profile is a VPN.
fn is_vpn(kind: &str) -> bool {
    matches!(kind, "vpn" | "wireguard")
}

/// Address, gateway and DNS servers of every device that has them.
pub fn details(n: &NetworkState) -> Vec<(String, Vec<String>)> {
    n.devices
        .iter()
        .filter_map(|d| {
            let ip = d.ip4.as_ref()?;
            let mut lines = Vec::new();
            if let Some((addr, prefix)) = ip.addresses.first() {
                lines.push(tr!(
                    "IPv4-Adresse {adresse}/{praefix}",
                    adresse = addr,
                    praefix = prefix
                ));
            }
            if let Some(gateway) = &ip.gateway {
                lines.push(tr!("Gateway {adresse}", adresse = gateway));
            }
            if !ip.dns.is_empty() {
                lines.push(tr!("DNS-Server {liste}", liste = ip.dns.join(", ")));
            }
            if !d.hw_address.is_empty() {
                lines.push(tr!("Geräteadresse {adresse}", adresse = d.hw_address));
            }
            (!lines.is_empty()).then(|| (d.interface.clone(), lines))
        })
        .collect()
}

/// The saved VPN profiles with whether they are up.
pub fn vpns(n: &NetworkState) -> Vec<(String, String, bool)> {
    n.saved_connections
        .iter()
        .filter(|c| is_vpn(&c.kind))
        .map(|c| {
            let active = n.active_connections.iter().any(|a| a.connection == c.path);
            (c.path.clone(), c.id.clone(), active)
        })
        .collect()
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
        details: details(n),
        vpns: vpns(n),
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
    login: LoginForm,
    dns: DnsForm,
    proxy: ProxyForm,
    more: MoreForm,
    /// Looked for networks since the page was opened.
    scanned: bool,
    /// Enter another login for an enterprise network.
    change: Option<WidgetId>,
    /// Status labels of wired devices by device path.
    wired: Vec<(String, WidgetId, WidgetId)>,
    /// Switches of the VPN profiles by profile path.
    vpns: Vec<(String, WidgetId)>,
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
        let can_connect = sel.as_ref().is_some_and(|w| !w.access_point.connected);
        let enterprise = sel.as_ref().is_some_and(|w| {
            w.access_point.security == Security::Enterprise && w.access_point.known
        });
        let saved = sel.as_ref().and_then(|w| Self::saved_path(n, w)).is_some();
        for (id, enabled) in [
            (self.connect, can_connect),
            (self.disconnect, connected),
            (self.forget, saved),
            (self.change, enterprise),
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
            cx.note(tr!(
                "Verbindung mit „{name}“ wird aufgebaut …",
                name = ap.ssid
            ));
            return;
        }
        if ap.security == Security::Enterprise {
            self.close_ask(app);
            self.login.open(app, w);
            return;
        }
        let Some(ask) = self.ask else {
            return;
        };
        set_text(
            app,
            ask.label,
            &tr!("Passwort für „{name}“", name = ap.ssid),
        );
        app.with_widget::<TextField, _>(ask.field, |f, c| f.set_text(c, ""));
        self.login.close(app);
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
        cx.note(tr!(
            "Verbindung mit „{name}“ wird aufgebaut …",
            name = w.access_point.ssid
        ));
        self.close_ask(app);
    }

    fn build_wifi(&mut self, b: &mut Builder<'_>, page: WidgetId, n: &NetworkState) {
        let s = b.section(page, tr("WLAN-Netzwerke"));
        self.networks = n.wifi_networks();
        let placeholder = if n.wireless_enabled {
            tr("Kein Netzwerk in Reichweite.")
        } else {
            tr("WLAN ist ausgeschaltet.")
        };
        let list = b.add(
            s,
            ListView::new(VecModel::new(rows(n, &self.networks)))
                .columns(vec![
                    Column::new(tr("Netzwerk"), 232.0),
                    Column::new(tr("Status"), 112.0),
                    Column::new(tr("Signal"), 72.0),
                    Column::new(tr("Sicherheit"), 128.0),
                ])
                .placeholder(placeholder),
        );
        list_height(b.app, list, list_rows(self.networks.len()), true);
        b.mark("net.networks", list);
        self.list = Some(list);

        let line = b.line(s);
        self.connect = Some(b.add(line, Button::new(tr("Verbinden"))));
        self.disconnect = Some(b.add(line, Button::new(tr("Trennen"))));
        self.forget = Some(b.add(line, Button::new(tr("Vergessen"))));
        self.change = Some(b.add(line, Button::new(tr("Anmeldung ändern"))));
        b.add(line, Spacer::flexible());
        self.scan = Some(b.add(line, Button::new(tr("Neu suchen"))));

        let line = b.line(s);
        let label = b.add(line, Label::new(tr("Passwort")));
        let field = b.add(line, TextField::new("").password(true).width(240.0));
        let ok = b.add(line, Button::new(tr("Verbinden")).kind(ButtonKind::Default));
        let cancel = b.add(line, Button::new(tr("Abbrechen")));
        set_hidden(b.app, line, true);
        self.ask = Some(Ask {
            line,
            label,
            field,
            ok,
            cancel,
        });
        self.login.build(b, s);
        self.update_buttons(b.app, n);
    }
}

impl Page for Network {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let n = &cx.backend.snap.network;
        *self = Network {
            shape: shape(n),
            scanned: self.scanned,
            dns: std::mem::take(&mut self.dns),
            ..Network::default()
        };
        if !n.available.is_available() {
            let s = b.section(page, tr("Netzwerk"));
            b.hint(s, tr("Kein Netzwerkgerät gefunden."));
            return;
        }
        let s = b.section(page, tr("Funk"));
        let row = b.row(s, "net.airplane");
        self.airplane = Some(b.add(row, Switch::new("").on(n.airplane_mode())));
        b.hint(row, tr("Schaltet WLAN und Mobilfunk ab."));
        if self.shape.wifi {
            let row = b.row(s, "net.wifi");
            let wifi = b.add(row, Switch::new("").on(n.wireless_enabled));
            if !n.wireless_hardware_enabled {
                set_disabled(b.app, wifi, true);
                b.hint(row, tr("Der Funkschalter am Gerät ist aus."));
            }
            self.wifi = Some(wifi);
            self.build_wifi(b, page, n);
            self.more.build_wifi(b, page, n);
        }
        // Where nothing scans on its own; NetworkManager, iwd and ConnMan do.
        let silent: Vec<String> = n
            .devices
            .iter()
            .filter(|d| matches!(d.manager, Manager::Supplicant { .. }))
            .map(|d| d.path.clone())
            .collect();

        let volatile = n
            .devices
            .iter()
            .any(|d| d.manager == Manager::Supplicant { saves: false });
        if volatile {
            b.hint(
                s,
                tr("Dieses WLAN richtet ein anderes Programm ein. Was hier gewählt wird, gilt bis zum nächsten Start."),
            );
        }

        let wired: Vec<&Device> = n
            .devices
            .iter()
            .filter(|d| d.kind == DeviceKind::Ethernet)
            .collect();
        if !wired.is_empty() {
            let s = b.section(page, tr("Kabelgebunden"));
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

        let n = n.clone();
        self.more.build_edit(b, page, cx, &n);
        self.dns.build(b, page, cx);
        self.proxy.build(b, page, cx);

        let s = b.section(page, tr("VPN"));
        if self.shape.vpns.is_empty() {
            let row = b.row(s, "net.vpn");
            b.hint(row, tr("Keine VPN-Verbindung eingerichtet."));
        }
        for (i, (path, name, active)) in self.shape.vpns.clone().into_iter().enumerate() {
            let (row, content) = b.row_with(s, &ellipsize(&name, 24));
            if i == 0 {
                b.mark("net.vpn", row);
            }
            let switch = b.add(content, Switch::new("").on(active));
            self.vpns.push((path, switch));
        }
        if n.devices
            .iter()
            .any(|d| d.manager == Manager::NetworkManager)
        {
            self.more.build_import(b, s);
        }

        if !self.shape.details.is_empty() {
            let s = b.section(page, tr("Verbindungsdetails"));
            for (i, (interface, lines)) in self.shape.details.clone().into_iter().enumerate() {
                let (row, content) = b.row_with(s, &interface);
                if i == 0 {
                    b.mark("net.details", row);
                }
                for line in lines {
                    b.text(content, &line);
                }
            }
        }
        if !std::mem::replace(&mut self.scanned, true) {
            for device in silent {
                let now = cx.backend.scan(&device);
                cx.changed(now);
            }
        }
    }

    fn done(&mut self, app: &mut App, cx: &mut Ctx<'_>, done: &Done) {
        self.login.done(app, done);
        self.dns.done(app, cx, done);
        self.more.done(app, cx, done);
    }

    fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        if self.login.action(app, cx, a)
            || self.dns.action(app, cx, a)
            || self.proxy.action(app, cx, a)
            || self.more.action(app, cx, a)
        {
            return true;
        }
        let src = Some(a.source);
        let ask = self.ask;
        if let ActionKind::Toggled(on) = &a.kind {
            if let Some((path, _)) = self.vpns.iter().find(|(_, id)| Some(*id) == src) {
                let now = cx.backend.set_vpn(path, *on);
                cx.changed(now);
                return true;
            }
        }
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
            ActionKind::Clicked if src == self.change => {
                if let Some(w) = self.selected(app).cloned() {
                    self.close_ask(app);
                    self.login.open(app, w);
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
                cx.note(tr("Netzwerke werden gesucht …"));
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
        // A form someone fills in stays; closing it catches up.
        let typing = self.login.is_open() || self.asking.is_some() || self.more.busy(app);
        if shape(n) != self.shape && !typing {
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
            let again =
                previous.and_then(|p| networks.iter().position(|w| w.access_point.ssid_bytes == p));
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
    fn details_and_vpn_profiles_come_from_the_state() {
        let mut snap = demo::snapshot();
        let d = details(&snap.network);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].0, "wlan0");
        assert!(d[0].1.iter().any(|l| l.contains("192.168.178.42/24")));
        assert!(d[0].1.iter().any(|l| l.starts_with("DNS-Server")));
        let v = vpns(&snap.network);
        assert_eq!(v.len(), 1);
        assert!(!v[0].2);
        demo::set_vpn(&mut snap, &v[0].0, true);
        assert!(vpns(&snap.network)[0].2);
        demo::set_vpn(&mut snap, &v[0].0, false);
        assert!(!vpns(&snap.network)[0].2);
    }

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
