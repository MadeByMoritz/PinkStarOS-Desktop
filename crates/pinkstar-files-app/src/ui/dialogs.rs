// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Widget trees of the small windows: questions, name input, conflicts,
//! errors, the job list and the application chooser. Each builder fills
//! an [`App`] and returns the ids the window logic needs.

use pinkstar_kit::geom::{Insets, Size};
use pinkstar_kit::layout::{CrossAlign, Flex, Grid, Surface};
use pinkstar_kit::widgets::{
    Button, ButtonKind, CheckBox, Column, Dialog, Image, Label, LabelStyle, ListView, ProgressBar,
    Separator, TextField, VecModel, VecRow,
};
use pinkstar_kit::{App, WidgetId};

/// Ids of a dialog with buttons, in the order they were given.
#[derive(Debug, Clone, Default)]
pub struct Built {
    pub root: Option<WidgetId>,
    pub buttons: Vec<WidgetId>,
    pub field: Option<WidgetId>,
    pub hint: Option<WidgetId>,
    pub check: Option<WidgetId>,
    pub list: Option<WidgetId>,
}

fn body_row(app: &mut App, body: WidgetId, icon: &str) -> WidgetId {
    let row = app.add_child(body, Flex::row().spacing(16.0).cross(CrossAlign::Start));
    app.add_child(row, Image::icon(icon, 48.0));
    let text = app.add_child(row, Flex::column().spacing(8.0));
    app.update_props(text, |p| p.flex = 1.0);
    text
}

fn buttons(app: &mut App, root: WidgetId, labels: &[&str], default: usize) -> Vec<WidgetId> {
    labels
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let b = Button::new(l);
            let b = if i == default {
                b.kind(ButtonKind::Default)
            } else {
                b
            };
            app.add_child(root, b)
        })
        .collect()
}

fn dialog_root(app: &mut App, default: usize, cancel: usize) -> WidgetId {
    app.add(Dialog::new().default_button(default).cancel_button(cancel))
}

/// A question or message: heading, text, buttons. The last button
/// cancels.
pub fn message(
    app: &mut App,
    icon: &str,
    heading: &str,
    text: &str,
    labels: &[&str],
    default: usize,
) -> Built {
    let root = dialog_root(app, default, labels.len().saturating_sub(1));
    let body = app.add_child(root, Flex::column().spacing(8.0));
    let col = body_row(app, body, icon);
    app.add_child(col, Label::paragraph(heading).style(LabelStyle::Heading));
    if !text.is_empty() {
        app.add_child(col, Label::paragraph(text));
    }
    let buttons = buttons(app, root, labels, default);
    app.set_root(root);
    Built {
        root: Some(root),
        buttons,
        ..Built::default()
    }
}

/// A name to type: label, field, a hint line for problems, buttons.
pub fn input(app: &mut App, heading: &str, text: &str, ok: &str) -> Built {
    let root = dialog_root(app, 0, 1);
    let body = app.add_child(root, Flex::column().spacing(8.0));
    app.add_child(body, Label::new(heading).style(LabelStyle::Bold));
    let field = app.add_child(body, TextField::new(text));
    let hint = app.add_child(body, Label::new(" ").style(LabelStyle::Dim));
    let buttons = buttons(app, root, &[ok, "Abbrechen"], 0);
    app.set_root(root);
    app.set_focus(Some(field));
    Built {
        root: Some(root),
        buttons,
        field: Some(field),
        hint: Some(hint),
        ..Built::default()
    }
}

/// Facts about one side of a conflict.
#[derive(Debug, Clone, PartialEq)]
pub struct Side {
    pub icon: String,
    pub what: String,
    pub size: String,
    pub modified: String,
}

fn side(app: &mut App, parent: WidgetId, title: &str, s: &Side) {
    let row = app.add_child(parent, Flex::row().spacing(12.0).cross(CrossAlign::Center));
    app.add_child(row, Image::icon(&s.icon, 32.0));
    let col = app.add_child(row, Flex::column().spacing(2.0));
    app.add_child(col, Label::new(title).style(LabelStyle::Bold));
    app.add_child(
        col,
        Label::new(&format!("{} · {}", s.what, s.size)).style(LabelStyle::Dim),
    );
    app.add_child(
        col,
        Label::new(&format!("Geändert: {}", s.modified)).style(LabelStyle::Dim),
    );
}

