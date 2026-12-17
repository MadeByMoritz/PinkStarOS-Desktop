// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! What the search of the start menu finds, and in which folders.

use std::path::PathBuf;

use orbit_i18n::tr;
use orbit_kit::widgets::{Button, Column, ListView, Switch, VecModel, VecRow};
use orbit_kit::{Action, ActionKind, App, WidgetId};
use orbit_settings::{DesktopSettings, Search as Settings};

use super::wifi_login::Pick;
use super::{list_current, list_height, set_disabled, set_rows, Ctx, Page};
use crate::backend::{Done, Job};
use crate::ui::form::Builder;

#[derive(Default)]
pub struct Search {
    folders: Vec<String>,
    settings: Option<WidgetId>,
    files: Option<WidgetId>,
    list: Option<WidgetId>,
    add: Option<WidgetId>,
    remove: Option<WidgetId>,
}

fn rows(folders: &[String]) -> Vec<VecRow> {
    folders
        .iter()
        .map(|f| match f.as_str() {
            "~" => VecRow::new(&[tr("Persönlicher Ordner")]).icon("user-home"),
            f => VecRow::new(&[f]).icon("folder"),
        })
        .collect()
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

impl Search {
    fn follow(&self, app: &mut App, on: bool) {
        let chosen = self.list.and_then(|l| list_current(app, l)).is_some();
        if let Some(id) = self.add {
            set_disabled(app, id, !on);
        }
        if let Some(id) = self.remove {
            set_disabled(app, id, !on || !chosen);
        }
    }

    fn change(&mut self, app: &mut App, cx: &mut Ctx<'_>, change: impl FnOnce(&mut Settings)) {
        let Some(now) = cx.save::<DesktopSettings>(|d| change(&mut d.search)) else {
            return;
        };
        self.folders = now.search.folders;
        if let Some(list) = self.list {
            set_rows(app, list, rows(&self.folders));
        }
        self.follow(app, now.search.files);
    }
}

impl Page for Search {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let now = cx.load::<DesktopSettings>().search;
        let s = b.section(page, tr("Startmenü"));
        let row = b.row(s, "search.settings");
        self.settings = Some(b.add(row, Switch::new("").on(now.settings)));
        let row = b.row(s, "search.files");
        self.files = Some(b.add(row, Switch::new("").on(now.files)));
        b.hint(
            row,
            tr("Gesucht wird nach Namen und nur auf diesem Rechner, nichts davon geht ins Internet. Programme findet die Suche immer."),
        );

        let s = b.section(page, tr("Orte"));
        let row = b.row(s, "search.folders");
        self.folders = now.folders;
        let list = b.add(
            row,
            ListView::new(VecModel::new(rows(&self.folders)))
                .columns(vec![Column::new(tr("Ordner"), 380.0)])
                .placeholder(tr("Ohne Ordner werden keine Dateien gefunden.")),
        );
        list_height(b.app, list, 5, true);
        self.list = Some(list);
        let line = b.line(row);
        self.add = Some(b.add(line, Button::new(tr("Hinzufügen …"))));
        self.remove = Some(b.add(line, Button::new(tr("Entfernen"))));
        b.hint(
            row,
            tr("Unterordner gehören dazu. Versteckte Ordner, Zwischenspeicher und andere Laufwerke in einem Ordner werden ausgelassen; ein Laufwerk lässt sich selbst hinzufügen."),
        );
        self.follow(b.app, now.files);
    }

    fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let src = Some(a.source);
        match &a.kind {
            ActionKind::Toggled(on) if src == self.settings => {
                self.change(app, cx, |s| s.settings = *on);
            }
            ActionKind::Toggled(on) if src == self.files => {
                self.change(app, cx, |s| s.files = *on);
            }
            ActionKind::Selected(_) if src == self.list => {
                let on = cx.load::<DesktopSettings>().search.files;
                self.follow(app, on);
            }
            ActionKind::Activated(_) if src == self.list => {}
            ActionKind::Clicked if src == self.add => {
                cx.out.jobs.push(Job::PickFile(Pick::SearchFolder));
            }
            ActionKind::Clicked if src == self.remove => {
                let Some(gone) = self
                    .list
                    .and_then(|l| list_current(app, l))
                    .and_then(|i| self.folders.get(i).cloned())
                else {
                    return true;
                };
                self.change(app, cx, |s| s.folders.retain(|f| *f != gone));
            }
            _ => return false,
        }
        true
    }

    fn done(&mut self, app: &mut App, cx: &mut Ctx<'_>, done: &Done) {
        let Done::Picked(Pick::SearchFolder, result) = done else {
            return;
        };
        match result {
            Ok(Some(folder)) => {
                let text = Settings::spelled(folder, &home());
                self.change(app, cx, |s| {
                    if !s.folders.contains(&text) {
                        s.folders.push(text);
                    }
                });
            }
            Ok(None) => {}
            Err(e) => cx.note(e.clone()),
        }
    }

    fn refresh(&mut self, _app: &mut App, _cx: &mut Ctx<'_>) {}
}
