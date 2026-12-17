// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! How full the drives are, what fills the home folder and what can go.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use orbit_i18n::tr;
use orbit_kit::widgets::{Button, Column, Label, ListView, ProgressBar, VecModel, VecRow};
use orbit_kit::{Action, ActionKind, App, WidgetId};

use super::{list_height, min_width, set_disabled, set_rows, set_text, Ctx, Page};
use crate::backend::storage::{Answer, Drive, Order, Part, Share};
use crate::backend::{Done, Job};
use crate::model::format;
use crate::ui::form::Builder;

#[derive(Default)]
pub struct Storage {
    drives: Option<Vec<Drive>>,
    shares: Vec<Share>,
    /// Keeps the adding up going.
    counting: Option<Arc<AtomicBool>>,
    list: Option<WidgetId>,
    state: Option<WidgetId>,
    trash: Option<WidgetId>,
    trash_size: Option<WidgetId>,
    previews: Option<WidgetId>,
}

fn part_name(part: Part) -> &'static str {
    match part {
        Part::Documents => tr("Dokumente"),
        Part::Pictures => tr("Bilder"),
        Part::Music => tr("Musik"),
        Part::Videos => tr("Videos"),
        Part::Download => tr("Downloads"),
        Part::Desktop => tr("Desktop"),
        Part::Trash => tr("Papierkorb"),
        Part::Cache => tr("Zwischenspeicher"),
        Part::Programs => tr("Daten von Programmen"),
        Part::Other => tr("Übrige Dateien"),
    }
}

fn part_icon(part: Part) -> &'static str {
    match part {
        Part::Documents => "folder-documents",
        Part::Pictures => "folder-pictures",
        Part::Music => "folder-music",
        Part::Videos => "folder-videos",
        Part::Download => "folder-download",
        Part::Desktop => "user-desktop",
        Part::Trash => "user-trash",
        Part::Cache => "folder-temp",
        Part::Programs => "application-x-executable",
        Part::Other => "folder",
    }
}

