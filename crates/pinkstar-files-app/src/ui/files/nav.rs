// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Tabs, going places, loading folders, applying changes on disk, the
//! search, and keeping the tool bar, status bar and menus up to date.

use crate::text;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use pinkstar_files::search::{Search, SearchOptions};
use pinkstar_files::{CancelToken, FileInfo, InfoOptions};
use pinkstar_kit::wayland::Runtime;
use pinkstar_kit::widget::FocusReason;
use pinkstar_kit::widgets::{Button, Label, Spinner, TextField};
use pinkstar_xdg::{GuessMode, UserDir};

use super::{Files, SearchRun};
use crate::entry::{Entry, Interner};
use crate::history::Visit;
use crate::loader::{self, LoadMsg, Ticket};
use crate::location::Location;
use crate::model::DirModel;
use crate::state::ViewMode;
use crate::text::errors;
use crate::text::format;
use crate::ui::address::AddressField;
use crate::ui::chrome::DynMenuBar;
use crate::ui::crumbs::Crumbs;
use crate::ui::menus::{menu_bar, MenuState};
use crate::ui::tabstrip::{TabInfo, TabStrip};
use crate::ui::view::FileView;

/// Search hits are sent in batches of this many, or after this long.
const HIT_BATCH: usize = 64;
const HIT_WAIT: Duration = Duration::from_millis(80);

/// Free bytes for the user on the file system of `dir`.
pub(crate) fn free_space(dir: &Path) -> Option<u64> {
    let s = rustix::fs::statvfs(dir).ok()?;
    Some(s.f_bavail.saturating_mul(s.f_frsize))
}

impl Files {
    /// The kind of folder whose view is remembered: a user folder like
    /// the pictures, the trash, or anything else.
    pub(crate) fn kind_of(&self, loc: &Location) -> String {
        let Location::Dir(p) = loc else {
            return "trash".to_owned();
        };
        for (kind, dir) in self.user_dirs.iter() {
            if dir != self.home && p.starts_with(dir) {
                let name = match kind {
                    UserDir::Pictures => "pictures",
                    UserDir::Videos => "videos",
                    UserDir::Music => "music",
                    UserDir::Download => "downloads",
                    UserDir::Documents => "documents",
                    _ => continue,
                };
                return name.to_owned();
            }
        }
        "default".to_owned()
    }

    pub(crate) fn watch_location(&mut self, loc: &Location) {
        if let (Some(w), Some(d)) = (&mut self.watcher, loc.dir()) {
            if let Err(e) = w.watch(d) {
                tracing::debug!("not watching {}: {e}", d.display());
            }
        }
    }

    pub(crate) fn unwatch_location(&mut self, loc: &Location) {
        if let (Some(w), Some(d)) = (&mut self.watcher, loc.dir()) {
            w.unwatch(d);
        }
    }

    fn empty_model(&self) -> DirModel {
        DirModel::new(self.state.sort(), self.state.view.show_hidden)
    }

    /// Read the folder of tab `ti` anew.
    pub(crate) fn load_tab(&mut self, rt: &mut Runtime, wi: usize, ti: usize) {
        let fresh = self.empty_model();
        let Some(tx) = self.load_tx.clone() else {
            return;
        };
        let Some(w) = self.wins.get_mut(wi) else {
            return;
        };
        let active = w.tabs.active() == ti;
        let Some(tab) = w.tabs.get_mut(ti) else {
            return;
        };
        tab.cancel.cancel();
        if let Some(s) = tab.search.take() {
            s.cancel.cancel();
        }
        tab.cancel = CancelToken::new();
        tab.generation += 1;
        tab.loading = true;
        tab.error = None;
        tab.free = tab.location.dir().and_then(free_space);
        let ticket = Ticket {
            tab: tab.id,
            generation: tab.generation,
        };
        let (location, cancel) = (tab.location.clone(), tab.cancel.clone());
        if !active {
            tab.stash = Some(fresh);
        }
        if active {
            let dir = location.dir().map(Path::to_path_buf);
            let trash = location.is_trash();
            let sort = self.state.sort();
            let hidden = self.state.view.show_hidden;
            self.view(rt, wi, |v, cx| {
                // Keep sort and filter, drop entries and selection.
                let m = v.model_mut();
                m.clear();
                m.set_sort(sort);
                m.set_show_hidden(hidden);
                v.set_dir(cx, dir, trash);
                v.set_placeholder(cx, text::LOADING);
                v.refresh(cx);
            });
        }
        let sent = loader::spawn(location, ticket, self.sources.clone(), cancel, move |m| {
            tx.send(m)
        });
        if let Err(e) = sent {
            tracing::error!("loader not started: {e}");
        }
    }

