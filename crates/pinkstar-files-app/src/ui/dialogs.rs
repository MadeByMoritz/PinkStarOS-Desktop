// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Widget trees of the small windows: questions, name input, conflicts,
//! errors, the job list and the application chooser. Each builder fills
//! an [`App`] and returns the ids the window logic needs.

use crate::text;
use pinkstar_kit::geom::{Insets, Size};
use pinkstar_kit::layout::{CrossAlign, Flex, Grid, Surface};
use pinkstar_kit::widgets::{
    AboutDialog, AboutInfo, Button, ButtonKind, CheckBox, Column, Dialog, Image, Label, LabelStyle,
    ListView, MessageDialog, MessageKind, ProgressBar, Separator, TextField, VecModel, VecRow,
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

/// `widget` filling the window. It sits in a column because the kit's
/// message boxes wrap their text while being measured, and the root of
/// a window is only laid out.
fn filled(app: &mut App, widget: impl pinkstar_kit::Widget) -> Built {
    let root = app.add(Flex::column());
    let id = app.add_child(root, widget);
    app.update_props(id, |p| p.flex = 1.0);
    app.set_root(root);
    app.set_focus(Some(id));
    Built {
        root: Some(id),
        ..Built::default()
    }
}

/// A question or message from the kit's message box: icon by kind,
/// heading, text and a row of buttons, which report
/// [`pinkstar_kit::ActionKind::Activated`] with their index. The last
/// button cancels.
pub fn message(
    app: &mut App,
    kind: MessageKind,
    heading: &str,
    text: &str,
    labels: &[&str],
    default: usize,
) -> Built {
    let msg = MessageDialog::new(kind, heading, text)
        .buttons(labels)
        .default_button(default)
        .cancel_button(labels.len().saturating_sub(1));
    filled(app, msg)
}

/// The about box of the file manager.
pub fn about(app: &mut App) -> Built {
    let about = AboutDialog::new(AboutInfo {
        name: text::app_name().to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        icon: "system-file-manager".to_owned(),
        description: text::about_text().to_owned(),
        ..AboutInfo::default()
    });
    filled(app, about)
}

/// Keys and what they do, in two columns, with a button to close.
pub fn shortcuts(app: &mut App, rows: &[(&str, &str)]) -> Built {
    let root = app.add(Dialog::new().default_button(0).cancel_button(0));
    let body = app.add_child(root, Flex::column().spacing(8.0));
    app.add_child(
        body,
        Label::new(text::shortcuts_title()).style(LabelStyle::Heading),
    );
    let grid = app.add_child(body, Grid::new(2).spacing(16.0, 6.0).stretch(1));
    for (keys, what) in rows {
        app.add_child(grid, Label::new(keys).style(LabelStyle::Bold));
        app.add_child(grid, Label::new(what));
    }
    let close = app.add_child(root, Button::new(text::close()).kind(ButtonKind::Default));
    app.set_root(root);
    Built {
        root: Some(root),
        buttons: vec![close],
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
    let buttons = buttons(app, root, &[ok, text::cancel()], 0);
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
        Label::new(&text::modified_on(&s.modified)).style(LabelStyle::Dim),
    );
}

/// Buttons: replace (or merge), skip, keep both, cancel.
pub fn conflict(app: &mut App, name: &str, folders: bool, new: &Side, old: &Side) -> Built {
    let root = dialog_root(app, 2, 3);
    let body = app.add_child(root, Flex::column().spacing(10.0));
    let heading = if folders {
        text::conflict_folder(name)
    } else {
        text::conflict_file(name)
    };
    app.add_child(body, Label::paragraph(&heading).style(LabelStyle::Heading));
    let text = if folders {
        text::conflict_merge_hint()
    } else {
        text::conflict_replace_hint()
    };
    app.add_child(body, Label::paragraph(text).style(LabelStyle::Dim));
    app.add_child(body, Separator::horizontal());
    side(app, body, text::conflict_existing(), old);
    side(app, body, text::conflict_incoming(), new);
    app.add_child(body, Separator::horizontal());
    let check = app.add_child(body, CheckBox::new(text::conflict_for_all()));
    let replace = if folders {
        text::conflict_merge()
    } else {
        text::conflict_replace()
    };
    let buttons = buttons(
        app,
        root,
        &[
            replace,
            text::conflict_skip(),
            text::conflict_keep_both(),
            text::cancel(),
        ],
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
        Label::paragraph(&text::job_failed_on(title, name)).style(LabelStyle::Heading),
    );
    app.add_child(col, Label::paragraph(text));
    let buttons = buttons(
        app,
        root,
        &[
            text::error_retry(),
            text::conflict_skip(),
            text::error_skip_all(),
            text::cancel(),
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
    let current = app.add_child(
        col,
        Label::new(text::job_preparing()).style(LabelStyle::Dim),
    );
    let bar = app.add_child(col, ProgressBar::new(None));
    let detail = app.add_child(col, Label::new(" ").style(LabelStyle::Dim));
    let cancel = app.add_child(row, Button::new(text::cancel()));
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
        ListView::new(VecModel::new(rows))
            .columns(vec![Column::new(text::chooser_column(), 360.0)]),
    );
    app.update_props(list, |p| {
        p.flex = 1.0;
        p.min = Size::new(320.0, 200.0);
    });
    let check = app.add_child(body, CheckBox::new(&text::always_use_for(kind)));
    let buttons = buttons(app, root, &[text::open_button(), text::cancel()], 0);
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
