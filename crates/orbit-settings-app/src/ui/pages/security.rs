// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! What protects the machine itself. Says what is on, what that is good
//! for and what it does not do.

use orbit_automount::bolt::{Device, Level, Thunderbolt};
use orbit_i18n::tr;
use orbit_kit::widgets::{Button, Column, ListView, VecModel, VecRow};
use orbit_kit::{Action, ActionKind, App, WidgetId};

use super::{list_current, list_height, set_disabled, set_rows, set_text, Ctx, Page};
use crate::backend::security::{Order, SecureBoot, Security as State};
use crate::backend::{Done, Job};
use crate::ui::form::Builder;

#[derive(Default)]
pub struct Security {
    state: Option<State>,
    boot: Option<WidgetId>,
    boot_hint: Option<WidgetId>,
    guard: Option<WidgetId>,
    list: Option<WidgetId>,
    allow: Option<WidgetId>,
    once: Option<WidgetId>,
    forget: Option<WidgetId>,
}

/// The state in a word or two, and what it means.
fn boot_text(s: SecureBoot) -> (&'static str, &'static str) {
    match s {
        SecureBoot::On => (
            tr("An"),
            tr("Das UEFI startet nur signierte Systeme. Das schützt den Start, nicht die Dateien und nicht vor schädlichen Programmen."),
        ),
        SecureBoot::Off => (
            tr("Aus"),
            tr("Das UEFI startet jedes System, auch ein verändertes. Einschalten lässt es sich nur in den Einstellungen des UEFI."),
        ),
        SecureBoot::Setup => (
            tr("Aus, keine Schlüssel eingerichtet"),
            tr("Das UEFI startet jedes System, auch ein verändertes. Vor dem Einschalten müssen dort Schlüssel eingerichtet werden."),
        ),
        SecureBoot::Bypassed => (
            tr("An, aber umgangen"),
            tr("Das UEFI prüft nur den ersten Teil des Starts. Die Prüfung danach ist mit mokutil abgeschaltet, ein verändertes System startet also."),
        ),
        SecureBoot::NoUefi => (
            tr("Nicht vorhanden"),
            tr("Dieser Rechner wurde ohne UEFI gestartet. Den Start prüft dann niemand."),
        ),
        SecureBoot::Unknown => (
            tr("Unbekannt"),
            tr("Das UEFI gibt keine Auskunft. Ob der Start geprüft wird, ist offen."),
        ),
    }
}

fn guard_text(t: &Thunderbolt) -> &'static str {
    if !t.present && t.devices.is_empty() {
        return tr("Kein Anschluss gefunden. Manche melden sich erst, wenn ein Gerät steckt.");
    }
    if !t.service {
        return tr("Der Dienst bolt läuft nicht. Er kommt aus dem Paket bolt und verwaltet, welche Geräte erlaubt sind.");
    }
    match (t.level, t.guarded) {
        (Level::DisplayOnly, _) => {
            tr("Das UEFI lässt nur Bildschirme durch, andere Geräte funktionieren nicht.")
        }
        (Level::UsbOnly, _) => {
            tr("Das UEFI lässt nur Bildschirme und USB durch, andere Geräte funktionieren nicht.")
        }
        (Level::Open, true) => tr("Jedes Gerät wird sofort verbunden. Auf fremden Speicher kann es nicht zugreifen, das verhindert die IOMMU."),
        (Level::Open, false) => tr("Jedes Gerät wird sofort verbunden und kann den ganzen Arbeitsspeicher lesen, auch bei gesperrtem Bildschirm. Ändern lässt sich das nur im UEFI."),
        (Level::User | Level::Secure, true) => tr("Neue Geräte werden von selbst verbunden. Auf fremden Speicher können sie nicht zugreifen, das verhindert die IOMMU."),
        (Level::User, false) => tr("Neue Geräte brauchen eine Erlaubnis. Ein erlaubtes kann den ganzen Arbeitsspeicher lesen. Erkannt wird es nur an seiner Kennung, und die lässt sich fälschen."),
        (Level::Secure, false) => tr("Neue Geräte brauchen eine Erlaubnis. Ein erlaubtes kann den ganzen Arbeitsspeicher lesen."),
        (Level::Unknown, _) => tr("Ob neue Geräte eine Erlaubnis brauchen, ist nicht bekannt."),
    }
}

fn state_text(d: &Device) -> &'static str {
    match (d.connected, d.allowed, d.kept) {
        (true, true, true) => tr("Verbunden"),
        (true, true, false) => tr("Verbunden, nur dieses Mal"),
        (true, false, true) => tr("Nicht verbunden"),
        (true, false, false) => tr("Wartet auf Erlaubnis"),
        (false, _, _) => tr("Erlaubt, nicht angesteckt"),
    }
}

