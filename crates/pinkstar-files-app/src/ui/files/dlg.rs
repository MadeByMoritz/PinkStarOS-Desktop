// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Small windows: messages, questions before deleting, bookmark names,
//! the application chooser, and the questions of running jobs.

use std::path::PathBuf;
use std::sync::mpsc;

use pinkstar_files::jobs::{ConflictAnswer, ErrorAnswer, Resolution};
use pinkstar_kit::geom::Size;
use pinkstar_kit::wayland::{Runtime, Window, WindowDesc};
use pinkstar_kit::widgets::{CheckBox, Label, ListView, TextField};
use pinkstar_kit::{Action, ActionKind, App};

use super::cmd::Picked;
use super::props::PropsState;
use super::{with, Files};
use crate::format;
use crate::launch::AppChoice;
use crate::ops::Kind;
use crate::rename::invalid_reason;
use crate::ui::dialogs::{self, Built};

pub enum DlgKind {
    Message,
    ConfirmDelete(Vec<Picked>),
    ConfirmEmptyTrash,
    BookmarkName {
        uri: String,
    },
    Chooser {
        mime: String,
        files: Vec<PathBuf>,
        apps: Vec<AppChoice>,
    },
    Conflict {
        reply: mpsc::Sender<ConflictAnswer>,
    },
    JobError {
        reply: mpsc::Sender<ErrorAnswer>,
    },
    Props(Box<PropsState>),
}

pub struct Dlg {
    pub win: Window,
    pub kind: DlgKind,
    pub built: Built,
}

/// The keyboard shortcuts, for the help.
const SHORTCUTS: &str = "\
Strg+T  neuer Tab · Strg+W  Tab schließen · Strg+Tab  nächster Tab
Alt+Links/Rechts  zurück/vor · Alt+Hoch oder Rücktaste  übergeordneter Ordner
Strg+L  Ort eingeben · Strg+F  suchen · F5  neu laden · F6  nächster Bereich
Strg+C/X/V  kopieren/ausschneiden/einfügen · Strg+Z  rückgängig
F2  umbenennen · Entf  Papierkorb · Umschalt+Entf  endgültig löschen
Strg+Umschalt+N  neuer Ordner · Strg+H  versteckte Dateien
Strg+1/2  Details/Symbole · Strg+Plus/Minus  Symbole größer/kleiner
Alt+Eingabe  Eigenschaften · Menütaste  Kontextmenü";

impl Files {
    /// Open a small window built by `build`.
    pub(crate) fn open_dialog(
        &mut self,
        rt: &mut Runtime,
        title: &str,
        size: Size,
        build: impl FnOnce(&mut App) -> Built,
        kind: DlgKind,
    ) -> Option<Window> {
        let mut built = None;
        let desc = WindowDesc::toplevel(title, super::APP_ID, size);
        let win = match rt.open_window(desc, |app| built = Some(build(app))) {
            Ok(w) => w,
            Err(e) => {
                tracing::error!("dialog not opened: {e}");
                return None;
            }
        };
        let weak = self.weak();
        rt.on_action(win, move |rt, a| {
            with(&weak, |f| f.dialog_action(rt, win, a))
        });
        let weak = self.weak();
        rt.on_close(win, move |rt| with(&weak, |f| f.dialog_closed(rt, win)));
        self.dialogs.push(Dlg {
            win,
            kind,
            built: built.unwrap_or_default(),
        });
        Some(win)
    }

    pub(crate) fn message(&mut self, rt: &mut Runtime, icon: &str, heading: &str, text: &str) {
        let lines = text.lines().count().max(1) as f32;
        let h = 150.0 + 20.0 * lines.min(12.0);
        let (icon, heading, text) = (icon.to_owned(), heading.to_owned(), text.to_owned());
        self.open_dialog(
            rt,
            "Dateien",
            Size::new(460.0, h),
            move |app| dialogs::message(app, &icon, &heading, &text, &["OK"], 0),
            DlgKind::Message,
        );
    }

    pub(crate) fn show_shortcuts(&mut self, rt: &mut Runtime) {
        self.open_dialog(
            rt,
            "Tastenkürzel",
            Size::new(640.0, 340.0),
            |app| {
                dialogs::message(
                    app,
                    "preferences-desktop-keyboard",
                    "Tastenkürzel",
                    SHORTCUTS,
                    &["OK"],
                    0,
                )
            },
            DlgKind::Message,
        );
    }

