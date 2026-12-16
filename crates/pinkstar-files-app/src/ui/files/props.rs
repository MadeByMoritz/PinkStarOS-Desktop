// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The properties window: general facts with the size counted in the
//! background, access in words, and the application a type opens with.
//! It works for one entry and for a selection.

use crate::text;
use std::ffi::OsStr;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use pinkstar_files::jobs::rename;
use pinkstar_files::props::{change_modes, common_mime, summarize, ModeChange, SelectionSummary};
use pinkstar_files::{CancelToken, FileInfo, InfoOptions};
use pinkstar_kit::geom::Size;
use pinkstar_kit::layout::{CrossAlign, Flex};
use pinkstar_kit::wayland::{Runtime, Window};
use pinkstar_kit::widgets::{
    Button, ButtonKind, CheckBox, ComboBox, Dialog, Image, Label, LabelStyle, Separator, Tabs,
    TextField,
};
use pinkstar_kit::{Action, ActionKind, App, WidgetId};
use pinkstar_xdg::GuessMode;

use super::dlg::DlgKind;
use super::Files;
use crate::launch::AppChoice;
use crate::text::errors;
use crate::text::format;
use crate::ui::dialogs::{facts, Built};

/// Access levels offered per class of users.
fn file_levels() -> [&'static str; 3] {
    [
        text::access_none(),
        text::access_read(),
        text::access_read_write(),
    ]
}
fn dir_levels() -> [&'static str; 3] {
    [
        text::access_none(),
        text::access_dir_read(),
        text::access_dir_write(),
    ]
}

/// The level of one class (`shift` 6 owner, 3 group, 0 others), if the
/// bits fit one of the offered levels.
pub fn level_of(mode: u32, shift: u32, dir: bool) -> Option<usize> {
    let bits = (mode >> shift) & 0o7;
    let (r, w, x) = (bits & 4 != 0, bits & 2 != 0, bits & 1 != 0);
    if dir {
        match (r, w, x) {
            (false, false, false) => Some(0),
            (true, false, true) => Some(1),
            (true, true, true) => Some(2),
            _ => None,
        }
    } else {
        match (r, w) {
            (false, false) => Some(0),
            (true, false) => Some(1),
            (true, true) => Some(2),
            _ => None,
        }
    }
}

/// The level shared by all modes, if they agree.
pub fn common_level(modes: &[(u32, bool)], shift: u32) -> Option<usize> {
    let mut it = modes.iter().map(|&(m, d)| level_of(m, shift, d));
    let first = it.next()??;
    it.all(|l| l == Some(first)).then_some(first)
}

/// The change for chosen levels (`None` keeps that class) and the
/// executable switch (`None` keeps it).
pub fn change_for(levels: [Option<usize>; 3], exec: Option<bool>) -> ModeChange {
    let mut c = ModeChange::default();
    for (level, shift) in levels.into_iter().zip([6u32, 3, 0]) {
        let Some(level) = level else {
            continue;
        };
        let (file, dir) = match level {
            0 => (0, 0),
            1 => (0o4, 0o5),
            _ => (0o6, 0o7),
        };
        c.file_clear |= 0o6 << shift;
        c.file_set |= file << shift;
        c.dir_clear |= 0o7 << shift;
        c.dir_set |= dir << shift;
    }
    match exec {
        Some(true) => {
            // Executable for everyone who may read it.
            c.file_set |= 0o100;
            for (level, shift) in levels.into_iter().zip([6u32, 3, 0]).skip(1) {
                if level.is_some_and(|l| l > 0) {
                    c.file_set |= 1 << shift;
                }
            }
        }
        Some(false) => c.file_clear |= 0o111,
        None => {}
    }
    c
}

pub struct PropsState {
    pub paths: Vec<PathBuf>,
    pub cancel: CancelToken,
    pub size: WidgetId,
    pub contents: Option<WidgetId>,
    pub name: Option<WidgetId>,
    pub old_name: String,
    pub levels: [WidgetId; 3],
    pub start_levels: [Option<usize>; 3],
    pub exec: Option<WidgetId>,
    pub start_exec: bool,
    pub recursive: Option<WidgetId>,
    pub app: Option<WidgetId>,
    pub apps: Vec<AppChoice>,
    pub start_app: Option<usize>,
    pub mime: Option<String>,
    pub ok: WidgetId,
    pub cancel_button: WidgetId,
}