    fn find_tab(&self, id: u64) -> Option<(usize, usize)> {
        self.wins
            .iter()
            .enumerate()
            .find_map(|(wi, w)| w.tabs.iter().position(|t| t.id == id).map(|ti| (wi, ti)))
    }

    pub(crate) fn on_load(&mut self, rt: &mut Runtime, msg: LoadMsg) {
        let ticket = msg.ticket();
        let Some((wi, ti)) = self.find_tab(ticket.tab) else {
            return;
        };
        let active = self.wins[wi].tabs.active() == ti;
        let Some(tab) = self.wins[wi].tabs.get_mut(ti) else {
            return;
        };
        if tab.generation != ticket.generation {
            return;
        }
        let searching = tab.search.is_some();
        let mut finished = false;
        let mut placeholder = None;
        match msg {
            LoadMsg::Batch { entries, .. } => {
                if let Some(s) = &mut tab.search {
                    s.hits += entries.len();
                }
                if !active {
                    if let Some(m) = &mut tab.stash {
                        m.extend(entries);
                    }
                    return;
                }
                let select = tab.select.clone();
                if self.opts.stats && wi == 0 && !self.first_rows {
                    self.first_rows = true;
                    println!(
                        "{}",
                        text::stats_first_rows(
                            entries.len(),
                            rt.started().elapsed().as_secs_f64() * 1e3
                        )
                    );
                }
                let found = self.view(rt, wi, |v, cx| {
                    v.model_mut().extend(entries);
                    v.set_placeholder(cx, "");
                    let found = if select.is_empty() {
                        None
                    } else {
                        v.model_mut().select_names(&select)
                    };
                    if let Some(p) = found {
                        v.reveal(cx, p);
                    }
                    v.refresh(cx);
                    found
                });
                if found.flatten().is_some() {
                    if let Some(tab) = self.wins[wi].tabs.get_mut(ti) {
                        tab.select.clear();
                    }
                }
            }
            LoadMsg::Done { unreadable, .. } => {
                tab.loading = false;
                finished = true;
                if let Some(s) = &mut tab.search {
                    s.done = true;
                }
                if unreadable > 0 {
                    tracing::debug!("{unreadable} entries unreadable");
                }
                placeholder = Some(if searching {
                    text::NOTHING_FOUND.to_owned()
                } else if tab.location.is_trash() {
                    text::TRASH_EMPTY.to_owned()
                } else {
                    text::FOLDER_EMPTY.to_owned()
                });
            }
            LoadMsg::Failed { error, .. } => {
                tab.loading = false;
                finished = true;
                let text = errors::io_text(&error);
                tab.error = Some(text.clone());
                placeholder = Some(text::folder_unreadable(&text));
            }
        }
        if !active {
            return;
        }
        if finished {
            let scroll = self.wins[wi].tabs.get_mut(ti).and_then(|t| {
                t.select.clear();
                t.scroll_to.take()
            });
            let text = placeholder.unwrap_or_default();
            self.view(rt, wi, |v, cx| {
                let empty = v.model().is_empty();
                v.set_placeholder(cx, if empty { &text } else { "" });
                if let Some(y) = scroll {
                    v.set_scroll(cx, y);
                }
                v.refresh(cx);
            });
            if self.clipboard.has_cut() {
                self.mark_cut(rt, wi);
            }
            if self.opts.stats && wi == 0 {
                let total = self.view(rt, wi, |v, _| v.model().total()).unwrap_or(0);
                println!(
                    "{}",
                    text::stats_loaded(total, rt.started().elapsed().as_secs_f64() * 1e3)
                );
            }
        }
        if searching {
            self.update_search_info(rt, wi);
        }
        self.update_status(rt, wi);
    }

