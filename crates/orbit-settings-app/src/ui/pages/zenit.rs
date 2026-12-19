// SPDX-License-Identifier: LicenseRef-MOL-1.0
use super::{Ctx, Page};
use crate::backend::{
    zenit::{Check, Operation, Preview, Report},
    Done, Job,
};
use crate::ui::form::Builder;
use orbit_i18n::tr;
use orbit_kit::widgets::Button;
use orbit_kit::{Action, ActionKind, App, WidgetId};
use orbit_settings::{CircleScroll, InputSettings, Touchpad};

#[derive(Default)]
pub struct Zenit {
    report: Option<Result<Report, String>>,
    busy: Option<Operation>,
    buttons: Vec<(WidgetId, Operation)>,
    confirm: bool,
    expanded: bool,
    copy: Option<WidgetId>,
    history: Option<WidgetId>,
    show_all: bool,
    details: Option<WidgetId>,
    tune: Option<WidgetId>,
    previous: Option<Touchpad>,
}
impl Zenit {
    fn start(&mut self, cx: &mut Ctx<'_>, op: Operation) {
        self.busy = Some(op);
        self.confirm = false;
        cx.out.jobs.push(Job::Zenit(op));
    }
    fn button(&mut self, b: &mut Builder<'_>, parent: WidgetId, label: &str, op: Operation) {
        let id = b.add(parent, Button::new(label));
        self.buttons.push((id, op));
    }
}
fn check_text(c: &Check) -> String {
    let (h, m, _) = crate::model::format::time_of_day(c.at);
    let date = crate::model::format::short_date(c.at);
    let outcome = match c.outcome.as_str() {
        "clean" => tr("Kein Handlungsbedarf"),
        "applied" => tr("Änderungen angewendet"),
        "missing_source" => tr("Paketquellen prüfen"),
        "blocked" => tr("APT-Änderungen blockiert"),
        _ => tr("Prüfung fehlgeschlagen"),
    };
    format!("{date} · {h:02}:{m:02} UTC · {outcome}")
}
fn preview_text(p: &Preview) -> String {
    match p.state.as_str() {
        "ready" => tr("APT-Vorschau geprüft").into(),
        "changed" => tr("Paketversion geändert. Rücknahme gesperrt.").into(),
        "blocked" => tr!(
            "Gesperrt · Zusätzliche Paketänderungen {n}. Plan in APT prüfen.",
            n = p.extra
        ),
        "" => tr("Die Vorschau benötigt Zenit 1.3.").into(),
        _ => tr("APT-Vorschau fehlgeschlagen. Paketquellen prüfen.").into(),
    }
}
impl Page for Zenit {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        self.buttons.clear();
        self.details = None;
        self.copy = None;
        self.history = None;
        self.tune = None;
        let s = b.section(page, tr("Zenit · Gerätestatus"));
        let row = b.row(s, "zenit.scan");
        if self.report.is_none() && self.busy.is_none() {
            self.start(cx, Operation::Scan);
        }
        if let Some(op) = self.busy {
            b.text(
                row,
                if op == Operation::Wizard {
                    tr("Im Komet-Fenster fortfahren. Danach das Fenster schließen.")
                } else if matches!(op, Operation::Scan | Operation::Bios) {
                    tr("Hardware wird geprüft …")
                } else {
                    tr("Änderung läuft. Eventuell ist eine Anmeldung erforderlich.")
                },
            );
            return;
        }
        let Some(result) = self.report.clone() else {
            return;
        };
        let r = match result {
            Err(e) => {
                b.text(row, &e);
                self.button(b, row, tr("Erneut prüfen"), Operation::Scan);
                return;
            }
            Ok(v) => v,
        };
        b.text(
            row,
            &tr!(
                "Aktive Treiber · {n}     Installierte Pakete · {p}",
                n = r.drivers.len(),
                p = r.ready.len()
            ),
        );
        let line = b.line(row);
        self.button(b, line, tr("Erneut prüfen"), Operation::Scan);
        self.details = Some(b.add(
            line,
            Button::new(if self.expanded {
                tr("Details ausblenden")
            } else {
                tr("Treiber anzeigen")
            }),
        ));
        if self.expanded {
            for chunk in r.drivers.chunks(4) {
                b.hint(row, &chunk.join("  ·  "));
            }
            for pkg in &r.ready {
                b.text(row, pkg);
            }
        }
        if r.laptop {
            let (_, platform) = b.row_with(s, tr("Laptop-Profil"));
            let mut labels = r.platform.clone();
            labels.extend(r.cpu.iter().cloned());
            if labels.is_empty() {
                b.text(platform, tr("Automatische Komponentenerkennung"));
            } else {
                b.hint(platform, &labels.join(" · "));
            }
        }
        let (_, changes) = b.row_with(s, tr("Installationsplan"));
        if r.install.is_empty() && r.load.is_empty() && r.unavailable.is_empty() {
            b.text(
                changes,
                tr("Keine fehlenden Pakete in den unterstützten Profilen."),
            );
        }
        for pkg in &r.install {
            let label = tr!("Installieren · {paket}", paket = pkg);
            if let Some(v) = r.preview.versions.get(pkg) {
                b.text(changes, &format!("{label} · {v}"));
            } else {
                b.text(changes, &label);
            }
        }
        for m in &r.load {
            b.text(changes, &tr!("Treiber laden · {modul}", modul = m));
        }
        for pkg in &r.unavailable {
            b.text(changes, &tr!("Keine Paketquelle · {paket}", paket = pkg));
        }
        if !r.install.is_empty() {
            b.hint(changes, &preview_text(&r.preview));
        }
        if (!r.install.is_empty() && r.preview.state == "ready")
            || (r.install.is_empty() && !r.load.is_empty())
        {
            self.button(b, changes, tr("Jetzt anwenden"), Operation::Apply);
        }
        let row = b.row(s, "zenit.history");
        match &r.checks {
            None => {
                b.hint(row, tr("Verlauf nicht verfügbar."));
            }
            Some(list) if list.is_empty() => {
                b.hint(row, tr("Noch keine automatische Prüfung aufgezeichnet."));
            }
            Some(list) => {
                for c in list.iter().take(if self.show_all { 20 } else { 1 }) {
                    b.text(row, &check_text(c));
                    if c.installed > 0 || c.modules > 0 || c.unavailable > 0 {
                        b.hint(
                            row,
                            &tr!(
                                "Installiert {p} · Geladen {m} · Nicht verfügbar {u}",
                                p = c.installed,
                                m = c.modules,
                                u = c.unavailable
                            ),
                        );
                    }
                }
                if list.len() > 1 {
                    self.history = Some(b.add(
                        row,
                        Button::new(if self.show_all {
                            tr("Nur letzte Prüfung")
                        } else {
                            tr("Alle Prüfungen anzeigen")
                        }),
                    ));
                }
            }
        }
        self.copy = Some(b.add(row, Button::new(tr("Diagnose kopieren"))));
        b.hint(
            row,
            tr("Kopiert nur Anzahl und Automatikstatus, ohne Gerätekennungen."),
        );
        let s = b.section(page, tr("Systemfirmware"));
        let bios = b.row(s, "zenit.bios");
        if let Some(info) = r.bios {
            if !info.current.is_empty() {
                b.text(
                    bios,
                    &tr!("Installiert · {version}", version = info.current),
                );
            }
            let state = match info.state.as_str() {
                "available" => tr!(
                    "Verfügbar · {version}",
                    version = info.available.as_deref().unwrap_or_default()
                ),
                "missing" => tr("fwupd fehlt.").to_owned(),
                "pending" => tr("Neustart für das Update ausstehend.").to_owned(),
                "unsupported" => tr("Kein unterstütztes System-BIOS erkannt.").to_owned(),
                "ambiguous" => tr("Mehrere mögliche Geräte. Update gesperrt.").to_owned(),
                "no-offer" => tr("Kein Update im lokalen Katalog.").to_owned(),
                _ => tr("fwupd konnte nicht abgefragt werden.").to_owned(),
            };
            b.text(bios, &state);
            if !info.power_ok {
                b.hint(
                    bios,
                    tr("Netzteil anschließen und alle Systemakkus auf mindestens 50 % laden."),
                );
            }
            if matches!(
                info.state.as_str(),
                "available" | "no-offer" | "unsupported"
            ) {
                self.button(b, bios, tr("Assistent in Komet öffnen"), Operation::Wizard);
            }
        }
        b.hint(bios,tr("BIOS-Updates erfordern eine eigene Bestätigung. Sie sind von Automatik und Paketwiederherstellung ausgeschlossen."));
        self.button(b, bios, tr("BIOS prüfen"), Operation::Bios);
        let s = b.section(page, tr("Systemweite Regeln"));
        let auto = b.row(s, "zenit.auto");
        b.hint(auto,tr("Prüft nach dem Start und alle sechs Stunden. Installiert fehlende Treiber und Firmware aus APT für alle Benutzer."));
        self.button(
            b,
            auto,
            if r.automatic {
                tr("Automatik ausschalten")
            } else {
                tr("Automatik einschalten")
            },
            Operation::Auto(!r.automatic),
        );
        if r.sv9 {
            let (_, pad) = b.row_with(s, tr("Panasonic CF-SV9"));
            b.hint(pad,tr("Lädt hid_rmi für das runde Synaptics-Touchpad, falls kein Treiber gebunden ist. Die Gesten bleiben unter Maus und Touchpad einstellbar."));
            self.button(
                b,
                pad,
                if r.profile {
                    tr("Profil deaktivieren")
                } else {
                    tr("Profil aktivieren")
                },
                Operation::Profile(!r.profile),
            );
        }
        if r.sv9 {
            let (_, row) = b.row_with(s, tr("Touchpad-Profil"));
            b.hint(row,tr("Kreis-Scrolling mit normalem Tempo, kein Rand-Scrolling und Schutz vor Berührungen beim Tippen. Rücknahme bis zum Verlassen der Seite möglich."));
            self.tune = Some(b.add(
                row,
                Button::new(if self.previous.is_some() {
                    tr("Vorherige Werte wiederherstellen")
                } else {
                    tr("SV9-Empfehlung übernehmen")
                }),
            ));
        }
        let restore = b.row(s, "zenit.restore");
        if r.rollback.is_empty() {
            b.hint(
                restore,
                tr("Keine Installation zur Wiederherstellung verfügbar."),
            );
        } else {
            for (name, v) in r.rollback {
                b.text(restore, &format!("{name}  ·  {v}"));
            }
            b.hint(restore, &preview_text(&r.undo));
            if r.undo.state != "ready" {
                return;
            }
            b.hint(restore,tr("Entfernt die zuletzt hinzugefügten Pakete und stoppt die Automatik. Geräte können danach ausfallen."));
            self.button(
                b,
                restore,
                if self.confirm {
                    tr("Entfernen bestätigen")
                } else {
                    tr("Installation rückgängig machen")
                },
                Operation::Rollback,
            );
            if self.confirm {
                self.button(b, restore, tr("Abbrechen"), Operation::Scan);
            }
        }
    }
    fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        if a.kind != ActionKind::Clicked || self.busy.is_some() {
            return false;
        }
        if Some(a.source) == self.copy {
            if let Some(Ok(report)) = &self.report {
                app.copy(report.summary());
                cx.note(tr("Diagnose in die Zwischenablage kopiert."));
            }
            return true;
        } else if Some(a.source) == self.history {
            self.show_all = !self.show_all;
            self.confirm = false;
        } else if Some(a.source) == self.tune {
            let mut old = None;
            let saved = cx.save::<InputSettings>(|settings| {
                let pad = &mut settings.touchpad;
                if let Some(prev) = &self.previous {
                    pad.circle_scroll = prev.circle_scroll;
                    pad.scroll_speed = prev.scroll_speed;
                    pad.edge_scroll = prev.edge_scroll;
                    pad.disable_while_typing = prev.disable_while_typing;
                } else {
                    old = Some(pad.clone());
                    pad.circle_scroll = CircleScroll::Automatic;
                    pad.scroll_speed = 1.;
                    pad.edge_scroll = false;
                    pad.disable_while_typing = true;
                }
            });
            if saved.is_some() {
                self.previous = old;
            }
            self.confirm = false;
        } else if Some(a.source) == self.details {
            self.expanded = !self.expanded;
            self.confirm = false;
        } else if let Some(op) = self
            .buttons
            .iter()
            .find(|(id, _)| *id == a.source)
            .map(|p| p.1)
        {
            if op == Operation::Rollback && !self.confirm {
                self.confirm = true;
            } else {
                self.start(cx, op);
            }
        } else {
            return false;
        }
        cx.out.rebuild = true;
        true
    }
    fn done(&mut self, _: &mut App, cx: &mut Ctx<'_>, done: &Done) {
        if let Done::Zenit(r) = done {
            let op = self.busy.take();
            if r.is_ok() && op == Some(Operation::Apply) {
                cx.note(tr(
                    "Installation abgeschlossen. Manche Geräte benötigen einen Neustart.",
                ));
            }
            self.report = Some(r.as_ref().clone());
            cx.out.rebuild = true;
        }
    }
}