fn size_text(s: &SelectionSummary) -> String {
    let mut t = format::size_long(s.size);
    if !s.complete {
        t.push_str(" …");
    }
    t
}

fn contents_text(s: &SelectionSummary) -> String {
    let files = if s.files == 1 {
        text::one_file().to_owned()
    } else {
        text::files(s.files)
    };
    let dirs = s.dirs.saturating_sub(1);
    let dirs = if dirs == 1 {
        text::one_folder().to_owned()
    } else {
        text::folders(dirs)
    };
    let mut t = format!("{files}, {dirs}");
    if s.unreadable > 0 {
        t.push_str(&text::unreadable(s.unreadable));
    }
    t
}

fn row(app: &mut App, parent: WidgetId, spacing: f32) -> WidgetId {
    app.add_child(
        parent,
        Flex::row().spacing(spacing).cross(CrossAlign::Center),
    )
}

impl Files {
    pub(crate) fn open_properties(&mut self, rt: &mut Runtime, paths: Vec<PathBuf>) {
        let infos: Vec<FileInfo> = paths
            .iter()
            .filter_map(|p| {
                FileInfo::read(
                    p,
                    &self.sources.db,
                    &self.sources.owners,
                    InfoOptions {
                        mime_mode: GuessMode::NameThenContent,
                        owner_names: true,
                    },
                )
                .ok()
            })
            .collect();
        let Some(first) = infos.first() else {
            return;
        };
        let single = infos.len() == 1;
        let any_dir = infos.iter().any(|i| i.is_dir_like());
        let all_files = infos.iter().all(|i| !i.is_dir_like());
        let mime = common_mime(infos.iter().map(|i| i.mime.as_str())).map(str::to_owned);
        let kind_text = match &mime {
            Some(m) => self.deps.describe.borrow_mut().describe(m).to_string(),
            None => text::props_mixed_types().to_owned(),
        };
        let type_text = match &mime {
            Some(m) if kind_text != *m => format!("{kind_text} ({m})"),
            _ => kind_text.clone(),
        };
        let icon = if single {
            let home_icon = self.deps.icons.borrow().special(&first.path);
            match home_icon {
                Some(i) => i.to_owned(),
                None => self
                    .deps
                    .icons
                    .borrow_mut()
                    .for_mime(&std::sync::Arc::from(first.mime.as_str()), &mut |_| true)
                    .to_string(),
            }
        } else {
            "edit-select-all".to_owned()
        };
        let location = first
            .path
            .parent()
            .map(|p| crate::ui::view::tilde(p, &self.home))
            .unwrap_or_default();
        let modes: Vec<(u32, bool)> = infos.iter().map(|i| (i.mode, i.is_dir_like())).collect();
        let start_levels = [
            common_level(&modes, 6),
            common_level(&modes, 3),
            common_level(&modes, 0),
        ];
        let start_exec = all_files && infos.iter().all(|i| i.mode & 0o100 != 0);
        let apps = match (&mime, all_files) {
            (Some(m), true) => self.launcher.candidates(m),
            _ => Vec::new(),
        };
        let start_app = mime
            .as_ref()
            .and_then(|m| self.launcher.default_app(m))
            .and_then(|d| apps.iter().position(|a| a.id == d.id));
        let owner = first
            .owner
            .as_deref()
            .map_or_else(|| first.uid.to_string(), str::to_owned);
        let group = first
            .group
            .as_deref()
            .map_or_else(|| first.gid.to_string(), str::to_owned);
        let mut times = Vec::new();
        if single {
            if let Some(t) = first.created.and_then(format::local) {
                times.push((text::props_created(), format::date_full(&t)));
            }
            if let Some(t) = first.modified.and_then(format::local) {
                times.push((text::col_modified(), format::date_full(&t)));
            }
            if let Some(t) = first.accessed.and_then(format::local) {
                times.push((text::props_accessed(), format::date_full(&t)));
            }
        }
        let name = first.display_name.clone();
        let title = if single {
            text::properties_of(&name)
        } else {
            text::properties_of_many(infos.len())
        };
        let count = infos.len();
        let levels_text = &if any_dir { dir_levels() } else { file_levels() };
        let app_names: Vec<String> = apps.iter().map(|a| a.name.clone()).collect();
        let mut ids: Option<PropsState> = None;
        let paths2 = paths.clone();
        let build = |app: &mut App| -> Built {
            let root = app.add(Dialog::new().default_button(0).cancel_button(1));
            let tabs = app.add_child(
                root,
                Tabs::new()
                    .tab(text::props_tab_general())
                    .tab(text::props_tab_permissions())
                    .tab(text::props_tab_open_with()),
            );
            // General.
            let page = app.add_child(tabs, Flex::column().spacing(8.0));
            let head = row(app, page, 12.0);
            app.add_child(head, Image::icon(&icon, 32.0));
            let name_id = if single {
                let f = app.add_child(head, TextField::new(&name));
                app.update_props(f, |p| p.flex = 1.0);
                Some(f)
            } else {
                app.add_child(
                    head,
                    Label::new(&format::objects(count)).style(LabelStyle::Bold),
                );
                None
            };
            app.add_child(page, Separator::horizontal());
            let mut rows = vec![
                (text::col_type(), type_text.clone()),
                (text::col_place(), location.clone()),
                (text::col_size(), text::props_size_pending().to_owned()),
            ];
            if any_dir {
                rows.push((
                    text::props_content(),
                    text::props_count_pending().to_owned(),
                ));
            }
            let values = facts(app, page, &rows);
            let size = values[2];
            let contents = any_dir.then(|| values[3]);
            if !times.is_empty() {
                app.add_child(page, Separator::horizontal());
                facts(app, page, &times);
            }
            // Permissions.
            let rights = app.add_child(tabs, Flex::column().spacing(8.0));
            facts(
                app,
                rights,
                &[
                    (text::props_owner(), owner.clone()),
                    (text::props_group(), group.clone()),
                ],
            );
            app.add_child(rights, Separator::horizontal());
            let grid = app.add_child(
                rights,
                pinkstar_kit::layout::Grid::new(2)
                    .spacing(12.0, 6.0)
                    .stretch(1),
            );
            let mut combo = |label: &str, start: Option<usize>| {
                let l = app.add_child(grid, Label::new(label).style(LabelStyle::Dim));
                app.update_props(l, |p| p.min.w = 96.0);
                let mut c = ComboBox::new(levels_text);
                if let Some(s) = start {
                    c = c.selected(s);
                }
                app.add_child(grid, c)
            };
            let levels = [
                combo(text::props_owner_may(), start_levels[0]),
                combo(text::props_group_may(), start_levels[1]),
                combo(text::props_others_may(), start_levels[2]),
            ];
            let exec = all_files.then(|| {
                app.add_child(
                    rights,
                    CheckBox::new(text::props_executable()).checked(start_exec),
                )
            });
            let recursive =
                any_dir.then(|| app.add_child(rights, CheckBox::new(text::props_recursive())));
            // Open with.
            let with_page = app.add_child(tabs, Flex::column().spacing(8.0));
            let app_combo = if app_names.is_empty() {
                let text = if all_files {
                    text::props_no_app()
                } else {
                    text::props_folder_app()
                };
                app.add_child(with_page, Label::paragraph(text).style(LabelStyle::Dim));
                None
            } else {
                app.add_child(
                    with_page,
                    Label::paragraph(&text::open_type_with(&kind_text)),
                );
                let mut c = ComboBox::new(&app_names);
                if let Some(s) = start_app {
                    c = c.selected(s);
                }
                Some(app.add_child(with_page, c))
            };
            let ok = app.add_child(root, Button::new(text::ok()).kind(ButtonKind::Default));
            let cancel_button = app.add_child(root, Button::new(text::cancel()));
            app.set_root(root);
            if let Some(f) = name_id {
                app.set_focus(Some(f));
            }
            ids = Some(PropsState {
                paths: paths2,
                cancel: CancelToken::new(),
                size,
                contents,
                name: name_id,
                old_name: name.clone(),
                levels,
                start_levels,
                exec,
                start_exec,
                recursive,
                app: app_combo,
                apps: apps.clone(),
                start_app,
                mime: mime.clone(),
                ok,
                cancel_button,
            });
            Built {
                root: Some(root),
                buttons: vec![ok, cancel_button],
                ..Built::default()
            }
        };
        let win = self.open_dialog(rt, &title, Size::new(460.0, 440.0), build, DlgKind::Message);
        let (Some(win), Some(state)) = (win, ids) else {
            return;
        };
        let cancel = state.cancel.clone();
        if let Some(d) = self.dialogs.iter_mut().find(|d| d.win == win) {
            d.kind = DlgKind::Props(Box::new(state));
        }
        self.count_size(win, paths, cancel);
    }