    /// The visit to remember when leaving the current tab location.
    fn current_visit(&self, rt: &mut Runtime, wi: usize) -> Option<Visit> {
        let loc = self.wins.get(wi)?.tabs.current().location.clone();
        let (selected, scroll) = self
            .view(rt, wi, |v, _| (v.model().selected_names(), v.scroll()))
            .unwrap_or_default();
        Some(Visit {
            location: loc,
            selected,
            scroll,
        })
    }

    /// Show `loc` in the active tab of window `wi`.
    pub(crate) fn navigate(&mut self, rt: &mut Runtime, wi: usize, loc: Location) {
        let Some(visit) = self.current_visit(rt, wi) else {
            return;
        };
        if visit.location == loc && !self.wins[wi].tabs.current().search.is_some() {
            return;
        }
        self.wins[wi].tabs.current_mut().history.push(visit);
        self.go(rt, wi, loc, Vec::new(), None);
    }

    /// Move the active tab to `loc` without touching the history.
    fn go(
        &mut self,
        rt: &mut Runtime,
        wi: usize,
        loc: Location,
        select: Vec<OsString>,
        scroll: Option<f32>,
    ) {
        let old = self.wins[wi].tabs.current().location.clone();
        self.unwatch_location(&old);
        self.watch_location(&loc);
        let mode = self.state.mode_for(&self.kind_of(&loc));
        {
            let w = &mut self.wins[wi];
            w.editing_address = false;
            let tab = w.tabs.current_mut();
            tab.location = loc;
            tab.select = select;
            tab.scroll_to = scroll;
        }
        self.view(rt, wi, |v, cx| v.set_mode(cx, mode));
        let ti = self.wins[wi].tabs.active();
        self.load_tab(rt, wi, ti);
        self.close_search_bar(rt, wi);
        self.update_chrome(rt, wi);
    }

    pub(crate) fn go_back(&mut self, rt: &mut Runtime, wi: usize, forward: bool) {
        let Some(visit) = self.current_visit(rt, wi) else {
            return;
        };
        let h = &mut self.wins[wi].tabs.current_mut().history;
        let to = if forward {
            h.forward(visit)
        } else {
            h.back(visit)
        };
        if let Some(to) = to {
            self.go(rt, wi, to.location, to.selected, Some(to.scroll));
        }
    }

    pub(crate) fn go_up(&mut self, rt: &mut Runtime, wi: usize) {
        let loc = self.wins[wi].tabs.current().location.clone();
        if let (Some(parent), Some(name)) = (loc.parent(), loc.dir().and_then(Path::file_name)) {
            let name = name.to_os_string();
            self.navigate(rt, wi, parent);
            // The folder we came from is selected in its parent.
            self.wins[wi].tabs.current_mut().select = vec![name];
        }
    }

    /// Make tab `ti` the shown one.
    pub(crate) fn switch_tab(&mut self, rt: &mut Runtime, wi: usize, ti: usize) {
        let cur = self.wins[wi].tabs.active();
        if cur == ti || ti >= self.wins[wi].tabs.len() {
            return;
        }
        let empty = self.empty_model();
        let (model, scroll) = self
            .view(rt, wi, |v, _| {
                (std::mem::replace(v.model_mut(), empty), v.scroll())
            })
            .unwrap_or_else(|| (self.empty_model(), 0.0));
        {
            let w = &mut self.wins[wi];
            let old = w.tabs.current_mut();
            old.stash = Some(model);
            old.stash_scroll = scroll;
            w.tabs.select(ti);
            w.editing_address = false;
        }
        let tab = self.wins[wi].tabs.current_mut();
        let model = tab.stash.take().unwrap_or_default();
        let scroll = tab.stash_scroll;
        let loc = tab.location.clone();
        let searching = tab.search.is_some();
        let loading = tab.loading;
        let error = tab.error.clone();
        let mode = self.state.mode_for(&self.kind_of(&loc));
        let dir = if searching {
            None
        } else {
            loc.dir().map(Path::to_path_buf)
        };
        self.view(rt, wi, |v, cx| {
            *v.model_mut() = model;
            v.set_dir(cx, dir, loc.is_trash());
            v.set_mode(cx, mode);
            let text = match (&error, loading) {
                (Some(e), _) => text::folder_unreadable(e),
                (None, true) => text::LOADING.to_owned(),
                (None, false) if v.model().is_empty() => text::FOLDER_EMPTY.to_owned(),
                _ => String::new(),
            };
            v.set_placeholder(cx, &text);
            v.set_scroll(cx, scroll);
            v.refresh(cx);
        });
        let open = self.wins[wi].tabs.current().search.is_some();
        self.show_search_bar(rt, wi, open);
        self.mark_cut(rt, wi);
        self.update_chrome(rt, wi);
    }

