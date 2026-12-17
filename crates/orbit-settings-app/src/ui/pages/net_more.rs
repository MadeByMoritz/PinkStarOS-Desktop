// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The parts of the network page only NetworkManager offers: a network
//! that hides its name, an access point of one's own, sharing the password
//! as a picture, addresses by hand and VPN files.

use orbit_i18n::tr;
use orbit_kit::layout::{CrossAlign, Flex};
use orbit_kit::widgets::{Button, ComboBox, Switch, TextField};
use orbit_kit::{Action, ActionKind, App, WidgetId};
use orbit_system::network::{DeviceKind, Manager, NetworkState};

use super::{set_disabled, set_hidden, set_on, Ctx};
use crate::backend::nm::{self, Answer, Order, Profile};
use crate::backend::{Done, Job};
use crate::ui::form::Builder;
use crate::ui::widgets::qr::QrView;

const FIELD: f32 = 240.0;
/// WPA needs this many characters.
const PASSWORD: std::ops::RangeInclusive<usize> = 8..=63;

#[derive(Debug, Clone, Copy)]
struct Edit {
    choice: WidgetId,
    automatic: WidgetId,
    address: WidgetId,
    gateway: WidgetId,
    dns: WidgetId,
    autoconnect: WidgetId,
    metered: WidgetId,
    save: WidgetId,
}

#[derive(Default)]
pub struct MoreForm {
    /// Wi-Fi device NetworkManager looks after.
    device: Option<String>,
    hidden: Option<[WidgetId; 3]>,
    hotspot: Option<[WidgetId; 3]>,
    /// The connected Wi-Fi network's profile, button and place for the code.
    share: Option<(String, WidgetId, WidgetId)>,
    /// UUIDs behind the choice of connections.
    profiles: Vec<String>,
    edit: Option<Edit>,
    /// The connection whose values the fields show.
    shown: Option<Profile>,
    import: Option<WidgetId>,
}

fn text(app: &App, id: WidgetId) -> String {
    app.widget::<TextField>(id)
        .map(|f| f.text().trim().to_owned())
        .unwrap_or_default()
}

fn is_on(app: &App, id: WidgetId) -> bool {
    app.widget::<Switch>(id).is_some_and(Switch::is_on)
}

fn order(cx: &mut Ctx<'_>, order: Order) {
    cx.out.jobs.push(Job::Net(order));
}

/// Whether a password fits WPA; an open network has none.
fn fits(password: &str, may_be_empty: bool) -> bool {
    (may_be_empty && password.is_empty()) || PASSWORD.contains(&password.chars().count())
}

impl MoreForm {
    /// Rows below the list of Wi-Fi networks.
    pub fn build_wifi(&mut self, b: &mut Builder<'_>, page: WidgetId, n: &NetworkState) {
        let wifi = |d: &&orbit_system::network::Device| {
            d.kind == DeviceKind::Wifi && d.manager == Manager::NetworkManager
        };
        let Some(device) = n.devices.iter().find(wifi) else {
            return;
        };
        self.device = Some(device.path.clone());
        let s = b.section(page, tr("Weitere WLAN-Möglichkeiten"));

        let row = b.row(s, "net.hidden");
        let name = b.add(
            row,
            TextField::new("")
                .placeholder(tr("Name des Netzwerks"))
                .width(FIELD),
        );
        let password = b.add(
            row,
            TextField::new("")
                .placeholder(tr("Passwort, leer bei offenen Netzen"))
                .password(true)
                .width(FIELD),
        );
        let connect = b.add(row, Button::new(tr("Verbinden")));
        self.hidden = Some([name, password, connect]);

        let open = n.active_connections.iter().any(|c| nm::is_hotspot(&c.id));
        let row = b.row(s, "net.hotspot");
        let device_name = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
        let name = b.add(
            row,
            TextField::new(device_name.trim())
                .placeholder(tr("Name des Netzwerks"))
                .width(FIELD),
        );
        let password = b.add(
            row,
            TextField::new("")
                .placeholder(tr("Passwort, mindestens 8 Zeichen"))
                .password(true)
                .width(FIELD),
        );
        let switch = b.add(row, Switch::new(tr("Hotspot")).on(open));
        b.hint(
            row,
            tr("Teilt die Internetverbindung dieses Geräts mit anderen. Solange das WLAN selbst dafür gebraucht wird, ist es mit keinem anderen Netz verbunden."),
        );
        self.hotspot = Some([name, password, switch]);

        let current = n
            .active_connections
            .iter()
            .find(|c| c.kind == "802-11-wireless" && !nm::is_hotspot(&c.id))
            .and_then(|c| {
                let saved = n
                    .saved_connections
                    .iter()
                    .find(|s| s.path == c.connection)?;
                Some(saved.uuid.clone())
            });
        if let Some(uuid) = current {
            let row = b.row(s, "net.share");
            let button = b.add(row, Button::new(tr("QR-Code zeigen")));
            let place = b.add(row, Flex::column().cross(CrossAlign::Start));
            b.hint(
                row,
                tr("Ein Handy, das den Code mit der Kamera liest, ist sofort im selben WLAN."),
            );
            self.share = Some((uuid, button, place));
        }
    }