impl Security {
    fn devices(&self) -> &[Device] {
        self.state.as_ref().map_or(&[], |s| &s.thunderbolt.devices)
    }

    fn rows(&self) -> Vec<VecRow> {
        self.devices()
            .iter()
            .map(|d| VecRow::new(&[d.name.as_str(), &d.vendor, state_text(d)]))
            .collect()
    }

    fn chosen(&self, app: &App) -> Option<&Device> {
        self.devices().get(list_current(app, self.list?)?)
    }

    fn follow(&self, app: &mut App) {
        let chosen = self.chosen(app).cloned();
        let can = |f: fn(&Device) -> bool| chosen.as_ref().is_some_and(f);
        for (button, on) in [
            (self.allow, can(|d| !d.kept)),
            (self.once, can(Device::waits)),
            (self.forget, can(|d| d.kept)),
        ] {
            if let Some(id) = button {
                set_disabled(app, id, !on);
            }
        }
    }

    fn show(&self, app: &mut App) {
        if let Some(s) = &self.state {
            let (word, meaning) = boot_text(s.secure_boot);
            for (id, text) in [
                (self.boot, word),
                (self.boot_hint, meaning),
                (self.guard, guard_text(&s.thunderbolt)),
            ] {
                if let Some(id) = id {
                    set_text(app, id, text);
                }
            }
        }
        if let Some(list) = self.list {
            set_rows(app, list, self.rows());
        }
        self.follow(app);
    }
}

impl Page for Security {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let s = b.section(page, tr("Start des Rechners"));
        let row = b.row(s, "security.boot");
        self.boot = Some(b.text(row, ""));
        self.boot_hint = Some(b.hint(row, ""));

        let s = b.section(page, tr("Thunderbolt und USB4"));
        let row = b.row(s, "security.guard");
        self.guard = Some(b.text(row, ""));
        let list = b.add(
            s,
            ListView::new(VecModel::new(self.rows()))
                .columns(vec![
                    Column::new(tr("Name"), 220.0),
                    Column::new(tr("Hersteller"), 150.0),
                    Column::new(tr("Zustand"), 180.0),
                ])
                .placeholder(tr("Es ist kein Gerät bekannt.")),
        );
        list_height(b.app, list, 4, true);
        b.mark("security.thunderbolt", list);
        self.list = Some(list);
        let line = b.line(s);
        self.allow = Some(b.add(line, Button::new(tr("Immer erlauben"))));
        self.once = Some(b.add(line, Button::new(tr("Nur dieses Mal"))));
        self.forget = Some(b.add(line, Button::new(tr("Vergessen"))));
        cx.out.jobs.push(Job::Security(Order::Load));
        self.show(b.app);
    }

    fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let src = Some(a.source);
        if src == self.list {
            self.follow(app);
            return true;
        }
        if a.kind != ActionKind::Clicked {
            return false;
        }
        let Some(uid) = self.chosen(app).map(|d| d.uid.clone()) else {
            return false;
        };
        let order = if src == self.allow {
            Order::Allow(uid, true)
        } else if src == self.once {
            Order::Allow(uid, false)
        } else if src == self.forget {
            Order::Forget(uid)
        } else {
            return false;
        };
        cx.out.jobs.push(Job::Security(order));
        true
    }

    fn done(&mut self, app: &mut App, cx: &mut Ctx<'_>, done: &Done) {
        let Done::Security(result, state) = done else {
            return;
        };
        if let Err(e) = result {
            cx.note(e.clone());
        }
        self.state = Some(state.clone());
        self.show(app);
    }

    fn refresh(&mut self, _app: &mut App, _cx: &mut Ctx<'_>) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_called_safe_that_is_not() {
        let mut t = Thunderbolt {
            present: true,
            service: true,
            level: Level::User,
            ..Thunderbolt::default()
        };
        assert!(guard_text(&t).contains("Arbeitsspeicher lesen"));
        t.level = Level::Open;
        assert!(guard_text(&t).contains("sofort verbunden und kann"));
        t.level = Level::Unknown;
        t.guarded = true;
        assert!(guard_text(&t).contains("nicht bekannt"));
        t.service = false;
        assert!(guard_text(&t).contains("läuft nicht"));
        for s in [SecureBoot::Off, SecureBoot::Setup, SecureBoot::NoUefi] {
            assert!(!boot_text(s).0.starts_with("An"));
        }
        assert_ne!(boot_text(SecureBoot::Bypassed).0, "An");
        assert_eq!(boot_text(SecureBoot::Unknown).0, "Unbekannt");
    }
}
