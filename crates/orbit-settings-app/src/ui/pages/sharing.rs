// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! What other computers in the network may do here. All of it is off until
//! somebody switches it on.

use orbit_i18n::tr;
use orbit_kit::widgets::{Button, Column, ListView, Switch, TextField, VecModel, VecRow};
use orbit_kit::{Action, ActionKind, App, WidgetId};
use orbit_settings::Search;
use orbit_system::network::{Device, DeviceKind};

use super::{list_current, list_height, set_disabled, set_on, set_rows, set_text, Ctx, Page};
use crate::backend::share::{Order, Service, Sharing as State};
use crate::backend::{Done, Job};
use crate::ui::form::Builder;

#[derive(Default)]
pub struct Sharing {
    state: Option<State>,
    /// What other computers reach this one by.
    address: String,
    login: String,
    ssh: Option<WidgetId>,
    ssh_hint: Option<WidgetId>,
    files: Option<WidgetId>,
    files_hint: Option<WidgetId>,
    password: Option<WidgetId>,
    set_password: Option<WidgetId>,
    list: Option<WidgetId>,
    add: Option<WidgetId>,
    remove: Option<WidgetId>,
    writable: Option<WidgetId>,
}

/// The address in the home network, or the name of the machine.
fn address(cx: &Ctx<'_>) -> String {
    let devices = &cx.backend.snap.network.devices;
    let home = |d: &&Device| matches!(d.kind, DeviceKind::Wifi | DeviceKind::Ethernet);
    devices
        .iter()
        .filter(home)
        .find_map(|d| d.ip4.as_ref()?.addresses.first())
        .map(|(address, _)| address.clone())
        .or_else(|| std::fs::read_to_string("/proc/sys/kernel/hostname").ok())
        .map(|name| name.trim().to_owned())
        .unwrap_or_default()
}

impl Sharing {
    fn rows(&self) -> Vec<VecRow> {
        let home = std::env::var_os("HOME").unwrap_or_default();
        let folders = self.state.iter().flat_map(|s| &s.folders);
        folders
            .map(|s| {
                let access = if s.writable {
                    tr("Lesen und ändern")
                } else {
                    tr("Nur lesen")
                };
                let path = Search::spelled(&s.path, home.as_ref());
                VecRow::new(&[s.name.as_str(), access, &path]).icon("folder")
            })
            .collect()
    }

    fn chosen(&self, app: &App) -> Option<usize> {
        list_current(app, self.list?)
            .filter(|i| self.state.as_ref().is_some_and(|s| *i < s.folders.len()))
    }

    fn ssh_text(&self, ssh: Service) -> String {
        match ssh {
            Service::Missing => tr("Dafür fehlt das Paket openssh-server.").to_owned(),
            Service::Off => {
                tr("Andere Rechner können sich dann mit Name und Passwort eines Benutzerkontos anmelden.")
                    .to_owned()
            }
            Service::On => orbit_i18n::tr!(
                "Von einem anderen Rechner: ssh {name}@{adresse}. Wer Name und Passwort eines Benutzerkontos kennt, kommt hinein.",
                name = self.login,
                adresse = self.address
            ),
        }
    }

    fn files_text(&self, files: Service) -> String {
        match files {
            Service::Missing => tr("Dafür fehlt das Paket samba.").to_owned(),
            Service::Off => tr("Zeigt die Ordner unten anderen Rechnern im Netzwerk.").to_owned(),
            Service::On => orbit_i18n::tr!(
                "Windows findet sie unter \\\\{adresse}, Linux und macOS unter smb://{adresse}. Anmelden mit „{name}“ und dem Passwort für Freigaben.",
                adresse = self.address,
                name = self.login
            ),
        }
    }

    fn follow(&self, app: &mut App) {
        let files = self.state.as_ref().map_or(Service::Missing, |s| s.files);
        let usable = files != Service::Missing;
        let chosen = self.chosen(app);
        for id in [self.password, self.set_password, self.add]
            .into_iter()
            .flatten()
        {
            set_disabled(app, id, !usable);
        }
        for id in [self.remove, self.writable].into_iter().flatten() {
            set_disabled(app, id, !usable || chosen.is_none());
        }
        if let (Some(id), Some(s)) = (self.writable, &self.state) {
            let on = chosen.is_some_and(|i| s.folders[i].writable);
            set_on(app, id, on);
        }
    }