    /// Count the selection on a thread; the numbers grow while it runs.
    fn count_size(&mut self, win: Window, paths: Vec<PathBuf>, cancel: CancelToken) {
        let Some(tx) = self.size_tx.clone() else {
            return;
        };
        let spawned = std::thread::Builder::new()
            .name("pinkstar-files-size".into())
            .spawn(move || {
                let mut last = Instant::now();
                let total = summarize(&paths, &cancel, |s| {
                    if last.elapsed() >= Duration::from_millis(150) {
                        last = Instant::now();
                        tx.send((win, s.clone()));
                    }
                });
                if !cancel.is_cancelled() {
                    tx.send((win, total));
                }
            });
        if let Err(e) = spawned {
            tracing::warn!("size not counted: {e}");
        }
    }

    pub(crate) fn show_size(&mut self, rt: &mut Runtime, win: Window, s: &SelectionSummary) {
        let Some(d) = self.dialogs.iter().find(|d| d.win == win) else {
            return;
        };
        let DlgKind::Props(p) = &d.kind else {
            return;
        };
        let (size, contents) = (p.size, p.contents);
        if let Some(app) = rt.ui(win) {
            app.with_widget::<Label, _>(size, |l, cx| l.set_text(cx, &size_text(s)));
            if let Some(c) = contents {
                app.with_widget::<Label, _>(c, |l, cx| l.set_text(cx, &contents_text(s)));
            }
        }
    }