    pub(crate) fn confirm_delete(&mut self, rt: &mut Runtime, picked: Vec<Picked>) {
        let heading = match picked.as_slice() {
            [one] => format!("„{}“ endgültig löschen?", one.name.to_string_lossy()),
            many => format!("{} endgültig löschen?", format::objects(many.len())),
        };
        self.open_dialog(
            rt,
            "Endgültig löschen",
            Size::new(460.0, 180.0),
            move |app| {
                dialogs::message(
                    app,
                    "dialog-warning",
                    &heading,
                    "Gelöschtes lässt sich nicht wiederherstellen.",
                    &["&Löschen", "Abbrechen"],
                    1,
                )
            },
            DlgKind::ConfirmDelete(picked),
        );
    }

    pub(crate) fn confirm_empty_trash(&mut self, rt: &mut Runtime) {
        self.open_dialog(
            rt,
            "Papierkorb leeren",
            Size::new(460.0, 180.0),
            |app| {
                dialogs::message(
                    app,
                    "user-trash-full",
                    "Den Papierkorb leeren?",
                    "Alles darin wird endgültig gelöscht.",
                    &["&Leeren", "Abbrechen"],
                    1,
                )
            },
            DlgKind::ConfirmEmptyTrash,
        );
    }

    pub(crate) fn ask_bookmark_name(&mut self, rt: &mut Runtime, uri: String, label: &str) {
        let label = label.to_owned();
        let win = self.open_dialog(
            rt,
            "Lesezeichen umbenennen",
            Size::new(400.0, 160.0),
            move |app| dialogs::input(app, "Name des Lesezeichens:", &label, "&Umbenennen"),
            DlgKind::BookmarkName { uri },
        );
        if let Some(win) = win {
            self.select_field(rt, win);
        }
    }

    fn select_field(&mut self, rt: &mut Runtime, win: Window) {
        let Some(field) = self
            .dialogs
            .iter()
            .find(|d| d.win == win)
            .and_then(|d| d.built.field)
        else {
            return;
        };
        if let Some(app) = rt.ui(win) {
            app.with_widget::<TextField, _>(field, |f, cx| f.select_all(cx));
        }
    }

    pub(crate) fn choose_app(&mut self, rt: &mut Runtime, mime: String, files: Vec<PathBuf>) {
        let mut apps = self.launcher.candidates(&mime);
        for a in self.launcher.all_apps() {
            if !apps.iter().any(|b| b.id == a.id) {
                apps.push(a);
            }
        }
        let kind = self.deps.describe.borrow_mut().describe(&mime).to_string();
        let heading = match files.as_slice() {
            [one] => format!(
                "Womit soll „{}“ geöffnet werden?",
                one.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            ),
            many => format!(
                "Womit sollen {} geöffnet werden?",
                format::objects(many.len())
            ),
        };
        let rows: Vec<(String, Option<String>)> = apps
            .iter()
            .map(|a| (a.name.clone(), a.icon.clone()))
            .collect();
        self.open_dialog(
            rt,
            "Öffnen mit",
            Size::new(440.0, 480.0),
            move |app| dialogs::chooser(app, &heading, &rows, &kind),
            DlgKind::Chooser { mime, files, apps },
        );
    }

    pub(crate) fn close_dialog(&mut self, rt: &mut Runtime, win: Window) {
        if let Some(i) = self.dialogs.iter().position(|d| d.win == win) {
            let d = self.dialogs.remove(i);
            if let DlgKind::Props(p) = &d.kind {
                p.cancel.cancel();
            }
        }
        rt.close_window(win);
        if self.wins.is_empty() && self.jobs.is_empty() && self.dialogs.is_empty() {
            rt.quit();
        }
    }

    pub(crate) fn close_all_dialogs(&mut self, rt: &mut Runtime) {
        for w in self.dialogs.iter().map(|d| d.win).collect::<Vec<_>>() {
            self.dialog_closed(rt, w);
        }
    }

    /// The window manager closed a dialog: like its cancel button.
    fn dialog_closed(&mut self, rt: &mut Runtime, win: Window) {
        if let Some(d) = self.dialogs.iter().find(|d| d.win == win) {
            match &d.kind {
                DlgKind::Conflict { reply } => {
                    let _ = reply.send(ConflictAnswer {
                        resolution: Resolution::Cancel,
                        apply_to_all: false,
                    });
                }
                DlgKind::JobError { reply } => {
                    let _ = reply.send(ErrorAnswer::Abort);
                }
                _ => {}
            }
        }
        self.close_dialog(rt, win);
    }

