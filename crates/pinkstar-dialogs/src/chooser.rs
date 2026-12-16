// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The file dialogs as windows. They are made of the parts of the file
//! manager, so a folder looks and behaves the same in both.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use pinkstar_files::drives::{Drives, Volume};
use pinkstar_files::jobs;
use pinkstar_files::places::Bookmarks;
use pinkstar_files::thumbnails::ThumbnailCache;
use pinkstar_files::trash::Trash;
use pinkstar_files::{CancelToken, OwnerCache};
use pinkstar_files_app::history::{History, Visit};
use pinkstar_files_app::loader::{self, LoadMsg, Sources, Ticket};
use pinkstar_files_app::location::Location;
use pinkstar_files_app::mimetext::MimeText;
use pinkstar_files_app::model::DirModel;
use pinkstar_files_app::rename::stem_range;
use pinkstar_files_app::state::{State, ViewMode};
use pinkstar_files_app::text::errors::io_text;
use pinkstar_files_app::thumbs::{Done, ThumbStore, Thumbnailer, STORE_BYTES};
use pinkstar_files_app::ui::crumbs::Crumbs;
use pinkstar_files_app::ui::files::{
    side_location, side_mark, side_rows, SideSource, SideTarget, APP_ID,
};
use pinkstar_files_app::ui::icons::Icons;
use pinkstar_files_app::ui::sidebar::Sidebar;
use pinkstar_files_app::ui::view::{FileView, ViewDeps};
use pinkstar_files_app::watch::{DirChanges, Watcher};
use pinkstar_i18n::tr;
use pinkstar_kit::geom::{Insets, Size};
use pinkstar_kit::layout::{CrossAlign, Flex, Surface};
use pinkstar_kit::wayland::{Error, Repeat, Runtime, Sender, Window, WindowDesc};
use pinkstar_kit::widgets::{
    Button, ButtonKind, CheckBox, ComboBox, Label, LabelStyle, MessageDialog, MessageKind,
    Separator, Splitter, TextField,
};
use pinkstar_kit::{Action, ActionKind, App, Cx, Placement, WidgetId};
use pinkstar_portal::{
    Choice, DialogRequest, DialogResponse, FileDialog, FileFilter, FileSelection, FrontendEvent,
    ParentWindow, Reply, RequestId,
};
use pinkstar_xdg::{BaseDirs, MimeDb, UserDir, UserDirs};

use crate::model::{self, Kind};
use crate::share;
use crate::shell::{Shell, ACCEPT};

const SIZE: Size = Size::new(944.0, 560.0);
const MIN_SIZE: Size = Size::new(360.0, 280.0);
/// Extra choices of a program next to each other.
const CHOICES_PER_ROW: usize = 3;
/// Changes in a folder are applied after it was quiet this long.
const SETTLE: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, Copy)]
struct Ids {
    back: WidgetId,
    forward: WidgetId,
    up: WidgetId,
    details: WidgetId,
    icons: WidgetId,
    new_folder: WidgetId,
    crumbs: WidgetId,
    sidebar: WidgetId,
    view: WidgetId,
    name: Option<WidgetId>,
    filter: Option<WidgetId>,
    hint: WidgetId,
    cancel: WidgetId,
    accept: WidgetId,
}

/// A row of the extra choices and its value.
struct Extra {
    choice: Choice,
    widget: WidgetId,
    value: String,
}

/// One open dialog.
struct Dialog {
    win: Window,
    ids: Ids,
    request: RequestId,
    reply: Option<Reply<DialogResponse>>,
    kind: Kind,
    filters: Vec<FileFilter>,
    filter: Option<usize>,
    extras: Vec<Extra>,
    folder: PathBuf,
    history: History,
    side: Vec<SideTarget>,
    generation: u64,
    cancel: CancelToken,
    /// Names to select once they arrive.
    select: Vec<OsString>,
    /// The folder just made: its name is edited right away.
    name_it: bool,
    /// The question whether to replace a file.
    question: Option<(WidgetId, PathBuf)>,
}

/// All dialogs and what they share.
pub struct Choosers {
    base: BaseDirs,
    user_dirs: UserDirs,
    db: Arc<MimeDb>,
    sources: Sources,
    deps: ViewDeps,
    drives: Option<Drives>,
    volumes: Vec<Volume>,
    watcher: Option<Watcher>,
    pending: HashMap<PathBuf, DirChanges>,
    settling: bool,
    load: Option<Sender<LoadMsg>>,
    open: Vec<Dialog>,
    last_opened: Option<PathBuf>,
    last_saved: Option<PathBuf>,
}

thread_local! {
    /// The dialogs of this process. Callbacks from worker threads cannot
    /// carry a reference of their own.
    static CURRENT: RefCell<Option<Choosers>> = const { RefCell::new(None) };
}

fn with(f: impl FnOnce(&mut Choosers)) {
    CURRENT.with(|c| match c.try_borrow_mut() {
        Ok(mut c) => {
            if let Some(c) = c.as_mut() {
                f(c);
            }
        }
        Err(_) => tracing::warn!("re-entrant callback ignored"),
    });
}

