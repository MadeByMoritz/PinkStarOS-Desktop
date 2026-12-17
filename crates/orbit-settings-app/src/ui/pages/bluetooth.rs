// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Bluetooth on and off, the known devices and the search for new ones.
//! Codes for pairing are asked by the panel's Bluetooth agent.

use orbit_i18n::tr;
use orbit_kit::layout::Spacer;
use orbit_kit::widgets::{Button, ButtonKind, Column, ListView, Switch, VecModel, VecRow};
use orbit_kit::{Action, ActionKind, App, WidgetId};
use orbit_settings::DesktopSettings;
use orbit_system::bluetooth::{BluetoothState, Device};

use super::{list_current, list_height, select_row, set_disabled, set_on, set_rows, Ctx, Page};
use crate::ui::form::Builder;

const ROWS_MIN: usize = 4;
const ROWS_MAX: usize = 8;

/// Connected devices first, then paired ones, then the rest by name.
pub fn ordered(devices: &[Device]) -> Vec<Device> {
    let mut list = devices.to_vec();
    list.sort_by(|a, b| {
        (b.connected, b.paired)
            .cmp(&(a.connected, a.paired))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.address.cmp(&b.address))
    });
    list
}

fn status(d: &Device) -> &'static str {
    if d.connected {
        tr("Verbunden")
    } else if d.paired {
        tr("Gekoppelt")
    } else {
        tr("Nicht gekoppelt")
    }
}

fn icon(d: &Device) -> &str {
    if d.icon.is_empty() {
        "bluetooth"
    } else {
        &d.icon
    }
}

fn rows(devices: &[Device]) -> Vec<VecRow> {
    devices
        .iter()
        .map(|d| {
            let name = if d.name.is_empty() {
                d.address.as_str()
            } else {
                d.name.as_str()
            };
            let battery = d.battery.map(|b| format!("{b} %")).unwrap_or_default();
            VecRow::new(&[name, status(d), battery.as_str()]).icon(icon(d))
        })
        .collect()
}

#[derive(Debug, Default, PartialEq)]
struct Shape {
    available: bool,
    adapter: Option<String>,
    powered: bool,
}

fn shape(s: &BluetoothState) -> Shape {
    Shape {
        available: s.available.is_available(),
        adapter: s.adapters.first().map(|a| a.path.clone()),
        powered: s.powered(),
    }
}

#[derive(Default)]
pub struct Bluetooth {
    shape: Shape,
    devices: Vec<Device>,
    power: Option<WidgetId>,
    list: Option<WidgetId>,
    pair: Option<WidgetId>,
    connect: Option<WidgetId>,
    disconnect: Option<WidgetId>,
    remove: Option<WidgetId>,
    search: Option<WidgetId>,
    receive: Option<WidgetId>,
    /// The search was started here and ends with the page.
    searching: bool,
}

impl Bluetooth {
    fn selected(&self, app: &App) -> Option<&Device> {
        self.list
            .and_then(|l| list_current(app, l))
            .and_then(|i| self.devices.get(i))
    }

    fn update_buttons(&self, app: &mut App, s: &BluetoothState) {
        let sel = self.selected(app);
        let on = s.powered();
        let states = [
            (self.pair, sel.is_some_and(|d| !d.paired)),
            (self.connect, sel.is_some_and(|d| d.paired && !d.connected)),
            (self.disconnect, sel.is_some_and(|d| d.connected)),
            (self.remove, sel.is_some()),
        ];
        for (id, enabled) in states {
            if let Some(id) = id {
                set_disabled(app, id, !(on && enabled));
            }
        }
        if let Some(id) = self.search {
            set_disabled(app, id, !on);
            let discovering = s.adapters.iter().any(|a| a.discovering);
            app.with_widget::<Button, _>(id, |b, cx| {
                if b.is_checked() != discovering {
                    b.set_checked(cx, discovering);
                }
            });
        }
    }

    fn adapter(cx: &Ctx<'_>) -> Option<String> {
        cx.backend
            .snap
            .bluetooth
            .adapters
            .first()
            .map(|a| a.path.clone())
    }
}

impl Page for Bluetooth {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let s = &cx.backend.snap.bluetooth;
        let searching = self.searching;
        *self = Bluetooth {
            shape: shape(s),
            devices: ordered(&s.devices),
            searching,
            ..Bluetooth::default()
        };
        let Some(adapter) = s.adapters.first().filter(|_| s.available.is_available()) else {
            let sec = b.section(page, tr("Bluetooth"));
            b.hint(
                sec,
                tr("Kein Bluetooth-Adapter gefunden, oder der Bluetooth-Dienst läuft nicht."),
            );
            return;
        };
        let sec = b.section(page, tr("Bluetooth"));
        let row = b.row(sec, "bt.power");
        self.power = Some(b.add(row, Switch::new("").on(s.powered())));
        if !adapter.name.is_empty() {
            b.hint(
                row,
                &tr!(
                    "Andere Geräte sehen diesen Rechner als „{name}“.",
                    name = adapter.name
                ),
            );
        }