    /// Open `loc` in a new tab of window `wi`.
    pub(crate) fn open_tab(&mut self, rt: &mut Runtime, wi: usize, loc: Location, activate: bool) {
        let mut tab = self.new_tab(loc.clone());
        tab.stash = Some(self.empty_model());
        let ti = self.wins[wi].tabs.open(tab, false);
        self.watch_location(&loc);
        self.load_tab(rt, wi, ti);
        if activate {
            self.switch_tab(rt, wi, ti);
        } else {
            self.update_chrome(rt, wi);
        }
    }

    pub(crate) fn close_tab(&mut self, rt: &mut Runtime, wi: usize, ti: usize) {
        if self.wins[wi].tabs.len() <= 1 {
            self.close_main(rt, wi);
            return;
        }
        let active = self.wins[wi].tabs.active();
        if ti == active {
            // Show the neighbour first so its entries move into the view.
            let next = if ti + 1 < self.wins[wi].tabs.len() {
                ti + 1
            } else {
                ti - 1
            };
            self.switch_tab(rt, wi, next);
        }
        if let Some(tab) = self.wins[wi].tabs.close(ti) {
            tab.cancel.cancel();
            if let Some(s) = &tab.search {
                s.cancel.cancel();
            }
            self.unwatch_location(&tab.location);
        }
        self.update_chrome(rt, wi);
    }

    pub(crate) fn move_tab(&mut self, rt: &mut Runtime, wi: usize, from: usize, to: usize) {
        if self.wins[wi].tabs.reorder(from, to) {
            self.update_chrome(rt, wi);
        }
    }

    /// Folder changes collected by the watcher, applied in one go.
    pub(crate) fn settle(&mut self, rt: &mut Runtime) {
        let pending = std::mem::take(&mut self.pending);
        let trash_paths = self.trash.watch_paths();
        for (dir, changes) in pending {
            if trash_paths
                .iter()
                .any(|t| dir.starts_with(t) || t.starts_with(&dir))
            {
                self.trash_full = !self.trash.is_empty();
                self.reload_where(rt, |l| l.is_trash());
                for wi in 0..self.wins.len() {
                    self.refresh_sidebar(rt, wi);
                }
            }
            let shows = |l: &Location| l.dir() == Some(dir.as_path());
            if changes.gone {
                self.leave_gone(rt, &dir);
                continue;
            }
            if changes.reload {
                self.reload_where(rt, shows);
                continue;
            }
            let removed: Vec<OsString> = changes.removed.into_iter().collect();
            if !removed.is_empty() {
                self.edit_models(rt, &dir, |m| {
                    m.remove_names(&removed);
                });
            }
            let names: Vec<OsString> = changes.changed.into_iter().collect();
            if names.is_empty() {
                continue;
            }
            let src = self.sources.clone();
            let job_dir = dir.clone();
            let spawned = rt.spawn(
                move || loader::refresh(&job_dir, names, &src),
                move |rt, r| {
                    super::with_current(|f| {
                        let entries = r.entries;
                        let removed = r.removed;
                        f.edit_models(rt, &r.dir, move |m| {
                            m.upsert(entries.clone());
                            if !removed.is_empty() {
                                m.remove_names(&removed);
                            }
                        });
                    });
                },
            );
            if let Err(e) = spawned {
                tracing::warn!("refresh not started: {e}");
            }
        }
    }