/// Prepares the dialogs; [`handle`] shows them.
pub fn install(rt: &mut Runtime) -> Result<(), Error> {
    let base = BaseDirs::from_process();
    let user_dirs = UserDirs::load(&base);
    let db = Arc::new(MimeDb::load(&base));
    let mut data_dirs = vec![base.data_home.clone()];
    data_dirs.extend(base.data_dirs.iter().cloned());
    let cache = ThumbnailCache::new(&base);
    let mut deps = ViewDeps {
        icons: Rc::new(RefCell::new(Icons::new(db.clone(), &base.home, &user_dirs))),
        describe: Rc::new(RefCell::new(MimeText::new(data_dirs))),
        thumbs: Rc::new(RefCell::new(ThumbStore::new(STORE_BYTES))),
        thumbnailer: None,
        cache_root: cache.root().to_path_buf(),
        home: base.home.clone(),
    };
    let done = rt.channel(|rt, d: Done| with(|c| c.on_thumbnail(rt, d)))?;
    match Thumbnailer::new(cache, 2, move |d| done.send(d)) {
        Ok(t) => deps.thumbnailer = Some(Rc::new(t)),
        Err(e) => tracing::warn!("no thumbnails: {e}"),
    }
    let load = rt.channel(|rt, m: LoadMsg| with(|c| c.on_load(rt, m)))?;
    let watcher = match Watcher::new().and_then(|w| Ok((w.loop_fd()?, w))) {
        Ok((fd, w)) => {
            rt.add_fd(fd, |rt, _| with(|c| c.on_watch(rt)))?;
            Some(w)
        }
        Err(e) => {
            tracing::warn!("folders are not watched: {e}");
            None
        }
    };
    let choosers = Choosers {
        sources: Sources {
            db: db.clone(),
            owners: OwnerCache::new(),
            trash: Trash::new(&base),
        },
        base,
        user_dirs,
        db,
        deps,
        drives: None,
        volumes: Vec::new(),
        watcher,
        pending: HashMap::new(),
        settling: false,
        load: Some(load),
        open: Vec::new(),
        last_opened: None,
        last_saved: None,
    };
    CURRENT.with(|c| *c.borrow_mut() = Some(choosers));
    Ok(())
}

/// A request of the portal, or its end.
pub fn handle(rt: &mut Runtime, event: FrontendEvent) {
    if let FrontendEvent::Close(id) = &event {
        if share::close(rt, *id) {
            return;
        }
    }
    with(|c| match event {
        FrontendEvent::Present { request, reply } => match *request {
            DialogRequest::ScreenCast {
                info,
                screens,
                windows,
            } => share::present(rt, &info, screens, windows, reply),
            request => c.present(rt, request, reply),
        },
        FrontendEvent::Close(id) => {
            if let Some(i) = c.open.iter().position(|d| d.request == id) {
                c.finish(rt, i, None);
            }
        }
    });
}

fn tool(app: &mut App, parent: WidgetId, button: Button, tip: &str) -> WidgetId {
    let b = app.add_child(parent, button);
    app.update_props(b, |p| p.tooltip = Some(tip.to_owned()));
    b
}

/// What the window is built from.
struct Plan<'a> {
    kind: &'a Kind,
    accept: String,
    filters: &'a [FileFilter],
    filter: Option<usize>,
    choices: &'a [Choice],
}

impl Choosers {
    fn present(&mut self, rt: &mut Runtime, request: DialogRequest, reply: Reply<DialogResponse>) {
        // Other requests have no dialog here; dropping the reply says so.
        let Some((kind, dialog)) = Kind::of(request) else {
            return;
        };
        if matches!(&kind, Kind::SaveInto { names } if names.is_empty()) {
            return;
        }
        let state = State::load(&State::default_path(&self.base));
        let (filters, filter) = model::filters(&dialog);
        let plan = Plan {
            kind: &kind,
            accept: kind.accept_label(dialog.accept_label.as_deref()),
            filters: &filters,
            filter,
            choices: &dialog.choices,
        };
        let mut desc = WindowDesc::toplevel(&kind.title(&dialog), APP_ID, SIZE);
        desc.min_size = Some(MIN_SIZE);
        let mut built = None;
        let win = match rt.open_window(desc, |app| built = Some(self.build(app, &plan, &state))) {
            Ok(w) => w,
            Err(e) => {
                tracing::error!("file dialog not opened: {e}");
                return;
            }
        };
        let Some((ids, extras)) = built else {
            return;
        };
        match &dialog.info.parent_window {
            ParentWindow::Wayland(handle) => rt.set_foreign_parent(win, handle),
            ParentWindow::X11(id) => rt.set_x11_parent(win, *id),
            ParentWindow::None | ParentWindow::Other(_) => {}
        }
        rt.on_action(win, move |rt, action| with(|c| c.action(rt, win, action)));
        rt.on_close(win, move |rt| {
            with(|c| {
                if let Some(i) = c.index(win) {
                    c.finish(rt, i, Some(DialogResponse::Cancelled));
                }
            });
        });
        let folder = self.start_folder(&kind, &dialog);
        self.open.push(Dialog {
            win,
            ids,
            request: dialog.info.id,
            reply: Some(reply),
            kind,
            filters,
            filter,
            extras,
            folder: folder.clone(),
            history: History::default(),
            side: Vec::new(),
            generation: 0,
            cancel: CancelToken::new(),
            select: Vec::new(),
            name_it: false,
            question: None,
        });
        let i = self.open.len() - 1;
        self.apply_filter(rt, i);
        self.watch(&folder);
        self.load(rt, i);
        self.fill_sidebar(rt, i);
        self.update(rt, i);
        self.read_drives(rt);
    }