    fn dialog_action(&mut self, rt: &mut Runtime, win: Window, action: Action) {
        let Some(i) = self.dialogs.iter().position(|d| d.win == win) else {
            return;
        };
        if matches!(self.dialogs[i].kind, DlgKind::Props(_)) {
            self.props_action(rt, win, action);
            return;
        }
        let built = self.dialogs[i].built.clone();
        let button = built.buttons.iter().position(|b| *b == action.source);
        match (&action.kind, button) {
            (ActionKind::Clicked, Some(b)) => self.dialog_button(rt, win, b),
            (ActionKind::Cancelled, _) => self.dialog_closed(rt, win),
            (ActionKind::TextChanged(t), _) if Some(action.source) == built.field => {
                let reason = invalid_reason(t);
                if let (Some(app), Some(hint)) = (rt.ui(win), built.hint) {
                    app.with_widget::<Label, _>(hint, |l, cx| {
                        l.set_text(cx, reason.unwrap_or(" "))
                    });
                    if let Some(ok) = built.buttons.first() {
                        app.update_props(*ok, |p| p.disabled = reason.is_some());
                    }
                }
            }
            (ActionKind::Activated(_), _) if Some(action.source) == built.list => {
                self.dialog_button(rt, win, 0);
            }
            _ => {}
        }
    }

    fn checked(rt: &mut Runtime, win: Window, check: Option<pinkstar_kit::WidgetId>) -> bool {
        check
            .and_then(|c| {
                rt.ui(win)
                    .and_then(|app| app.widget::<CheckBox>(c).map(CheckBox::is_checked))
            })
            .unwrap_or(false)
    }

    fn dialog_button(&mut self, rt: &mut Runtime, win: Window, b: usize) {
        let Some(i) = self.dialogs.iter().position(|d| d.win == win) else {
            return;
        };
        let built = self.dialogs[i].built.clone();
        let apply_all = Self::checked(rt, win, built.check);
        let field = built.field.and_then(|f| {
            rt.ui(win)
                .and_then(|app| app.widget::<TextField>(f).map(|t| t.text().to_owned()))
        });
        let list_row = built.list.and_then(|l| {
            rt.ui(win)
                .and_then(|app| app.widget::<ListView>(l).and_then(ListView::current))
        });
        let d = self.dialogs.remove(i);
        rt.close_window(win);
        match d.kind {
            DlgKind::Message | DlgKind::Props(_) => {}
            DlgKind::ConfirmDelete(picked) if b == 0 => {
                let items: Vec<_> = picked.iter().filter_map(|p| p.trash.clone()).collect();
                if items.len() == picked.len() {
                    self.spawn_job(rt, Kind::Purge(items));
                } else {
                    self.spawn_job(
                        rt,
                        Kind::Delete(picked.into_iter().map(|p| p.path).collect()),
                    );
                }
            }
            DlgKind::ConfirmEmptyTrash if b == 0 => self.spawn_job(rt, Kind::EmptyTrash),
            DlgKind::BookmarkName { uri } if b == 0 => {
                let text = field.unwrap_or_default();
                let label = text.trim();
                self.bookmarks
                    .set_label(&uri, (!label.is_empty()).then_some(label));
                self.save_bookmarks(rt);
            }
            DlgKind::Chooser { mime, files, apps } if b == 0 => {
                let Some(app) = list_row.and_then(|r| apps.get(r)) else {
                    return;
                };
                if apply_all {
                    if let Err(e) = self.launcher.set_default(&mime, &app.id) {
                        self.message(
                            rt,
                            "dialog-error",
                            "Die Zuordnung ließ sich nicht speichern.",
                            &e,
                        );
                    }
                }
                if let Err(e) = self.launcher.open_with(&app.id, &files) {
                    self.message(rt, "dialog-error", "Das Öffnen ging nicht.", &e);
                }
            }
            DlgKind::Conflict { reply } => {
                let resolution = match b {
                    0 => Resolution::Overwrite,
                    1 => Resolution::Skip,
                    2 => Resolution::KeepBoth,
                    _ => Resolution::Cancel,
                };
                let _ = reply.send(ConflictAnswer {
                    resolution,
                    apply_to_all: apply_all,
                });
            }
            DlgKind::JobError { reply } => {
                let answer = match b {
                    0 => ErrorAnswer::Retry,
                    1 => ErrorAnswer::Skip,
                    2 => ErrorAnswer::SkipAll,
                    _ => ErrorAnswer::Abort,
                };
                let _ = reply.send(answer);
            }
            _ => {}
        }
        if self.wins.is_empty() && self.jobs.is_empty() && self.dialogs.is_empty() {
            rt.quit();
        }
    }
}
