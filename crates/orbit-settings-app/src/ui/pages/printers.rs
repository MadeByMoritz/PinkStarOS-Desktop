// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Printers: those that are set up, what they are printing, and new ones.

use orbit_i18n::tr;
use orbit_kit::widgets::{Button, Column, ListView, TextField, VecModel, VecRow};
use orbit_kit::{Action, ActionKind, App, WidgetId};

use super::{
    list_current, list_height, min_width, select_row, set_disabled, set_rows, set_text, Ctx, Page,
};
use crate::backend::print::{self, Answer, Found, Order, Printer, Printing, State};
use crate::backend::{Done, Job};
use crate::ui::form::Builder;

const FIELD: f32 = 320.0;
/// Ticks between two looks at the printers.
const EVERY: u32 = 3;

#[derive(Debug, Clone, Copy)]
struct Ids {
    list: WidgetId,
    default: WidgetId,
    test: WidgetId,
    pause: WidgetId,
    remove: WidgetId,
    jobs: WidgetId,
    cancel: WidgetId,
    search: WidgetId,
    found: WidgetId,
    add: WidgetId,
    address: WidgetId,
    add_address: WidgetId,
    hint: WidgetId,
}

#[derive(Default)]
pub struct Printers {
    ids: Option<Ids>,
    state: Printing,
    found: Vec<Found>,
    /// A change or a search is under way.
    busy: bool,
    ticks: u32,
}

fn status(p: &Printer) -> String {
    let base = match p.state {
        State::Idle => tr("Bereit"),
        State::Printing => tr("Druckt"),
        State::Stopped => tr("Angehalten"),
    };
    std::iter::once(base)
        .chain(p.troubles.iter().filter_map(|t| print::trouble(t)))
        .collect::<Vec<_>>()
        .join(", ")
}

fn printer_rows(state: &Printing) -> Vec<VecRow> {
    state
        .printers
        .iter()
        .map(|p| {
            let title = if p.default {
                tr!("{name} (Standard)", name = p.title)
            } else {
                p.title.clone()
            };
            VecRow::new(&[title, status(p), p.location.clone()])
                .icon("printer")
                .dimmed(p.state == State::Stopped)
        })
        .collect()
}

fn job_rows(state: &Printing) -> Vec<VecRow> {
    state
        .jobs
        .iter()
        .map(|j| {
            let title = state
                .printers
                .iter()
                .find(|p| p.name == j.printer)
                .map_or(&j.printer, |p| &p.title);
            let progress = if j.printing {
                tr("Druckt")
            } else {
                tr("Wartet")
            };
            VecRow::new(&[j.title.as_str(), title, j.user.as_str(), progress])
                .icon("document-print")
        })
        .collect()
}

impl Printers {
    fn order(&mut self, cx: &mut Ctx<'_>, order: Order) {
        cx.out.jobs.push(Job::Print(order));
    }

    fn printer(&self, app: &App) -> Option<&Printer> {
        self.state.printers.get(list_current(app, self.ids?.list)?)
    }

    fn follow(&self, app: &mut App) {
        let Some(ids) = self.ids else { return };
        let printer = self.printer(app).cloned();
        let none = printer.is_none();
        for (id, off) in [
            (ids.default, printer.as_ref().is_none_or(|p| p.default)),
            (ids.test, none),
            (ids.pause, none),
            (ids.remove, none),
            (ids.cancel, list_current(app, ids.jobs).is_none()),
            (ids.search, self.busy || !self.state.available),
            (ids.add, self.busy || list_current(app, ids.found).is_none()),
            (ids.add_address, self.busy || !self.state.available),
        ] {
            set_disabled(app, id, off);
        }
        let stopped = printer.is_some_and(|p| p.state == State::Stopped);
        let label = if stopped {
            tr("Fortsetzen")
        } else {
            tr("Anhalten")
        };
        app.with_widget::<Button, _>(ids.pause, |b, cx| b.set_label(cx, label));
    }

    fn show(&mut self, app: &mut App, state: &Printing) {
        let Some(ids) = self.ids else { return };
        let name = self.printer(app).map(|p| p.name.clone());
        let job = list_current(app, ids.jobs).and_then(|i| self.state.jobs.get(i).map(|j| j.id));
        self.state = state.clone();
        set_rows(app, ids.list, printer_rows(state));
        set_rows(app, ids.jobs, job_rows(state));
        let at = state
            .printers
            .iter()
            .position(|p| Some(&p.name) == name.as_ref());
        select_row(
            app,
            ids.list,
            at.or((!state.printers.is_empty()).then_some(0)),
        );
        let at = state.jobs.iter().position(|j| Some(j.id) == job);
        select_row(app, ids.jobs, at);
        let hint = if state.available {
            tr("Drucker der letzten zehn Jahre gehen ohne Treiber, im Netzwerk und am Kabel.")
        } else {
            tr("Der Druckdienst läuft nicht. Dafür muss das Paket cups installiert sein.")
        };
        set_text(app, ids.hint, hint);
        self.follow(app);
    }

    fn add_address(&mut self, app: &mut App, cx: &mut Ctx<'_>) {
        let Some(ids) = self.ids else { return };
        let text = app
            .widget::<TextField>(ids.address)
            .map(|f| f.text().trim().to_owned())
            .unwrap_or_default();
        if text.is_empty() {
            return;
        }
        // A bare name or address means the usual place.
        let uri = if text.contains("://") {
            text.clone()
        } else {
            format!("ipp://{text}/ipp/print")
        };
        self.busy = true;
        self.follow(app);
        self.order(cx, Order::Add(Found { uri, title: text }));
    }
}