    fn start_folder(&self, kind: &Kind, dialog: &FileDialog) -> PathBuf {
        let last = if kind.saves() {
            &self.last_saved
        } else {
            &self.last_opened
        };
        let wanted = dialog.current_folder.clone().or_else(|| last.clone());
        let usual = if kind.saves() {
            self.user_dirs.get(UserDir::Download).map(Path::to_path_buf)
        } else {
            None
        };
        model::existing(&wanted.or(usual).unwrap_or_else(|| self.base.home.clone()))
    }

    fn build(&self, app: &mut App, plan: &Plan<'_>, state: &State) -> (Ids, Vec<Extra>) {
        let shell = app.add(Shell);
        let root = app.add_child(shell, Flex::column().surface(Surface::Window));
        let bar = |app: &mut App| {
            app.add_child(
                root,
                Flex::row()
                    .spacing(4.0)
                    .padding(Insets::xy(8.0, 4.0))
                    .cross(CrossAlign::Center)
                    .surface(Surface::Chrome),
            )
        };
        let name = if let Kind::Save { name } = plan.kind {
            let row = bar(app);
            app.add_child(row, Label::new(tr("Name:")));
            let field = app.add_child(row, TextField::new(name));
            app.update_props(field, |p| p.flex = 1.0);
            let stem = stem_range(name, false);
            app.with_widget::<TextField, _>(field, |f, cx| f.select(cx, stem));
            Some(field)
        } else {
            None
        };
        let tools = bar(app);
        let back = tool(
            app,
            tools,
            Button::tool("go-previous"),
            tr("Zurück (Alt+Links)"),
        );
        let forward = tool(app, tools, Button::tool("go-next"), tr("Vor (Alt+Rechts)"));
        let up = tool(
            app,
            tools,
            Button::tool("go-up"),
            tr("Übergeordneter Ordner (Alt+Hoch)"),
        );
        app.add_child(tools, Separator::vertical());
        let mode = state.mode_for("default");
        let toggle = |icon, on| Button::tool(icon).kind(ButtonKind::ToolToggle).checked(on);
        let details = tool(
            app,
            tools,
            toggle("view-list", mode == ViewMode::Details),
            tr("Details (Strg+1)"),
        );
        let icons = tool(
            app,
            tools,
            toggle("view-grid", mode == ViewMode::Icons),
            tr("Symbole (Strg+2)"),
        );
        app.add_child(tools, Separator::vertical());
        let new_folder = tool(
            app,
            tools,
            Button::tool("folder-new"),
            tr("Neuer Ordner (Strg+Umschalt+N)"),
        );
        app.add_child(tools, Separator::vertical());
        let crumbs = app.add_child(tools, Crumbs::new(&self.base.home));
        app.update_props(crumbs, |p| p.flex = 1.0);

        let body = app.add_child(root, Flex::row().padding(Insets::all(8.0)));
        app.update_props(body, |p| p.flex = 1.0);
        let split = app.add_child(
            body,
            Splitter::horizontal()
                .position(state.window.sidebar)
                .min_sizes(120.0, 240.0)
                .single_below(440.0),
        );
        app.update_props(split, |p| p.flex = 1.0);
        let sidebar = app.add_child(split, Sidebar::new());
        let model = DirModel::new(state.sort(), state.view.show_hidden);
        let view = app.add_child(split, FileView::new(model, self.deps.clone()));
        app.with_widget::<FileView, _>(view, |v, cx| {
            v.set_mode(cx, mode);
            v.set_icon_size(cx, state.view.icon_size);
            v.set_columns(cx, &state.view.columns);
        });

        let bottom = app.add_child(
            root,
            Flex::column()
                .spacing(8.0)
                .padding(Insets::xy(8.0, 8.0))
                .surface(Surface::Chrome),
        );
        let mut extras = Vec::new();
        for some in plan.choices.chunks(CHOICES_PER_ROW) {
            let row = app.add_child(bottom, Flex::row().spacing(8.0).cross(CrossAlign::Center));
            for choice in some {
                let value = model::initial(choice);
                let text = model::label(&choice.label);
                let widget = if choice.options.is_empty() {
                    app.add_child(row, CheckBox::new(&text).checked(value == "true"))
                } else {
                    app.add_child(row, Label::new(&text));
                    let names: Vec<String> = choice
                        .options
                        .iter()
                        .map(|(_, l)| model::label(l))
                        .collect();
                    let at = choice.options.iter().position(|(id, _)| *id == value);
                    app.add_child(row, ComboBox::new(&names).selected(at.unwrap_or(0)))
                };
                extras.push(Extra {
                    choice: choice.clone(),
                    widget,
                    value,
                });
            }
        }
        let row = app.add_child(bottom, Flex::row().spacing(8.0).cross(CrossAlign::Center));
        let filter = plan.filter.map(|at| {
            app.add_child(row, Label::new(tr("Art:")));
            let names: Vec<String> = plan.filters.iter().map(|f| model::label(&f.name)).collect();
            app.add_child(row, ComboBox::new(&names).selected(at).width(200.0))
        });
        let hint = app.add_child(row, Label::new("").style(LabelStyle::Dim));
        app.update_props(hint, |p| p.flex = 1.0);
        let cancel = app.add_child(row, Button::new(tr("Abbrechen")));
        let accept = app.add_child(row, Button::new(&plan.accept).kind(ButtonKind::Default));
        for b in [cancel, accept] {
            app.update_props(b, |p| p.min.w = 96.0);
        }
        app.set_root(shell);
        app.set_focus(Some(name.unwrap_or(view)));
        let ids = Ids {
            back,
            forward,
            up,
            details,
            icons,
            new_folder,
            crumbs,
            sidebar,
            view,
            name,
            filter,
            hint,
            cancel,
            accept,
        };
        (ids, extras)
    }