    /// The section for changing a saved connection.
    pub fn build_edit(
        &mut self,
        b: &mut Builder<'_>,
        page: WidgetId,
        cx: &mut Ctx<'_>,
        n: &NetworkState,
    ) {
        let list: Vec<(String, String)> = n
            .saved_connections
            .iter()
            .filter(|c| matches!(c.kind.as_str(), "802-11-wireless" | "802-3-ethernet"))
            .filter(|c| !nm::is_hotspot(&c.id) && !c.uuid.is_empty())
            .map(|c| (c.uuid.clone(), c.id.clone()))
            .collect();
        if list.is_empty() {
            return;
        }
        let names: Vec<&str> = list.iter().map(|(_, name)| name.as_str()).collect();
        let kept = self.shown.as_ref().map(|p| p.uuid.clone());
        let at = kept
            .and_then(|uuid| list.iter().position(|(u, _)| *u == uuid))
            .unwrap_or(0);
        let s = b.section(page, tr("Verbindung einrichten"));
        let row = b.row(s, "net.edit");
        let choice = b.add(row, ComboBox::new(&names).selected(at).width(FIELD));
        let row = b.row(s, "net.addresses");
        let automatic = b.add(row, Switch::new(tr("Automatisch vom Netzwerk (DHCP)")));
        let field = |b: &mut Builder<'_>, hint: &str| {
            b.add(row, TextField::new("").placeholder(hint).width(FIELD))
        };
        let address = field(b, tr("Adresse, zum Beispiel 192.168.1.20/24"));
        let gateway = field(b, tr("Gateway, zum Beispiel 192.168.1.1"));
        let row = b.row(s, "net.own_dns");
        let dns = b.add(
            row,
            TextField::new("")
                .placeholder(tr("Leer: die des Netzwerks"))
                .width(FIELD),
        );
        let row = b.row(s, "net.behaviour");
        let autoconnect = b.add(row, Switch::new(tr("Von selbst verbinden")));
        let metered = b.add(row, Switch::new(tr("Getaktet, sparsam mit Daten umgehen")));
        let save = b.add(row, Button::new(tr("Speichern")));
        self.edit = Some(Edit {
            choice,
            automatic,
            address,
            gateway,
            dns,
            autoconnect,
            metered,
            save,
        });
        order(cx, Order::Load(list[at].0.clone()));
        self.profiles = list.into_iter().map(|(uuid, _)| uuid).collect();
    }

    /// The button below the VPN connections.
    pub fn build_import(&mut self, b: &mut Builder<'_>, section: WidgetId) {
        let row = b.row(section, "net.vpn_import");
        self.import = Some(b.add(row, Button::new(tr("Datei öffnen …"))));
        b.hint(
            row,
            tr("WireGuard (.conf) und OpenVPN (.ovpn). Die neue Verbindung erscheint oben und bleibt aus, bis du sie einschaltest."),
        );
    }

    fn show_profile(&mut self, app: &mut App, p: &Profile) {
        let Some(e) = self.edit else { return };
        set_on(app, e.automatic, p.automatic);
        set_on(app, e.autoconnect, p.autoconnect);
        set_on(app, e.metered, p.metered);
        for (id, value) in [
            (e.address, &p.address),
            (e.gateway, &p.gateway),
            (e.dns, &p.dns),
        ] {
            app.with_widget::<TextField, _>(id, |f, cx| f.set_text(cx, value));
        }
        for id in [e.address, e.gateway] {
            set_hidden(app, id, p.automatic);
        }
        self.shown = Some(p.clone());
    }

    fn save(&self, app: &App, cx: &mut Ctx<'_>) {
        let (Some(e), Some(old)) = (self.edit, &self.shown) else {
            return;
        };
        let p = Profile {
            uuid: old.uuid.clone(),
            automatic: is_on(app, e.automatic),
            address: text(app, e.address),
            gateway: text(app, e.gateway),
            dns: text(app, e.dns),
            autoconnect: is_on(app, e.autoconnect),
            metered: is_on(app, e.metered),
        };
        match nm::problem(&p) {
            Some(problem) => cx.note(problem),
            None => order(cx, Order::Store(p)),
        }
    }

    fn connect_hidden(&self, app: &App, cx: &mut Ctx<'_>) {
        let (Some([name, password, _]), Some(device)) = (self.hidden, self.device.clone()) else {
            return;
        };
        let (ssid, password) = (text(app, name), text(app, password));
        if ssid.is_empty() {
            cx.note(tr("Den Namen des Netzwerks eingeben."));
        } else if !fits(&password, true) {
            cx.note(tr("WLAN-Passwörter haben 8 bis 63 Zeichen."));
        } else {
            order(
                cx,
                Order::Hidden {
                    device,
                    ssid,
                    password,
                },
            );
        }
    }

    fn switch_hotspot(&self, app: &mut App, cx: &mut Ctx<'_>, on: bool) {
        let (Some([name, password, switch]), Some(device)) = (self.hotspot, self.device.clone())
        else {
            return;
        };
        if !on {
            order(cx, Order::CloseHotspot);
            return;
        }
        let (ssid, password) = (text(app, name), text(app, password));
        if ssid.is_empty() || !fits(&password, false) {
            set_on(app, switch, false);
            cx.note(tr(
                "Der Hotspot braucht einen Namen und ein Passwort mit 8 bis 63 Zeichen.",
            ));
            return;
        }
        order(
            cx,
            Order::Hotspot {
                device,
                ssid,
                password,
            },
        );
    }

    pub fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let src = Some(a.source);
        let edit = self.edit;
        match &a.kind {
            ActionKind::Clicked if src == self.hidden.map(|h| h[2]) => self.connect_hidden(app, cx),
            ActionKind::Submitted(_) if src == self.hidden.map(|h| h[1]) => {
                self.connect_hidden(app, cx);
            }
            ActionKind::Toggled(on) if src == self.hotspot.map(|h| h[2]) => {
                self.switch_hotspot(app, cx, *on);
            }
            ActionKind::Clicked if src == self.share.as_ref().map(|s| s.1) => {
                if let Some((uuid, _, place)) = &self.share {
                    let shown = app.children(*place).to_vec();
                    if shown.is_empty() {
                        order(cx, Order::Secret(uuid.clone()));
                    }
                    for child in shown {
                        app.remove(child);
                    }
                }
            }
            ActionKind::Clicked if src == self.import => order(cx, Order::ImportVpn),
            ActionKind::Selected(Some(i)) if src == edit.map(|e| e.choice) => {
                if let Some(uuid) = self.profiles.get(*i) {
                    order(cx, Order::Load(uuid.clone()));
                }
            }
            ActionKind::Toggled(on) if src == edit.map(|e| e.automatic) => {
                if let Some(e) = edit {
                    set_hidden(app, e.address, *on);
                    set_hidden(app, e.gateway, *on);
                }
            }
            ActionKind::Toggled(_)
                if src == edit.map(|e| e.autoconnect) || src == edit.map(|e| e.metered) => {}
            ActionKind::Clicked if src == edit.map(|e| e.save) => self.save(app, cx),
            _ => return false,
        }
        true
    }

    pub fn done(&mut self, app: &mut App, cx: &mut Ctx<'_>, done: &Done) {
        let Done::Net(result) = done else { return };
        match result {
            Ok(Answer::Profile(p)) => self.show_profile(app, p),
            Ok(Answer::Secret(ssid, password)) => {
                if let Some((_, button, place)) = &self.share {
                    let code = QrView::new(&nm::share_text(ssid, password));
                    app.add_child(*place, code);
                    set_disabled(app, *button, false);
                }
            }
            Ok(Answer::Done(note)) => cx.note(note.clone()),
            Ok(Answer::Nothing) => {}
            Err(e) => {
                cx.note(e.clone());
                if let Some([_, _, switch]) = self.hotspot {
                    let n = &cx.backend.snap.network;
                    let open = n.active_connections.iter().any(|c| nm::is_hotspot(&c.id));
                    set_on(app, switch, open);
                }
            }
        }
    }

    /// Whether somebody is typing here, so the page must not be built anew.
    pub fn busy(&self, app: &App) -> bool {
        let fields = self.hidden.into_iter().chain(self.hotspot).map(|f| f[1]);
        let typed = fields.into_iter().any(|id| !text(app, id).is_empty());
        let changed = self.edit.zip(self.shown.as_ref()).is_some_and(|(e, p)| {
            text(app, e.address) != p.address
                || text(app, e.gateway) != p.gateway
                || text(app, e.dns) != p.dns
        });
        typed || changed
    }
}