impl Page for Printers {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let s = b.section(page, tr("Drucker"));
        let row = b.row(s, "print.printers");
        let list = b.add(
            row,
            ListView::new(VecModel::new(printer_rows(&self.state)))
                .columns(vec![
                    Column::new(tr("Drucker"), 190.0),
                    Column::new(tr("Status"), 140.0),
                    Column::new(tr("Standort"), 100.0),
                ])
                .placeholder(tr("Kein Drucker eingerichtet")),
        );
        list_height(b.app, list, 4, true);
        let line = b.line(row);
        let default = b.add(line, Button::new(tr("Als Standard")));
        let test = b.add(line, Button::new(tr("Testseite")));
        let pause = b.add(line, Button::new(tr("Anhalten")));
        let remove = b.add(line, Button::new(tr("Entfernen")));
        let hint = b.hint(row, "");

        let row = b.row(s, "print.jobs");
        let jobs = b.add(
            row,
            ListView::new(VecModel::new(job_rows(&self.state)))
                .columns(vec![
                    Column::new(tr("Dokument"), 160.0),
                    Column::new(tr("Drucker"), 130.0),
                    Column::new(tr("Benutzer"), 80.0),
                    Column::new(tr("Status"), 80.0),
                ])
                .placeholder(tr("Es wird nichts gedruckt")),
        );
        list_height(b.app, jobs, 4, true);
        let cancel = b.add(row, Button::new(tr("Auftrag abbrechen")));

        let s = b.section(page, tr("Drucker hinzufügen"));
        let row = b.row(s, "print.add");
        let search = b.add(row, Button::new(tr("Drucker suchen")));
        let found = b.add(
            row,
            ListView::new(VecModel::new(Vec::new())).placeholder(tr(
                "Einschalten, anschließen oder ins selbe Netz holen, dann suchen",
            )),
        );
        list_height(b.app, found, 4, false);
        min_width(b.app, found, 440.0);
        let add = b.add(row, Button::new(tr("Hinzufügen")));
        let row = b.row(s, "print.address");
        let line = b.line(row);
        let address = b.add(
            line,
            TextField::new("").placeholder("192.168.1.50").width(FIELD),
        );
        let add_address = b.add(line, Button::new(tr("Hinzufügen")));
        b.hint(
            row,
            tr("Adresse oder Name des Druckers im Netzwerk; auch ganze Adressen wie ipp://… gehen."),
        );
        self.ids = Some(Ids {
            list,
            default,
            test,
            pause,
            remove,
            jobs,
            cancel,
            search,
            found,
            add,
            address,
            add_address,
            hint,
        });
        let state = self.state.clone();
        self.show(b.app, &state);
        self.order(cx, Order::Load);
    }

    fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let Some(ids) = self.ids else { return false };
        let src = a.source;
        match &a.kind {
            ActionKind::Selected(_) if [ids.list, ids.jobs, ids.found].contains(&src) => {
                self.follow(app);
            }
            ActionKind::Clicked
                if [ids.default, ids.test, ids.pause, ids.remove].contains(&src) =>
            {
                let Some(p) = self.printer(app).cloned() else {
                    return true;
                };
                let order = if src == ids.default {
                    Order::Default(p.name)
                } else if src == ids.test {
                    Order::Test(p.name)
                } else if src == ids.pause {
                    Order::Pause(p.name, p.state != State::Stopped)
                } else {
                    Order::Remove(p.name)
                };
                self.order(cx, order);
            }
            ActionKind::Clicked if src == ids.cancel => {
                let job = list_current(app, ids.jobs).and_then(|i| self.state.jobs.get(i));
                if let Some(id) = job.map(|j| j.id) {
                    self.order(cx, Order::Cancel(id));
                }
            }
            ActionKind::Clicked if src == ids.search => {
                self.busy = true;
                self.follow(app);
                cx.note(tr("Drucker werden gesucht …"));
                self.order(cx, Order::Search);
            }
            ActionKind::Clicked if src == ids.add => {
                let found = list_current(app, ids.found).and_then(|i| self.found.get(i));
                if let Some(found) = found.cloned() {
                    self.busy = true;
                    self.follow(app);
                    self.order(cx, Order::Add(found));
                }
            }
            ActionKind::Clicked if src == ids.add_address => self.add_address(app, cx),
            ActionKind::Submitted(_) if src == ids.address => self.add_address(app, cx),
            _ => return false,
        }
        true
    }

    fn done(&mut self, app: &mut App, cx: &mut Ctx<'_>, done: &Done) {
        let Done::Print(result) = done else { return };
        match result {
            Ok(Answer::State(state)) => {
                self.busy = false;
                self.show(app, state);
            }
            Ok(Answer::Found(found)) => {
                self.busy = false;
                self.found = found.clone();
                if let Some(ids) = self.ids {
                    let rows = found
                        .iter()
                        .map(|f| VecRow::new(&[f.title.as_str()]).icon("printer"))
                        .collect();
                    set_rows(app, ids.found, rows);
                    select_row(app, ids.found, (!found.is_empty()).then_some(0));
                }
                if found.is_empty() {
                    cx.note(tr("Kein Drucker gefunden."));
                }
                self.follow(app);
            }
            Ok(Answer::Note(note)) => cx.note(note.clone()),
            Err(e) => {
                self.busy = false;
                cx.note(e.clone());
                self.follow(app);
            }
        }
    }

    fn refresh(&mut self, _app: &mut App, _cx: &mut Ctx<'_>) {}

    fn ticks(&self) -> bool {
        true
    }

    fn tick(&mut self, _app: &mut App, cx: &mut Ctx<'_>) {
        self.ticks += 1;
        if !self.busy && self.ticks.is_multiple_of(EVERY) {
            self.order(cx, Order::Load);
        }
    }
}