    fn show(&self, app: &mut App) {
        let (ssh, files) = self
            .state
            .as_ref()
            .map_or((Service::Missing, Service::Missing), |s| (s.ssh, s.files));
        for (switch, hint, now, text) in [
            (self.ssh, self.ssh_hint, ssh, self.ssh_text(ssh)),
            (self.files, self.files_hint, files, self.files_text(files)),
        ] {
            if let Some(id) = switch {
                set_disabled(app, id, now == Service::Missing);
                set_on(app, id, now == Service::On);
            }
            if let Some(id) = hint.filter(|_| self.state.is_some()) {
                set_text(app, id, &text);
            }
        }
        if let Some(list) = self.list {
            set_rows(app, list, self.rows());
        }
        self.follow(app);
    }
}

impl Page for Sharing {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        self.address = address(cx);
        self.login = cx.backend.snap.user.login.clone();

        let s = b.section(page, tr("Fernanmeldung"));
        let row = b.row(s, "share.ssh");
        self.ssh = Some(b.add(row, Switch::new("")));
        self.ssh_hint = Some(b.hint(row, ""));

        let s = b.section(page, tr("Ordner im Netzwerk"));
        let row = b.row(s, "share.files");
        self.files = Some(b.add(row, Switch::new("")));
        self.files_hint = Some(b.hint(row, ""));
        let row = b.row(s, "share.folders");
        let list = b.add(
            row,
            ListView::new(VecModel::new(self.rows()))
                .columns(vec![
                    Column::new(tr("Name"), 120.0),
                    Column::new(tr("Zugriff"), 120.0),
                    Column::new(tr("Ordner"), 150.0),
                ])
                .placeholder(tr("Es ist kein Ordner freigegeben.")),
        );
        list_height(b.app, list, 4, true);
        self.list = Some(list);
        let line = b.line(row);
        self.add = Some(b.add(line, Button::new(tr("Hinzufügen …"))));
        self.remove = Some(b.add(line, Button::new(tr("Entfernen"))));
        self.writable = Some(b.add(line, Switch::new(tr("Ändern erlauben"))));
        let row = b.row(s, "share.password");
        let line = b.line(row);
        self.password = Some(b.add(line, TextField::new("").password(true).width(200.0)));
        self.set_password = Some(b.add(line, Button::new(tr("Festlegen"))));
        b.hint(
            row,
            tr("Samba führt eigene Passwörter. Ohne eines kommt niemand an die Ordner; es muss nicht das der Anmeldung sein."),
        );
        if self.state.is_none() {
            cx.out.jobs.push(Job::Share(Order::Load));
        }
        self.show(b.app);
    }

    fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let src = Some(a.source);
        let chosen = self.chosen(app);
        let folder = chosen.and_then(|i| self.state.as_ref()?.folders.get(i).cloned());
        let order = match &a.kind {
            ActionKind::Toggled(on) if src == self.ssh => Order::Ssh(*on),
            ActionKind::Toggled(on) if src == self.files => Order::Files(*on),
            ActionKind::Toggled(on) if src == self.writable => {
                let Some(mut folder) = folder else {
                    return true;
                };
                folder.writable = *on;
                Order::Share(folder)
            }
            ActionKind::Selected(_) if src == self.list => {
                self.follow(app);
                return true;
            }
            ActionKind::Activated(_) if src == self.list => return true,
            ActionKind::Clicked if src == self.add => Order::Add,
            ActionKind::Clicked if src == self.remove => {
                let Some(folder) = folder else {
                    return true;
                };
                Order::Unshare(folder.name)
            }
            ActionKind::Clicked | ActionKind::Activated(_)
                if src == self.set_password || src == self.password =>
            {
                let Some(field) = self.password else {
                    return true;
                };
                let text = app
                    .with_widget::<TextField, _>(field, |f, cx| {
                        let text = f.text().to_owned();
                        f.set_text(cx, "");
                        text
                    })
                    .unwrap_or_default();
                if text.is_empty() {
                    cx.note(tr("Das Passwort ist leer."));
                    return true;
                }
                Order::Password(text)
            }
            ActionKind::TextChanged(_) if src == self.password => return true,
            _ => return false,
        };
        cx.out.jobs.push(Job::Share(order));
        true
    }

    fn done(&mut self, app: &mut App, cx: &mut Ctx<'_>, done: &Done) {
        let Done::Share(result, state) = done else {
            return;
        };
        if let Err(e) = result {
            cx.note(e.clone());
        }
        self.state = Some(state.clone());
        self.show(app);
    }

    fn refresh(&mut self, app: &mut App, cx: &mut Ctx<'_>) {
        let now = address(cx);
        if now != self.address {
            self.address = now;
            self.show(app);
        }
    }
}
