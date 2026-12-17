// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Programs that start with the session.

use orbit_i18n::tr;
use orbit_kit::widgets::{Button, Column, ComboBox, ListView, Switch, TextField, VecModel, VecRow};
use orbit_kit::{Action, ActionKind, App, WidgetId};

use super::{list_current, list_height, min_width, select_row, set_disabled, set_on, set_rows};
use super::{Ctx, Page};
use crate::model::startup::Startup as Entry;
use crate::ui::form::Builder;

const WIDE: f32 = 320.0;

#[derive(Default)]
pub struct Startup {
    entries: Vec<Entry>,
    /// Desktop file IDs behind the choice of programs.
    programs: Vec<String>,
    list: Option<WidgetId>,
    enabled: Option<WidgetId>,
    remove: Option<WidgetId>,
    program: Option<WidgetId>,
    add_program: Option<WidgetId>,
    command: Option<WidgetId>,
    add_command: Option<WidgetId>,
}

fn rows(entries: &[Entry]) -> Vec<VecRow> {
    entries
        .iter()
        .map(|e| {
            let state = if e.enabled { tr("An") } else { tr("Aus") };
            VecRow::new(&[e.name.as_str(), state, e.command.as_str()])
                .icon(e.icon.as_deref().unwrap_or("application-x-executable"))
                .dimmed(!e.enabled)
        })
        .collect()
}

impl Startup {
    fn current(&self, app: &App) -> Option<&Entry> {
        self.entries.get(list_current(app, self.list?)?)
    }

    /// Points the controls below the list at the selected program.
    fn follow(&self, app: &mut App) {
        let entry = self.current(app).cloned();
        if let Some(id) = self.enabled {
            set_disabled(app, id, entry.is_none());
            set_on(app, id, entry.as_ref().is_some_and(|e| e.enabled));
        }
        if let Some(id) = self.remove {
            set_disabled(app, id, !entry.is_some_and(|e| e.own));
        }
    }

    /// Reads the entries again and selects the one called `file`.
    fn show(&mut self, app: &mut App, cx: &mut Ctx<'_>, file: Option<&str>) {
        self.entries = cx.backend.startup();
        if let Some(list) = self.list {
            set_rows(app, list, rows(&self.entries));
            let at = file.and_then(|f| self.entries.iter().position(|e| e.file == f));
            if file.is_some() {
                select_row(app, list, at);
            }
        }
        self.follow(app);
    }

    fn switch(&mut self, app: &mut App, cx: &mut Ctx<'_>, on: bool) {
        let Some(file) = self.current(app).map(|e| e.file.clone()) else {
            return;
        };
        let result = cx.backend.set_startup(&file, on);
        cx.fail(result);
        self.show(app, cx, Some(&file));
    }

    fn added(&mut self, app: &mut App, cx: &mut Ctx<'_>, result: Result<String, String>) {
        match result {
            Ok(file) => self.show(app, cx, Some(&file)),
            Err(e) => cx.note(e),
        }
    }

    fn add_typed(&mut self, app: &mut App, cx: &mut Ctx<'_>) {
        let Some(field) = self.command else { return };
        let text = app
            .widget::<TextField>(field)
            .map(|f| f.text().trim().to_owned())
            .unwrap_or_default();
        if text.is_empty() {
            return;
        }
        let result = cx.backend.add_startup_command(&text);
        if result.is_ok() {
            app.with_widget::<TextField, _>(field, |f, cx| f.set_text(cx, ""));
        }
        self.added(app, cx, result);
    }
}

impl Page for Startup {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        *self = Startup {
            entries: cx.backend.startup(),
            ..Startup::default()
        };
        let s = b.section(page, tr("Programme beim Anmelden"));
        let row = b.row(s, "startup.list");
        let list = b.add(
            row,
            ListView::new(VecModel::new(rows(&self.entries)))
                .columns(vec![
                    Column::new(tr("Programm"), 200.0),
                    Column::new(tr("Status"), 64.0),
                    Column::new(tr("Befehl"), 240.0),
                ])
                .placeholder(tr("Beim Anmelden startet nichts.")),
        );
        list_height(b.app, list, 8, true);
        self.list = Some(list);
        let line = b.line(row);
        self.enabled = Some(b.add(line, Switch::new(tr("Beim Anmelden starten"))));
        self.remove = Some(b.add(line, Button::new(tr("Entfernen"))));
        b.hint(
            row,
            tr("Was zum System gehört, lässt sich abschalten, aber nicht entfernen."),
        );

        let s = b.section(page, tr("Hinzufügen"));
        let mut programs: Vec<(String, String)> = cx
            .backend
            .apps()
            .in_menu()
            .map(|a| (a.name.clone(), a.id.clone()))
            .collect();
        programs.sort_by_key(|(name, _)| name.to_lowercase());
        let (names, ids): (Vec<String>, Vec<String>) = programs.into_iter().unzip();
        self.programs = ids;
        let row = b.row(s, "startup.program");
        let line = b.line(row);
        self.program = Some(b.add(line, ComboBox::new(&names).selected(0).width(WIDE)));
        self.add_program = Some(b.add(line, Button::new(tr("Hinzufügen"))));
        let row = b.row(s, "startup.command");
        let line = b.line(row);
        let field = b.add(line, TextField::new("").placeholder("~/skript.sh"));
        min_width(b.app, field, 200.0);
        self.command = Some(field);
        self.add_command = Some(b.add(line, Button::new(tr("Hinzufügen"))));
        self.follow(b.app);
    }

    fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let src = Some(a.source);
        match &a.kind {
            ActionKind::Selected(_) if src == self.list => self.follow(app),
            ActionKind::Activated(_) if src == self.list => {
                let on = self.current(app).is_some_and(|e| !e.enabled);
                self.switch(app, cx, on);
            }
            ActionKind::Toggled(on) if src == self.enabled => self.switch(app, cx, *on),
            ActionKind::Clicked if src == self.remove => {
                if let Some(file) = self.current(app).map(|e| e.file.clone()) {
                    let result = cx.backend.remove_startup(&file);
                    cx.fail(result);
                    self.show(app, cx, None);
                }
            }
            ActionKind::Clicked if src == self.add_program => {
                let chosen = self
                    .program
                    .and_then(|id| app.widget::<ComboBox>(id))
                    .and_then(ComboBox::selection)
                    .and_then(|i| self.programs.get(i).cloned());
                if let Some(id) = chosen {
                    let result = cx.backend.add_startup_program(&id);
                    self.added(app, cx, result);
                }
            }
            ActionKind::Clicked if src == self.add_command => self.add_typed(app, cx),
            ActionKind::Submitted(_) if src == self.command => self.add_typed(app, cx),
            _ => return false,
        }
        true
    }

    fn refresh(&mut self, _app: &mut App, _cx: &mut Ctx<'_>) {}
}