    fn index(&self, win: Window) -> Option<usize> {
        self.open.iter().position(|d| d.win == win)
    }

    /// Closes dialog `i`. `None` is for requests nobody waits for any more.
    fn finish(&mut self, rt: &mut Runtime, i: usize, answer: Option<DialogResponse>) {
        let mut d = self.open.remove(i);
        d.cancel.cancel();
        if let Some(w) = &mut self.watcher {
            w.unwatch(&d.folder);
        }
        if let (Some(reply), Some(answer)) = (d.reply.take(), answer) {
            // Too late: the program has given up in the meantime.
            let _ = reply.send(answer);
        }
        rt.close_window(d.win);
    }

    fn view<R>(
        &self,
        rt: &mut Runtime,
        i: usize,
        f: impl FnOnce(&mut FileView, &mut Cx<'_>) -> R,
    ) -> Option<R> {
        let d = self.open.get(i)?;
        rt.ui(d.win)?.with_widget::<FileView, _>(d.ids.view, f)
    }

    // ---- folders ----

    fn watch(&mut self, dir: &Path) {
        if let Some(Err(e)) = self.watcher.as_mut().map(|w| w.watch(dir)) {
            tracing::debug!("not watching {}: {e}", dir.display());
        }
    }

    fn load(&mut self, rt: &mut Runtime, i: usize) {
        let (Some(tx), Some(d)) = (self.load.clone(), self.open.get_mut(i)) else {
            return;
        };
        d.cancel.cancel();
        d.cancel = CancelToken::new();
        d.generation += 1;
        let ticket = Ticket {
            tab: d.request.0,
            generation: d.generation,
        };
        let (dir, cancel) = (d.folder.clone(), d.cancel.clone());
        self.view(rt, i, |v, cx| {
            v.model_mut().clear();
            v.set_dir(cx, Some(dir.clone()), false);
            v.set_placeholder(cx, tr("Wird geladen …"));
            v.refresh(cx);
        });
        let src = self.sources.clone();
        if let Err(e) = loader::spawn(Location::Dir(dir), ticket, src, cancel, move |m| tx.send(m))
        {
            tracing::error!("loader not started: {e}");
        }
    }

    fn on_load(&mut self, rt: &mut Runtime, msg: LoadMsg) {
        let t = msg.ticket();
        let Some(i) = self
            .open
            .iter()
            .position(|d| d.request.0 == t.tab && d.generation == t.generation)
        else {
            return;
        };
        match msg {
            LoadMsg::Batch { entries, .. } => {
                let select = self.open[i].select.clone();
                let found = self
                    .view(rt, i, |v, cx| {
                        v.model_mut().extend(entries);
                        v.set_placeholder(cx, "");
                        let found = (!select.is_empty())
                            .then(|| v.model_mut().select_names(&select))
                            .flatten();
                        if let Some(p) = found {
                            v.reveal(cx, p);
                        }
                        v.refresh(cx);
                        found
                    })
                    .flatten();
                if let Some(pos) = found {
                    self.open[i].select.clear();
                    if std::mem::take(&mut self.open[i].name_it) {
                        let id = self.open[i].ids.view;
                        if let Some(app) = rt.ui(self.open[i].win) {
                            app.set_focus(Some(id));
                        }
                        self.view(rt, i, |v, cx| v.start_rename(cx, pos));
                    }
                }
            }
            LoadMsg::Done { .. } => {
                self.view(rt, i, |v, cx| {
                    v.set_placeholder(cx, tr("Nichts Passendes in diesem Ordner."));
                    v.refresh(cx);
                });
            }
            LoadMsg::Failed { error, .. } => {
                let text = tr!(
                    "Der Ordner ließ sich nicht lesen: {grund}",
                    grund = io_text(&error)
                );
                self.view(rt, i, |v, cx| v.set_placeholder(cx, &text));
            }
        }
        self.update(rt, i);
    }

    fn visit(&mut self, rt: &mut Runtime, i: usize, folder: PathBuf) {
        let Some(d) = self.open.get_mut(i) else {
            return;
        };
        let old = std::mem::replace(&mut d.folder, folder.clone());
        if let Some(w) = &mut self.watcher {
            w.unwatch(&old);
        }
        self.watch(&folder);
        self.load(rt, i);
        self.mark_sidebar(rt, i);
        self.update(rt, i);
    }

    fn navigate(&mut self, rt: &mut Runtime, i: usize, folder: PathBuf) {
        let Some(d) = self.open.get_mut(i) else {
            return;
        };
        if d.folder != folder {
            d.history.push(Visit::new(Location::Dir(d.folder.clone())));
            self.visit(rt, i, folder);
        }
    }

    fn step(&mut self, rt: &mut Runtime, i: usize, forward: bool) {
        let d = &mut self.open[i];
        let here = Visit::new(Location::Dir(d.folder.clone()));
        let to = if forward {
            d.history.forward(here)
        } else {
            d.history.back(here)
        };
        if let Some(dir) = to.and_then(|v| v.location.dir().map(Path::to_path_buf)) {
            self.visit(rt, i, dir);
        }
    }

    fn go_up(&mut self, rt: &mut Runtime, i: usize) {
        let d = &mut self.open[i];
        let from = d.folder.clone();
        if let Some(parent) = from.parent() {
            d.select = from.file_name().map(OsStr::to_owned).into_iter().collect();
            self.navigate(rt, i, parent.to_path_buf());
        }
    }

    fn on_watch(&mut self, rt: &mut Runtime) {
        if let Some(w) = &mut self.watcher {
            w.read(&mut self.pending);
        }
        if !self.pending.is_empty() && !self.settling {
            self.settling = true;
            let added = rt.add_timer(SETTLE, |rt| {
                with(|c| {
                    c.settling = false;
                    c.settle(rt);
                });
                Repeat::Stop
            });
            if added.is_err() {
                self.settling = false;
            }
        }
    }

    fn settle(&mut self, rt: &mut Runtime) {
        for (dir, changes) in std::mem::take(&mut self.pending) {
            let shown: Vec<usize> = (0..self.open.len())
                .filter(|&i| self.open[i].folder == dir)
                .collect();
            if changes.gone {
                for i in shown {
                    self.visit(rt, i, model::existing(&dir));
                }
                continue;
            }
            if changes.reload {
                for i in shown {
                    let names = self.view(rt, i, |v, _| v.model().selected_names());
                    self.open[i].select = names.unwrap_or_default();
                    self.load(rt, i);
                }
                continue;
            }
            let names: Vec<OsString> = changes.changed.into_iter().chain(changes.removed).collect();
            let src = self.sources.clone();
            // `refresh` finds out itself which of the names are gone.
            let spawned = rt.spawn(
                move || loader::refresh(&dir, names, &src),
                |rt, r| with(|c| c.refreshed(rt, &r)),
            );
            if let Err(e) = spawned {
                tracing::warn!("refresh not started: {e}");
            }
        }
    }

    fn refreshed(&mut self, rt: &mut Runtime, r: &loader::Refresh) {
        for i in 0..self.open.len() {
            if self.open[i].folder != r.dir {
                continue;
            }
            self.view(rt, i, |v, cx| {
                v.model_mut().remove_names(&r.removed);
                v.model_mut().upsert(r.entries.clone());
                v.refresh(cx);
            });
            self.update(rt, i);
        }
    }

    fn on_thumbnail(&mut self, rt: &mut Runtime, done: Done) {
        self.deps.thumbs.borrow_mut().put(done);
        for i in 0..self.open.len() {
            self.view(rt, i, |_, cx| cx.request_paint());
        }
    }

    // ---- sidebar ----

    fn fill_sidebar(&mut self, rt: &mut Runtime, i: usize) {
        let bookmarks = Bookmarks::load(Bookmarks::default_path(&self.base));
        let rows = side_rows(&SideSource {
            base: &self.base,
            user_dirs: &self.user_dirs,
            bookmarks: &bookmarks,
            volumes: &self.volumes,
            trash_icon: None,
        });
        let Some(d) = self.open.get_mut(i) else {
            return;
        };
        let mut items = Vec::new();
        d.side.clear();
        for (mut item, target) in rows {
            // Ejecting and dropping belong to the file manager.
            item.eject = false;
            item.drop = false;
            items.push(item);
            d.side.push(target);
        }
        let mark = side_mark(&d.side, &Location::Dir(d.folder.clone()));
        let id = d.ids.sidebar;
        if let Some(app) = rt.ui(d.win) {
            app.with_widget::<Sidebar, _>(id, |s, cx| s.set_items(cx, items, mark));
        }
    }

    fn mark_sidebar(&mut self, rt: &mut Runtime, i: usize) {
        let d = &self.open[i];
        let mark = side_mark(&d.side, &Location::Dir(d.folder.clone()));
        if let Some(app) = rt.ui(d.win) {
            app.with_widget::<Sidebar, _>(d.ids.sidebar, |s, cx| {
                let items = s.items().to_vec();
                s.set_items(cx, items, mark);
            });
        }
    }

    /// The drives as they are when a dialog opens; the bus may take a
    /// moment, the window does not wait for it.
    fn read_drives(&mut self, rt: &mut Runtime) {
        let known = self.drives.clone();
        let spawned = rt.spawn(
            move || {
                let drives = match known {
                    Some(d) => d,
                    None => Drives::connect()?,
                };
                let volumes = drives.volumes()?;
                Ok::<_, pinkstar_files::drives::DrivesError>((drives, volumes))
            },
            |rt, r| match r {
                Ok((drives, volumes)) => with(|c| {
                    c.drives = Some(drives);
                    if c.volumes != volumes {
                        c.volumes = volumes;
                        for i in 0..c.open.len() {
                            c.fill_sidebar(rt, i);
                        }
                    }
                }),
                Err(e) => tracing::info!("drives not available: {e}"),
            },
        );
        if let Err(e) = spawned {
            tracing::warn!("drives not read: {e}");
        }
    }

    fn side_chosen(&mut self, rt: &mut Runtime, i: usize, row: usize) {
        let Some(target) = self.open[i].side.get(row).cloned() else {
            return;
        };
        if let Some(Location::Dir(path)) = side_location(&target) {
            match path.parent() {
                // A bookmarked file: its folder, with the file selected.
                Some(dir) if path.is_file() => {
                    self.open[i].select =
                        path.file_name().map(OsStr::to_owned).into_iter().collect();
                    if self.open[i].folder == dir {
                        self.load(rt, i);
                    } else {
                        self.navigate(rt, i, dir.to_path_buf());
                    }
                }
                _ => self.navigate(rt, i, path),
            }
            return;
        }
        let (SideTarget::Drive(volume), Some(drives)) = (target, self.drives.clone()) else {
            return;
        };
        let win = self.open[i].win;
        let spawned = rt.spawn(
            move || drives.mount(&volume),
            move |rt, r| {
                with(|c| {
                    let Some(i) = c.index(win) else {
                        return;
                    };
                    match r {
                        Ok(dir) => c.navigate(rt, i, dir),
                        Err(e) => {
                            tracing::info!("not mounted: {e}");
                            c.say(rt, i, tr("Das Laufwerk ließ sich nicht einbinden."));
                        }
                    }
                    c.read_drives(rt);
                });
            },
        );
        if let Err(e) = spawned {
            tracing::warn!("mount not started: {e}");
        }
    }

    // ---- what the window shows ----

    fn say(&self, rt: &mut Runtime, i: usize, text: &str) {
        let d = &self.open[i];
        if let Some(app) = rt.ui(d.win) {
            app.with_widget::<Label, _>(d.ids.hint, |l, cx| l.set_text(cx, text));
        }
    }

    fn name_typed(&self, rt: &mut Runtime, i: usize) -> Option<String> {
        let d = &self.open[i];
        let field = d.ids.name?;
        Some(rt.ui(d.win)?.widget::<TextField>(field)?.text().to_owned())
    }

    /// Whether the button that answers would do something.
    fn ready(&self, rt: &mut Runtime, i: usize) -> bool {
        match &self.open[i].kind {
            Kind::Open { .. } => self
                .view(rt, i, |v, _| !v.model().selected_positions().is_empty())
                .unwrap_or(false),
            Kind::Save { .. } => self.name_typed(rt, i).is_some_and(|n| !n.is_empty()),
            Kind::Folder { .. } | Kind::SaveInto { .. } => true,
        }
    }

    fn update(&mut self, rt: &mut Runtime, i: usize) {
        let ready = self.ready(rt, i);
        let d = &self.open[i];
        let loc = Location::Dir(d.folder.clone());
        let states = [
            (d.ids.accept, ready),
            (d.ids.back, d.history.can_back()),
            (d.ids.forward, d.history.can_forward()),
            (d.ids.up, d.folder.parent().is_some()),
        ];
        if let Some(app) = rt.ui(d.win) {
            for (id, on) in states {
                if app.props(id).is_some_and(|p| p.disabled == on) {
                    app.update_props(id, |p| p.disabled = !on);
                }
            }
            app.with_widget::<Crumbs, _>(d.ids.crumbs, |c, cx| c.set_location(cx, &loc));
        }
    }

    fn apply_filter(&mut self, rt: &mut Runtime, i: usize) {
        let d = &self.open[i];
        let kind = d.kind.clone();
        let filter = d.filter.and_then(|f| d.filters.get(f)).cloned();
        let db = Arc::clone(&self.db);
        self.view(rt, i, |v, cx| {
            v.model_mut().set_accept(Some(Rc::new(
                move |e: &pinkstar_files_app::entry::Entry| {
                    model::shows(&kind, filter.as_ref(), e, &db)
                },
            )));
            v.refresh(cx);
        });
    }

    fn set_mode(&mut self, rt: &mut Runtime, i: usize, mode: ViewMode) {
        self.view(rt, i, |v, cx| v.set_mode(cx, mode));
        let d = &self.open[i];
        if let Some(app) = rt.ui(d.win) {
            for (id, own) in [
                (d.ids.details, ViewMode::Details),
                (d.ids.icons, ViewMode::Icons),
            ] {
                app.with_widget::<Button, _>(id, |b, cx| b.set_checked(cx, own == mode));
            }
        }
    }

    // ---- actions ----

    fn action(&mut self, rt: &mut Runtime, win: Window, a: Action) {
        let Some(i) = self.index(win) else {
            return;
        };
        let (ids, src) = (self.open[i].ids, a.source);
        if let Some((popup, path)) = self.open[i].question.clone() {
            if src == popup {
                let yes = matches!(a.kind, ActionKind::Activated(0));
                let over = matches!(
                    a.kind,
                    ActionKind::Activated(_) | ActionKind::Cancelled | ActionKind::PopupClosed
                );
                if over {
                    self.open[i].question = None;
                    if let Some(app) = rt.ui(win) {
                        app.close_popup(popup);
                        app.set_focus(ids.name);
                    }
                }
                if yes {
                    self.chosen(rt, i, vec![path]);
                }
                return;
            }
        }
        match a.kind {
            ActionKind::Clicked if src == ids.cancel => {
                self.finish(rt, i, Some(DialogResponse::Cancelled));
            }
            ActionKind::Clicked if src == ids.accept => self.accept(rt, i),
            ActionKind::Clicked if src == ids.back => self.step(rt, i, false),
            ActionKind::Clicked if src == ids.forward => self.step(rt, i, true),
            ActionKind::Clicked if src == ids.up => self.go_up(rt, i),
            ActionKind::Clicked if src == ids.new_folder => self.new_folder(rt, i),
            ActionKind::Toggled(_) if src == ids.details => {
                self.set_mode(rt, i, ViewMode::Details);
            }
            ActionKind::Toggled(_) if src == ids.icons => self.set_mode(rt, i, ViewMode::Icons),
            ActionKind::Toggled(on) => {
                if let Some(e) = self.open[i].extras.iter_mut().find(|e| e.widget == src) {
                    e.value = on.to_string();
                }
            }
            ActionKind::Selected(Some(n)) if src == ids.sidebar => self.side_chosen(rt, i, n),
            ActionKind::Selected(_) if src == ids.view => self.selected(rt, i),
            ActionKind::Selected(Some(n)) if Some(src) == ids.filter => {
                self.open[i].filter = Some(n);
                self.apply_filter(rt, i);
                self.update(rt, i);
            }
            ActionKind::Selected(Some(n)) => {
                if let Some(e) = self.open[i].extras.iter_mut().find(|e| e.widget == src) {
                    if let Some((id, _)) = e.choice.options.get(n) {
                        e.value = id.clone();
                    }
                }
            }
            ActionKind::Activated(n) if src == ids.crumbs => {
                let dir = rt
                    .ui(win)
                    .and_then(|app| app.widget::<Crumbs>(ids.crumbs))
                    .and_then(|c| c.location(n)?.dir().map(Path::to_path_buf));
                if let Some(dir) = dir {
                    self.navigate(rt, i, dir);
                }
            }
            ActionKind::Activated(n) if src == ids.view => {
                let entry = self
                    .view(rt, i, |v, _| {
                        v.model().get(n).map(|e| (e.dir_like, e.os_name_owned()))
                    })
                    .flatten();
                match entry {
                    Some((true, name)) => {
                        let dir = self.open[i].folder.join(name);
                        self.navigate(rt, i, dir);
                    }
                    Some((false, _)) => self.accept(rt, i),
                    None => {}
                }
            }
            ActionKind::TextChanged(_) if Some(src) == ids.name => {
                self.say(rt, i, "");
                self.update(rt, i);
            }
            ActionKind::Submitted(_) if Some(src) == ids.name => self.accept(rt, i),
            ActionKind::Submitted(_) if src == ids.view => self.renamed(rt, i),
            ActionKind::Cancelled if Some(src) == ids.name => {
                self.finish(rt, i, Some(DialogResponse::Cancelled));
            }
            ActionKind::Menu(cmd) => self.command(rt, i, &cmd),
            _ => {}
        }
    }

    fn command(&mut self, rt: &mut Runtime, i: usize, cmd: &str) {
        match cmd {
            "escape" | "quit" | "close-tab" => {
                self.finish(rt, i, Some(DialogResponse::Cancelled));
            }
            ACCEPT => self.accept(rt, i),
            "back" => self.step(rt, i, false),
            "forward" => self.step(rt, i, true),
            "up" => self.go_up(rt, i),
            "home" => {
                let home = self.base.home.clone();
                self.navigate(rt, i, home);
            }
            "reload" => self.load(rt, i),
            "details" => self.set_mode(rt, i, ViewMode::Details),
            "icons" => self.set_mode(rt, i, ViewMode::Icons),
            "new-folder" => self.new_folder(rt, i),
            "hidden" => {
                self.view(rt, i, |v, cx| {
                    let on = !v.model().show_hidden();
                    v.model_mut().set_show_hidden(on);
                    v.refresh(cx);
                });
                self.update(rt, i);
            }
            "select-all" if self.open[i].kind.multiple() => {
                self.view(rt, i, |v, cx| {
                    v.model_mut().select_all();
                    v.refresh(cx);
                });
                self.update(rt, i);
            }
            _ => {}
        }
    }

    /// The selection in the folder changed.
    fn selected(&mut self, rt: &mut Runtime, i: usize) {
        let multiple = self.open[i].kind.multiple();
        let file = self
            .view(rt, i, |v, cx| {
                let m = v.model_mut();
                if !multiple && m.selected_positions().len() > 1 {
                    match m
                        .current()
                        .or_else(|| m.selected_positions().first().copied())
                    {
                        Some(c) => m.select_only(c),
                        None => m.clear_selection(),
                    }
                    v.refresh(cx);
                }
                v.model()
                    .selected_entries()
                    .first()
                    .filter(|e| !e.dir_like)
                    .map(|e| e.name.to_string())
            })
            .flatten();
        let d = &self.open[i];
        if let (Some(name), Some(field)) = (file, d.ids.name) {
            if let Some(app) = rt.ui(d.win) {
                app.with_widget::<TextField, _>(field, |f, cx| f.set_text(cx, &name));
            }
        }
        self.say(rt, i, "");
        self.update(rt, i);
    }

    fn new_folder(&mut self, rt: &mut Runtime, i: usize) {
        let dir = self.open[i].folder.clone();
        let name = model::free_name(OsStr::new(tr("Neuer Ordner")), |n| {
            std::fs::symlink_metadata(dir.join(n)).is_ok()
        });
        match jobs::create_dir(&dir, &name) {
            Ok(_) => {
                self.open[i].select = vec![name];
                self.open[i].name_it = true;
                self.load(rt, i);
            }
            Err(e) => {
                let text = tr!(
                    "Der Ordner ließ sich nicht anlegen: {grund}",
                    grund = io_text(&e)
                );
                self.say(rt, i, &text);
            }
        }
    }

    /// The name of the new folder was typed.
    fn renamed(&mut self, rt: &mut Runtime, i: usize) {
        let Some((old, new)) = self.view(rt, i, |v, _| v.take_renamed()).flatten() else {
            return;
        };
        let new = OsString::from(new);
        if new == old {
            return;
        }
        match jobs::rename(&self.open[i].folder.join(&old), &new) {
            Ok(_) => self.open[i].select = vec![new],
            Err(e) => {
                let text = tr!(
                    "Der Name ließ sich nicht ändern: {grund}",
                    grund = io_text(&e)
                );
                self.say(rt, i, &text);
                self.open[i].select = vec![old];
            }
        }
        self.load(rt, i);
    }

    /// The button that answers, or Enter.
    fn accept(&mut self, rt: &mut Runtime, i: usize) {
        if !self.ready(rt, i) {
            return;
        }
        let folder = self.open[i].folder.clone();
        let picked: Vec<(bool, PathBuf)> = self
            .view(rt, i, |v, _| {
                v.model()
                    .selected_entries()
                    .iter()
                    .map(|e| (e.dir_like, folder.join(e.os_name())))
                    .collect()
            })
            .unwrap_or_default();
        match self.open[i].kind.clone() {
            Kind::Open { .. } => {
                let files: Vec<PathBuf> = picked
                    .iter()
                    .filter(|(dir, _)| !dir)
                    .map(|(_, p)| p.clone())
                    .collect();
                if files.is_empty() {
                    if let [(_, dir)] = picked.as_slice() {
                        self.navigate(rt, i, dir.clone());
                    }
                } else {
                    self.chosen(rt, i, files);
                }
            }
            Kind::Folder { .. } => {
                let dirs: Vec<PathBuf> = picked.into_iter().map(|(_, p)| p).collect();
                self.chosen(rt, i, if dirs.is_empty() { vec![folder] } else { dirs });
            }
            Kind::SaveInto { names } => {
                let dir = match picked.as_slice() {
                    [(true, dir)] => dir.clone(),
                    _ => folder,
                };
                if self.writable(rt, i, &dir) {
                    self.chosen(rt, i, model::save_into(&dir, &names));
                }
            }
            Kind::Save { .. } => self.save(rt, i, &folder),
        }
    }

    fn writable(&self, rt: &mut Runtime, i: usize, dir: &Path) -> bool {
        use rustix::fs::{access, Access};
        let ok = access(dir, Access::WRITE_OK | Access::EXEC_OK).is_ok();
        if !ok {
            self.say(rt, i, tr("In diesem Ordner fehlt das Schreibrecht."));
        }
        ok
    }

    fn save(&mut self, rt: &mut Runtime, i: usize, folder: &Path) {
        let name = self.name_typed(rt, i).unwrap_or_default();
        if let Some(problem) = model::name_problem(&name) {
            self.say(rt, i, problem);
            return;
        }
        let path = folder.join(&name);
        if path.is_dir() {
            self.navigate(rt, i, path);
            return;
        }
        if !self.writable(rt, i, folder) {
            return;
        }
        if std::fs::symlink_metadata(&path).is_err() {
            self.chosen(rt, i, vec![path]);
            return;
        }
        let text = tr!(
            "„{name}“ gibt es hier schon. Beim Ersetzen geht der bisherige Inhalt verloren.",
            name = model::line(&name, 80)
        );
        let question = MessageDialog::new(MessageKind::Warning, tr("Datei ersetzen?"), &text)
            .buttons(&[tr("&Ersetzen"), tr("Abbrechen")])
            .default_button(1)
            .cancel_button(1);
        if let Some(app) = rt.ui(self.open[i].win) {
            let popup = app.open_popup(question, Placement::Center);
            app.set_focus(Some(popup));
            self.open[i].question = Some((popup, path));
        }
    }

    fn chosen(&mut self, rt: &mut Runtime, i: usize, files: Vec<PathBuf>) {
        let d = &self.open[i];
        let last = if d.kind.saves() {
            &mut self.last_saved
        } else {
            &mut self.last_opened
        };
        *last = Some(d.folder.clone());
        let answer = FileSelection {
            files,
            choices: d
                .extras
                .iter()
                .map(|e| (e.choice.id.clone(), e.value.clone()))
                .collect(),
            current_filter: d.filter.and_then(|f| d.filters.get(f)).cloned(),
            writable: true,
        };
        self.finish(rt, i, Some(DialogResponse::Files(answer)));
    }
}