    /// Change the entries of every tab that shows `dir`.
    pub(crate) fn edit_models(
        &mut self,
        rt: &mut Runtime,
        dir: &Path,
        mut f: impl FnMut(&mut DirModel),
    ) {
        for wi in 0..self.wins.len() {
            let active = self.wins[wi].tabs.active();
            let mut touched = false;
            for ti in 0..self.wins[wi].tabs.len() {
                let Some(tab) = self.wins[wi].tabs.get_mut(ti) else {
                    continue;
                };
                if tab.location.dir() != Some(dir) || tab.search.is_some() || tab.loading {
                    continue;
                }
                if ti == active {
                    touched = true;
                } else if let Some(m) = &mut tab.stash {
                    f(m);
                }
            }
            if touched {
                let select = self.wins[wi].tabs.current().select.clone();
                let found = self.view(rt, wi, |v, cx| {
                    f(v.model_mut());
                    let found = if select.is_empty() {
                        None
                    } else {
                        v.model_mut().select_names(&select)
                    };
                    if let Some(p) = found {
                        v.reveal(cx, p);
                    }
                    let empty = v.model().is_empty();
                    v.set_placeholder(cx, if empty { text::FOLDER_EMPTY } else { "" });
                    v.refresh(cx);
                    found
                });
                if found.flatten().is_some() {
                    self.wins[wi].tabs.current_mut().select.clear();
                }
                self.update_status(rt, wi);
            }
        }
    }

    fn reload_where(&mut self, rt: &mut Runtime, shows: impl Fn(&Location) -> bool) {
        for wi in 0..self.wins.len() {
            for ti in 0..self.wins[wi].tabs.len() {
                let hit = self.wins[wi]
                    .tabs
                    .get(ti)
                    .is_some_and(|t| shows(&t.location) && t.search.is_none());
                if hit {
                    self.load_tab(rt, wi, ti);
                }
            }
        }
    }

    /// A shown folder was deleted or moved away: its tabs go to the
    /// nearest folder above that still exists.
    fn leave_gone(&mut self, rt: &mut Runtime, dir: &Path) {
        let mut up = dir.to_path_buf();
        while !up.is_dir() {
            if !up.pop() {
                up = self.home.clone();
                break;
            }
        }
        let gone = Location::Dir(dir.to_path_buf());
        for wi in 0..self.wins.len() {
            for ti in 0..self.wins[wi].tabs.len() {
                let hit = self.wins[wi]
                    .tabs
                    .get(ti)
                    .is_some_and(|t| t.location.dir().is_some_and(|d| d.starts_with(dir)));
                if !hit {
                    continue;
                }
                if let Some(t) = self.wins[wi].tabs.get_mut(ti) {
                    t.history.forget(&gone);
                    t.location = Location::Dir(up.clone());
                }
                self.watch_location(&Location::Dir(up.clone()));
                self.load_tab(rt, wi, ti);
            }
            self.update_chrome(rt, wi);
        }
    }

    // --- search ------------------------------------------------------------

    pub(crate) fn show_search_bar(&mut self, rt: &mut Runtime, wi: usize, open: bool) {
        let w = &mut self.wins[wi];
        w.search_open = open;
        let ids = w.ids;
        let query = w
            .tabs
            .current()
            .search
            .as_ref()
            .map(|s| s.query.clone())
            .unwrap_or_default();
        if let Some(app) = rt.ui(w.win) {
            app.update_props(ids.search_bar, |p| p.hidden = !open);
            app.with_widget::<Button, _>(ids.search_toggle, |b, cx| b.set_checked(cx, open));
            if open {
                app.with_widget::<TextField, _>(ids.search_field, |f, cx| {
                    if f.text() != query {
                        f.set_text(cx, &query);
                    }
                });
                app.set_focus(Some(ids.search_field));
            }
        }
        self.update_search_info(rt, wi);
    }