    pub(crate) fn props_action(&mut self, rt: &mut Runtime, win: Window, action: Action) {
        let Some(i) = self.dialogs.iter().position(|d| d.win == win) else {
            return;
        };
        let DlgKind::Props(p) = &self.dialogs[i].kind else {
            return;
        };
        let (ok, cancel) = (p.ok, p.cancel_button);
        match action.kind {
            ActionKind::Clicked if action.source == ok => self.apply_props(rt, win),
            ActionKind::Clicked if action.source == cancel => self.close_dialog(rt, win),
            ActionKind::Cancelled => self.close_dialog(rt, win),
            _ => {}
        }
    }

    fn apply_props(&mut self, rt: &mut Runtime, win: Window) {
        let Some(i) = self.dialogs.iter().position(|d| d.win == win) else {
            return;
        };
        let DlgKind::Props(p) = &self.dialogs[i].kind else {
            return;
        };
        let Some(app) = rt.ui(win) else {
            return;
        };
        let combo =
            |app: &App, id: WidgetId| app.widget::<ComboBox>(id).and_then(ComboBox::selection);
        let check = |app: &App, id: Option<WidgetId>| {
            id.and_then(|c| app.widget::<CheckBox>(c).map(CheckBox::is_checked))
        };
        let new_name = p.name.and_then(|n| {
            app.widget::<TextField>(n)
                .map(|t| t.text().trim().to_owned())
        });
        let levels = [
            combo(app, p.levels[0]),
            combo(app, p.levels[1]),
            combo(app, p.levels[2]),
        ];
        let exec = check(app, p.exec);
        let recursive = check(app, p.recursive).unwrap_or(false);
        let chosen_app = p.app.and_then(|a| combo(app, a));
        // Only what was changed is applied, so a mixed selection keeps
        // what differs.
        let changed = |new: Option<usize>, old: Option<usize>| new.filter(|_| new != old);
        let levels = [
            changed(levels[0], p.start_levels[0]),
            changed(levels[1], p.start_levels[1]),
            changed(levels[2], p.start_levels[2]),
        ];
        let exec = exec.filter(|e| *e != p.start_exec);
        let paths = p.paths.clone();
        let old_name = p.old_name.clone();
        let mime = p.mime.clone();
        let app_change = match (chosen_app, &mime) {
            (Some(c), Some(m)) if Some(c) != p.start_app => {
                p.apps.get(c).map(|a| (m.clone(), a.id.clone()))
            }
            _ => None,
        };
        let mut problems = Vec::new();
        if levels.iter().any(Option::is_some) || exec.is_some() {
            let change = change_for(levels, exec);
            for (path, e) in change_modes(&paths, change, recursive, &CancelToken::new()) {
                problems.push(format!("{}: {}", path.display(), errors::io_text(&e)));
            }
        }
        if let Some((m, id)) = app_change {
            if let Err(e) = self.launcher.set_default(&m, &id) {
                problems.push(e);
            }
        }
        if let (Some(new), [path]) = (new_name, paths.as_slice()) {
            if !new.is_empty() && new != old_name {
                match rename(path, OsStr::new(&new)) {
                    Ok(to) => self.undo.record(crate::undo::Op::Renamed {
                        from: path.clone(),
                        to,
                    }),
                    Err(e) => problems.push(errors::io_text(&e)),
                }
            }
        }
        self.close_dialog(rt, win);
        if !problems.is_empty() {
            self.message(rt, "dialog-error", text::err_props(), &problems.join("\n"));
        }
        // Owners and modes show nowhere in the lists; touch the folders so
        // renamed entries appear at once.
        let mut dirs: Vec<PathBuf> = paths
            .iter()
            .filter_map(|p| p.parent().map(PathBuf::from))
            .collect();
        dirs.dedup();
        for d in dirs {
            let names = paths
                .iter()
                .filter(|p| p.parent() == Some(d.as_path()))
                .filter_map(|p| p.file_name().map(|n| n.to_os_string()))
                .collect();
            self.touch(rt, &d, names);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_read_from_modes() {
        assert_eq!(level_of(0o640, 6, false), Some(2));
        assert_eq!(level_of(0o640, 3, false), Some(1));
        assert_eq!(level_of(0o640, 0, false), Some(0));
        assert_eq!(level_of(0o755, 3, true), Some(1));
        // Write without read fits no offered level.
        assert_eq!(level_of(0o200, 6, false), None);
        assert_eq!(common_level(&[(0o644, false), (0o664, false)], 0), Some(1));
        assert_eq!(common_level(&[(0o644, false), (0o664, false)], 3), None);
    }

    #[test]
    fn changes_follow_the_levels() {
        let c = change_for([Some(2), Some(1), Some(0)], None);
        assert_eq!(c.file_set, 0o640);
        assert_eq!(c.file_clear, 0o666);
        assert_eq!(c.dir_set, 0o750);
        let x = change_for([None, Some(1), Some(1)], Some(true));
        assert_eq!(x.file_set & 0o111, 0o111);
        let off = change_for([None, None, None], Some(false));
        assert_eq!(off.file_clear, 0o111);
        assert_eq!(off.dir_clear, 0);
    }

    #[test]
    fn texts_count_what_is_inside() {
        let s = SelectionSummary {
            files: 1,
            dirs: 3,
            size: 2048,
            complete: false,
            ..SelectionSummary::default()
        };
        assert_eq!(contents_text(&s), "1 Datei, 2 Ordner");
        assert!(size_text(&s).ends_with('…'));
    }
}