/// Buttons: replace (or merge), skip, keep both, cancel.
pub fn conflict(app: &mut App, name: &str, folders: bool, new: &Side, old: &Side) -> Built {
    let root = dialog_root(app, 2, 3);
    let body = app.add_child(root, Flex::column().spacing(10.0));
    let heading = if folders {
        format!("Den Ordner „{name}“ gibt es hier schon.")
    } else {
        format!("Die Datei „{name}“ gibt es hier schon.")
    };
    app.add_child(body, Label::paragraph(&heading).style(LabelStyle::Heading));
    let text = if folders {
        "Beim Zusammenführen kommt der Inhalt beider Ordner zusammen; bei gleichen Namen wird erneut gefragt."
    } else {
        "Beim Ersetzen wird die vorhandene Datei überschrieben."
    };
    app.add_child(body, Label::paragraph(text).style(LabelStyle::Dim));
    app.add_child(body, Separator::horizontal());
    side(app, body, "Vorhanden", old);
    side(app, body, "Ersetzen durch", new);
    app.add_child(body, Separator::horizontal());
    let check = app.add_child(
        body,
        CheckBox::new("Für &alle weiteren Konflikte übernehmen"),
    );
    let replace = if folders {
        "&Zusammenführen"
    } else {
        "&Ersetzen"
    };
    let buttons = buttons(
        app,
        root,
        &[replace, "Ü&berspringen", "&Beide behalten", "Abbrechen"],
        2,
    );
    app.set_root(root);
    Built {
        root: Some(root),
        buttons,
        check: Some(check),
        ..Built::default()
    }
}

/// Buttons: retry, skip, skip all, cancel.
pub fn job_error(app: &mut App, title: &str, name: &str, text: &str) -> Built {
    let root = dialog_root(app, 0, 3);
    let body = app.add_child(root, Flex::column().spacing(8.0));
    let col = body_row(app, body, "dialog-error");
    app.add_child(
        col,
        Label::paragraph(&format!("{title}: „{name}“ ging nicht.")).style(LabelStyle::Heading),
    );
    app.add_child(col, Label::paragraph(text));
    let buttons = buttons(
        app,
        root,
        &[
            "&Wiederholen",
            "Ü&berspringen",
            "&Alle überspringen",
            "Abbrechen",
        ],
        0,
    );
    app.set_root(root);
    Built {
        root: Some(root),
        buttons,
        ..Built::default()
    }
}

/// Widgets of one job in the progress window.
#[derive(Debug, Clone, Copy)]
pub struct JobRow {
    pub title: WidgetId,
    pub current: WidgetId,
    pub bar: WidgetId,
    pub detail: WidgetId,
    pub cancel: WidgetId,
}

/// The progress window: a column of jobs, one row each.
pub fn progress_root(app: &mut App) -> WidgetId {
    let root = app.add(
        Flex::column()
            .spacing(12.0)
            .padding(Insets::all(12.0))
            .surface(Surface::Window),
    );
    app.set_root(root);
    root
}

pub fn job_row(app: &mut App, root: WidgetId, title: &str) -> (WidgetId, JobRow) {
    let row = app.add_child(root, Flex::row().spacing(12.0).cross(CrossAlign::Center));
    let col = app.add_child(row, Flex::column().spacing(4.0));
    app.update_props(col, |p| p.flex = 1.0);
    let title = app.add_child(col, Label::new(title).style(LabelStyle::Bold));
    let current = app.add_child(col, Label::new("Vorbereiten …").style(LabelStyle::Dim));
    let bar = app.add_child(col, ProgressBar::new(None));
    let detail = app.add_child(col, Label::new(" ").style(LabelStyle::Dim));
    let cancel = app.add_child(row, Button::new("Abbrechen"));
    (
        row,
        JobRow {
            title,
            current,
            bar,
            detail,
            cancel,
        },
    )
}

/// The application chooser: every application, a default switch.
pub fn chooser(
    app: &mut App,
    heading: &str,
    apps: &[(String, Option<String>)],
    kind: &str,
) -> Built {
    let root = dialog_root(app, 0, 1);
    let body = app.add_child(root, Flex::column().spacing(8.0));
    app.add_child(body, Label::paragraph(heading).style(LabelStyle::Bold));
    let rows = apps
        .iter()
        .map(|(name, icon)| {
            let r = VecRow::new(&[name.as_str()]);
            match icon {
                Some(i) => r.icon(i),
                None => r.icon("application-x-executable"),
            }
        })
        .collect();
    let list = app.add_child(
        body,
        ListView::new(VecModel::new(rows)).columns(vec![Column::new("Anwendung", 360.0)]),
    );
    app.update_props(list, |p| {
        p.flex = 1.0;
        p.min = Size::new(320.0, 200.0);
    });
    let check = app.add_child(
        body,
        CheckBox::new(&format!("Immer für „{kind}“ verwenden")),
    );
    let buttons = buttons(app, root, &["Ö&ffnen", "Abbrechen"], 0);
    app.set_root(root);
    app.set_focus(Some(list));
    Built {
        root: Some(root),
        buttons,
        check: Some(check),
        list: Some(list),
        ..Built::default()
    }
}

/// Two columns of labels and values.
pub fn facts(app: &mut App, parent: WidgetId, rows: &[(&str, String)]) -> Vec<WidgetId> {
    let grid = app.add_child(parent, Grid::new(2).spacing(12.0, 6.0).stretch(1));
    rows.iter()
        .map(|(k, v)| {
            let l = app.add_child(grid, Label::new(k).style(LabelStyle::Dim));
            app.update_props(l, |p| p.min.w = 96.0);
            app.add_child(grid, Label::new(v))
        })
        .collect()
}