    pub(crate) fn toggle_search(&mut self, rt: &mut Runtime, wi: usize) {
        if self.wins[wi].tabs.current().location.is_trash() {
            return;
        }
        if self.wins[wi].search_open {
            self.close_search_bar(rt, wi);
            let ids = self.wins[wi].ids;
            if let Some(app) = rt.ui(self.wins[wi].win) {
                app.set_focus(Some(ids.view));
            }
        } else {
            self.show_search_bar(rt, wi, true);
        }
    }

    /// Hide the search bar; a tab showing results shows its folder again.
    pub(crate) fn close_search_bar(&mut self, rt: &mut Runtime, wi: usize) {
        let had = self.wins[wi].tabs.current_mut().search.take();
        if let Some(s) = &had {
            s.cancel.cancel();
        }
        if self.wins[wi].search_open {
            self.show_search_bar(rt, wi, false);
        }
        if had.is_some() {
            let ti = self.wins[wi].tabs.active();
            self.load_tab(rt, wi, ti);
            self.update_chrome(rt, wi);
        }
    }

    /// Search below the folder of the active tab; an empty query shows the
    /// folder again.
    pub(crate) fn start_search(&mut self, rt: &mut Runtime, wi: usize, query: &str) {
        let query = query.trim().to_owned();
        if query.is_empty() {
            let had = self.wins[wi].tabs.current_mut().search.take();
            if let Some(s) = had {
                s.cancel.cancel();
                let ti = self.wins[wi].tabs.active();
                self.load_tab(rt, wi, ti);
            }
            self.update_search_info(rt, wi);
            return;
        }
        let Some(tx) = self.load_tx.clone() else {
            return;
        };
        let tab = self.wins[wi].tabs.current_mut();
        let Some(root) = tab.location.dir().map(Path::to_path_buf) else {
            return;
        };
        tab.cancel.cancel();
        if let Some(s) = tab.search.take() {
            s.cancel.cancel();
        }
        let cancel = CancelToken::new();
        tab.generation += 1;
        tab.loading = true;
        tab.search = Some(SearchRun {
            query: query.clone(),
            cancel: cancel.clone(),
            done: false,
            hits: 0,
        });
        let ticket = Ticket {
            tab: tab.id,
            generation: tab.generation,
        };
        let show_hidden = self.state.view.show_hidden;
        self.view(rt, wi, |v, cx| {
            v.model_mut().clear();
            v.set_dir(cx, None, false);
            v.set_placeholder(cx, text::SEARCHING);
            v.refresh(cx);
        });
        let src = self.sources.clone();
        let spawned = std::thread::Builder::new()
            .name("pinkstar-files-search".into())
            .spawn(move || {
                let mut opts = SearchOptions::new(&query);
                opts.include_hidden = show_hidden;
                let search = Search::new(&root, opts, cancel.clone());
                let mut interner = Interner::default();
                let mut batch: Vec<Entry> = Vec::new();
                let mut last = Instant::now();
                let info = InfoOptions {
                    mime_mode: GuessMode::NameOnly,
                    owner_names: false,
                };
                for hit in search {
                    if let Ok(i) = FileInfo::read(&hit.path, &src.db, &src.owners, info) {
                        batch.push(Entry::from_info(i, &mut interner, true));
                    }
                    if batch.len() >= HIT_BATCH || last.elapsed() >= HIT_WAIT {
                        last = Instant::now();
                        let entries = std::mem::take(&mut batch);
                        if !tx.send(LoadMsg::Batch { ticket, entries }) {
                            return;
                        }
                    }
                }
                if cancel.is_cancelled() {
                    return;
                }
                if !batch.is_empty() {
                    tx.send(LoadMsg::Batch {
                        ticket,
                        entries: batch,
                    });
                }
                tx.send(LoadMsg::Done {
                    ticket,
                    unreadable: 0,
                });
            });
        if let Err(e) = spawned {
            tracing::error!("search not started: {e}");
        }
        self.update_search_info(rt, wi);
        self.update_chrome(rt, wi);
    }