fn drive_name(path: &Path) -> String {
    if path == Path::new("/") {
        return tr("System").to_owned();
    }
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

fn drive_text(d: &Drive) -> String {
    tr!(
        "{frei} von {gesamt} frei",
        frei = format::bytes(d.free),
        gesamt = format::bytes(d.total)
    )
}

fn rows(shares: &[Share]) -> Vec<VecRow> {
    shares
        .iter()
        .map(|s| VecRow::new(&[part_name(s.part), &format::bytes(s.bytes)]).icon(part_icon(s.part)))
        .collect()
}

impl Storage {
    fn count(&mut self, cx: &mut Ctx<'_>) {
        self.stop();
        let on = Arc::new(AtomicBool::new(true));
        self.counting = Some(Arc::clone(&on));
        cx.out.jobs.push(Job::Storage(Order::Home(on)));
    }

    fn stop(&mut self) {
        if let Some(on) = self.counting.take() {
            on.store(false, Ordering::Relaxed);
        }
    }

    fn show_shares(&self, app: &mut App) {
        if let Some(list) = self.list {
            set_rows(app, list, rows(&self.shares));
        }
        let sum: u64 = self.shares.iter().map(|s| s.bytes).sum();
        if let Some(id) = self.state {
            let text = if self.counting.is_some() {
                tr("Wird berechnet …").to_owned()
            } else {
                tr!("Zusammen {summe}", summe = format::bytes(sum))
            };
            set_text(app, id, &text);
        }
        let trash = self.shares.iter().find(|s| s.part == Part::Trash);
        if let (Some(id), Some(share)) = (self.trash_size, trash) {
            set_text(app, id, &format::bytes(share.bytes));
        }
    }

    fn folder(&self, row: usize) -> Option<PathBuf> {
        self.shares.get(row)?.path.clone()
    }
}

impl Page for Storage {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let s = b.section(page, tr("Laufwerke"));
        match &self.drives {
            None => cx.out.jobs.push(Job::Storage(Order::Drives)),
            Some(drives) => {
                for (i, d) in drives.iter().enumerate() {
                    let (row, content) = b.row_with(s, &drive_name(&d.path));
                    if i == 0 {
                        b.mark("storage.drives", row);
                    }
                    let bar = b.add(content, ProgressBar::new(Some(d.filled())));
                    min_width(b.app, bar, 320.0);
                    b.add(content, Label::new(&drive_text(d)));
                }
            }
        }

        let s = b.section(page, tr("Persönlicher Ordner"));
        let row = b.row(s, "storage.home");
        let list = b.add(
            row,
            ListView::new(VecModel::new(rows(&self.shares)))
                .columns(vec![
                    Column::new(tr("Inhalt"), 240.0),
                    Column::new(tr("Größe"), 120.0),
                ])
                .placeholder(tr("Wird berechnet …")),
        );
        list_height(b.app, list, 10, true);
        self.list = Some(list);
        self.state = Some(b.hint(row, ""));

        let s = b.section(page, tr("Aufräumen"));
        let row = b.row(s, "storage.trash");
        let line = b.line(row);
        self.trash = Some(b.add(line, Button::new(tr("Papierkorb leeren"))));
        self.trash_size = Some(b.add(line, Label::new("")));
        let row = b.row(s, "storage.previews");
        self.previews = Some(b.add(row, Button::new(tr("Vorschaubilder löschen"))));
        b.hint(
            row,
            tr("Der Dateimanager legt sie beim nächsten Ansehen neu an."),
        );
        if self.shares.is_empty() && self.counting.is_none() {
            self.count(cx);
        }
        self.show_shares(b.app);
    }

    fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let src = Some(a.source);
        let order = match &a.kind {
            ActionKind::Activated(row) if src == self.list => {
                if let Some(path) = self.folder(*row) {
                    let words = vec!["orbit-files".to_owned(), path.display().to_string()];
                    let result = cx.backend.start(words);
                    cx.fail(result);
                }
                return true;
            }
            ActionKind::Selected(_) if src == self.list => return true,
            ActionKind::Clicked if src == self.trash => Order::EmptyTrash,
            ActionKind::Clicked if src == self.previews => Order::ClearPreviews,
            _ => return false,
        };
        set_disabled(app, a.source, true);
        cx.out.jobs.push(Job::Storage(order));
        true
    }

    fn done(&mut self, app: &mut App, cx: &mut Ctx<'_>, done: &Done) {
        let Done::Storage(answer) = done else {
            return;
        };
        match answer {
            Answer::Drives(drives) => {
                let new = self.drives.as_ref() != Some(drives);
                self.drives = Some(drives.clone());
                cx.out.rebuild |= new;
            }
            Answer::Home(shares) => {
                self.shares = shares.clone();
                self.counting = None;
                self.show_shares(app);
            }
            Answer::Cleared(result) => {
                for id in [self.trash, self.previews].into_iter().flatten() {
                    set_disabled(app, id, false);
                }
                match result {
                    Ok(()) => cx.note(tr("Aufgeräumt.")),
                    Err(e) => cx.note(e.clone()),
                }
                cx.out.jobs.push(Job::Storage(Order::Drives));
                self.count(cx);
            }
        }
    }

    fn refresh(&mut self, _app: &mut App, _cx: &mut Ctx<'_>) {}

    fn leave(&mut self, _cx: &mut Ctx<'_>) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drives_have_names_and_room() {
        assert_eq!(drive_name(Path::new("/")), "System");
        assert_eq!(drive_name(Path::new("/media/kim/Stick")), "Stick");
        let d = Drive {
            path: "/".into(),
            total: 4 << 30,
            free: 1 << 30,
        };
        assert_eq!(d.filled(), 0.75);
        assert_eq!(drive_text(&d), "1,0 GiB von 4,0 GiB frei");
    }
}