        let sec = b.section(page, tr("Geräte"));
        let placeholder = if s.powered() {
            tr("Kein Gerät bekannt. „Suchen“ findet Geräte in der Nähe.")
        } else {
            tr("Bluetooth ist ausgeschaltet.")
        };
        let list = b.add(
            sec,
            ListView::new(VecModel::new(rows(&self.devices)))
                .columns(vec![
                    Column::new(tr("Gerät"), 264.0),
                    Column::new(tr("Status"), 144.0),
                    Column::new(tr("Akku"), 72.0),
                ])
                .placeholder(placeholder),
        );
        list_height(
            b.app,
            list,
            self.devices.len().clamp(ROWS_MIN, ROWS_MAX),
            true,
        );
        b.mark("bt.devices", list);
        self.list = Some(list);
        let line = b.line(sec);
        self.pair = Some(b.add(line, Button::new(tr("Koppeln"))));
        self.connect = Some(b.add(line, Button::new(tr("Verbinden"))));
        self.disconnect = Some(b.add(line, Button::new(tr("Trennen"))));
        self.remove = Some(b.add(line, Button::new(tr("Entfernen"))));
        b.add(line, Spacer::flexible());
        self.search = Some(b.add(line, Button::new(tr("Suchen")).kind(ButtonKind::Toggle)));
        b.hint(
            sec,
            tr("Verlangt ein Gerät beim Koppeln einen Code, fragt die Leiste danach."),
        );
        self.update_buttons(b.app, s);

        let sec = b.section(page, tr("Dateien"));
        let row = b.row(sec, "bt.receive");
        let on = cx.load::<DesktopSettings>().bluetooth.receive_files;
        self.receive = Some(b.add(row, Switch::new("").on(on)));
        b.hint(
            row,
            tr("Bei jeder Datei wird vorher gefragt. Sie landen im Ordner „Downloads“. Senden geht im Dateimanager mit der rechten Maustaste."),
        );
    }

    fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let src = Some(a.source);
        let device = self.selected(app).map(|d| d.path.clone());
        let now = match &a.kind {
            ActionKind::Toggled(on) if src == self.power => {
                let Some(adapter) = Self::adapter(cx) else {
                    return true;
                };
                cx.backend.bt_power(&adapter, *on)
            }
            ActionKind::Toggled(on) if src == self.receive => {
                cx.save::<DesktopSettings>(|d| d.bluetooth.receive_files = *on);
                return true;
            }
            ActionKind::Toggled(on) if src == self.search => {
                let Some(adapter) = Self::adapter(cx) else {
                    return true;
                };
                self.searching = *on;
                cx.backend.bt_discover(&adapter, *on)
            }
            ActionKind::Selected(_) if src == self.list => {
                self.update_buttons(app, &cx.backend.snap.bluetooth);
                return true;
            }
            ActionKind::Activated(i) if src == self.list => {
                let Some(d) = self.devices.get(*i) else {
                    return true;
                };
                let path = d.path.clone();
                if !d.paired {
                    cx.backend.bt_pair(&path)
                } else {
                    cx.backend.bt_connect(&path, !d.connected)
                }
            }
            ActionKind::Clicked if src == self.pair => match device {
                Some(d) => cx.backend.bt_pair(&d),
                None => None,
            },
            ActionKind::Clicked if src == self.connect => match device {
                Some(d) => cx.backend.bt_connect(&d, true),
                None => None,
            },
            ActionKind::Clicked if src == self.disconnect => match device {
                Some(d) => cx.backend.bt_connect(&d, false),
                None => None,
            },
            ActionKind::Clicked if src == self.remove => match device {
                Some(d) => cx.backend.bt_remove(&d),
                None => None,
            },
            _ => return false,
        };
        cx.changed(now);
        true
    }

    fn refresh(&mut self, app: &mut App, cx: &mut Ctx<'_>) {
        let s = &cx.backend.snap.bluetooth;
        if shape(s) != self.shape {
            cx.out.rebuild = true;
            return;
        }
        if let Some(id) = self.power {
            set_on(app, id, s.powered());
        }
        if let Some(list) = self.list {
            let previous = self.selected(app).map(|d| d.path.clone());
            let devices = ordered(&s.devices);
            set_rows(app, list, rows(&devices));
            let again = previous.and_then(|p| devices.iter().position(|d| d.path == p));
            self.devices = devices;
            select_row(app, list, again);
            list_height(
                app,
                list,
                self.devices.len().clamp(ROWS_MIN, ROWS_MAX),
                true,
            );
        }
        self.update_buttons(app, s);
    }

    fn leave(&mut self, cx: &mut Ctx<'_>) {
        if std::mem::take(&mut self.searching) {
            if let Some(adapter) = Self::adapter(cx) {
                let now = cx.backend.bt_discover(&adapter, false);
                cx.changed(now);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::demo;

    #[test]
    fn connected_and_paired_devices_come_first() {
        let mut devices = demo::snapshot().bluetooth.devices;
        devices.reverse();
        let names: Vec<String> = ordered(&devices).into_iter().map(|d| d.name).collect();
        assert_eq!(
            names,
            [
                "Kopfhörer Studio",
                "Maus Ergo",
                "Telefon von Kim",
                "Lautsprecher Mini"
            ]
        );
    }

    #[test]
    fn rows_show_state_and_battery() {
        let devices = ordered(&demo::snapshot().bluetooth.devices);
        let r = rows(&devices);
        assert_eq!(
            r[0],
            VecRow::new(&["Kopfhörer Studio", "Verbunden", "80 %"]).icon("audio-headphones")
        );
        assert_eq!(
            r[3],
            VecRow::new(&["Lautsprecher Mini", "Nicht gekoppelt", ""]).icon("audio-speakers")
        );
    }

    #[test]
    fn device_changes_keep_the_shape() {
        let mut s = demo::snapshot().bluetooth;
        let before = shape(&s);
        s.devices[0].connected = false;
        assert_eq!(shape(&s), before);
        s.adapters[0].powered = false;
        assert_ne!(shape(&s), before);
    }
}