    pub(crate) fn update_search_info(&self, rt: &mut Runtime, wi: usize) {
        let Some(w) = self.wins.get(wi) else {
            return;
        };
        let ids = w.ids;
        let (text, running) = match &w.tabs.current().search {
            Some(s) if !s.done => (text::hits_so_far(s.hits), true),
            Some(s) => (text::hits(s.hits), false),
            None => (String::new(), false),
        };
        if let Some(app) = rt.ui(w.win) {
            app.with_widget::<Label, _>(ids.search_info, |l, cx| l.set_text(cx, &text));
            app.update_props(ids.search_spinner, |p| p.hidden = !running);
            app.with_widget::<Spinner, _>(ids.search_spinner, |_, cx| cx.animate());
        }
    }

    // --- chrome --------------------------------------------------------------

    pub(crate) fn update_status(&mut self, rt: &mut Runtime, wi: usize) {
        let Some(w) = self.wins.get(wi) else {
            return;
        };
        let ids = w.ids;
        let free = w.tabs.current().free;
        let (total, info) = self
            .view(rt, wi, |v, _| (v.model().len(), v.model().selection_info()))
            .unwrap_or_default();
        let text = format::status(total, info.count, info.bytes, info.folders);
        let free = free
            .map(|f| text::free_space(format::size(f)))
            .unwrap_or_default();
        if let Some(app) = rt.ui(w.win) {
            app.with_widget::<Label, _>(ids.status, |l, cx| l.set_text(cx, &text));
            app.with_widget::<Label, _>(ids.free, |l, cx| l.set_text(cx, &free));
        }
        self.update_menus(rt, wi);
    }

    /// The state the menus depend on, for window `wi`.
    pub(crate) fn menu_state(&self, rt: &mut Runtime, wi: usize) -> MenuState {
        let w = &self.wins[wi];
        let tab = w.tabs.current();
        let (info, mode, single_dir) = self
            .view(rt, wi, |v, _| {
                let m = v.model();
                let info = m.selection_info();
                let single = info.count == 1 && info.folders == 1;
                (info, v.mode(), single)
            })
            .unwrap_or((Default::default(), ViewMode::Details, false));
        let writable = tab
            .location
            .dir()
            .is_some_and(|d| rustix::fs::access(d, rustix::fs::Access::WRITE_OK).is_ok());
        let bookmarked = tab.location.dir().is_some_and(|d| {
            self.bookmarks
                .items()
                .iter()
                .any(|b| b.path().as_deref() == Some(d))
        });
        let can_paste = rt
            .ui(w.win)
            .and_then(|app| {
                let id = w.ids.view;
                app.with_widget::<FileView, _>(id, |_, cx| cx.clipboard())
                    .flatten()
            })
            .and_then(|t| self.clipboard.resolve(Some(&t)))
            .is_some();
        MenuState {
            can_back: tab.history.can_back(),
            can_forward: tab.history.can_forward(),
            can_up: tab.location.parent().is_some(),
            selected: info.count,
            folder_selected: single_dir,
            in_trash: tab.location.is_trash(),
            trash_full: self.trash_full,
            can_paste,
            writable,
            undo: self.undo.undo_label(),
            redo: self.undo.redo_label(),
            show_hidden: self.state.view.show_hidden,
            mode,
            sort: self.state.sort(),
            tabs: w.tabs.len(),
            searching: tab.search.is_some(),
            bookmarked,
        }
    }

    pub(crate) fn update_menus(&mut self, rt: &mut Runtime, wi: usize) {
        if wi >= self.wins.len() {
            return;
        }
        let s = self.menu_state(rt, wi);
        let w = &mut self.wins[wi];
        if w.menus.as_ref() == Some(&s) {
            return;
        }
        let ids = w.ids;
        if let Some(app) = rt.ui(w.win) {
            app.with_widget::<DynMenuBar, _>(ids.menubar, |b, cx| b.set(cx, menu_bar(&s)));
            app.update_props(ids.back, |p| p.disabled = !s.can_back);
            app.update_props(ids.forward, |p| p.disabled = !s.can_forward);
            app.update_props(ids.up, |p| p.disabled = !s.can_up);
            app.update_props(ids.new_folder, |p| p.disabled = !s.writable || s.in_trash);
            app.update_props(ids.search_toggle, |p| p.disabled = s.in_trash);
            app.with_widget::<Button, _>(ids.details, |b, cx| {
                b.set_checked(cx, s.mode == ViewMode::Details)
            });
            app.with_widget::<Button, _>(ids.icons, |b, cx| {
                b.set_checked(cx, s.mode == ViewMode::Icons)
            });
        }
        w.menus = Some(s);
    }

    /// Title, breadcrumbs, address, tabs, sidebar mark, status and menus.
    pub(crate) fn update_chrome(&mut self, rt: &mut Runtime, wi: usize) {
        let Some(w) = self.wins.get(wi) else {
            return;
        };
        let ids = w.ids;
        let win = w.win;
        let tab = w.tabs.current();
        let loc = tab.location.clone();
        let title = match &tab.search {
            Some(s) => text::search_title(&s.query, self.title_of(&loc)),
            None => self.title_of(&loc),
        };
        let infos: Vec<TabInfo> = w
            .tabs
            .iter()
            .map(|t| TabInfo {
                title: self.title_of(&t.location),
                icon: self.location_icon(&t.location).to_owned(),
            })
            .collect();
        let active = w.tabs.active();
        let editing = w.editing_address;
        let address = match &loc {
            Location::Dir(p) => p.to_string_lossy().into_owned(),
            Location::Trash => "trash:///".to_owned(),
        };
        let cwd = loc.dir().map(Path::to_path_buf);
        rt.set_title(win, &text::window_title(&title));
        if let Some(app) = rt.ui(win) {
            app.with_widget::<Crumbs, _>(ids.crumbs, |c, cx| c.set_location(cx, &loc));
            if !editing {
                app.with_widget::<AddressField, _>(ids.address, |a, cx| {
                    a.set_location(cx, &address, cwd)
                });
            }
            app.update_props(ids.crumbs, |p| p.hidden = editing);
            app.update_props(ids.address, |p| p.hidden = !editing);
            let many = infos.len() > 1;
            app.with_widget::<TabStrip, _>(ids.tabstrip, |t, cx| t.set_tabs(cx, infos, active));
            app.update_props(ids.tabstrip, |p| p.hidden = !many);
        }
        self.mark_sidebar(rt, wi);
        self.update_status(rt, wi);
    }

    /// Name of a location for tabs and the title: a mounted drive goes
    /// by its name rather than the folder it is mounted on.
    pub(crate) fn title_of(&self, loc: &Location) -> String {
        if let Some(d) = loc.dir() {
            if let Some(v) = self
                .volumes
                .iter()
                .find(|v| v.mount_points.iter().any(|m| m == d))
            {
                return v.name.clone();
            }
        }
        loc.title(&self.home)
    }

    /// Icon of a location, with the trash full or empty.
    pub(crate) fn location_icon(&self, loc: &Location) -> &'static str {
        match loc {
            Location::Trash if self.trash_full => "user-trash-full",
            Location::Trash => "user-trash",
            Location::Dir(p) => {
                if let Some(i) = self.deps.icons.borrow().special(p) {
                    return i;
                }
                loc.icon(&self.home)
            }
        }
    }

    /// Switch between breadcrumbs and the editable address.
    pub(crate) fn edit_address(&mut self, rt: &mut Runtime, wi: usize, on: bool) {
        let w = &mut self.wins[wi];
        w.editing_address = on;
        let ids = w.ids;
        if let Some(app) = rt.ui(w.win) {
            app.update_props(ids.crumbs, |p| p.hidden = on);
            app.update_props(ids.address, |p| p.hidden = !on);
            if on {
                app.with_widget::<AddressField, _>(ids.address, |a, cx| {
                    a.select_all(cx);
                    let id = cx.id();
                    cx.focus(id, FocusReason::Keyboard);
                });
            } else {
                app.set_focus(Some(ids.view));
            }
        }
        if !on {
            self.update_chrome(rt, wi);
        }
    }

    pub(crate) fn path_of_tab(&self, wi: usize) -> Option<PathBuf> {
        self.wins[wi]
            .tabs
            .current()
            .location
            .dir()
            .map(Path::to_path_buf)
    }
}
