// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The running file manager: services shared by all windows, the main
//! windows with their tabs, and the small windows for questions and jobs.
//!
//! Everything lives in one [`Files`] behind `Rc<RefCell<_>>`; event loop
//! callbacks borrow it for the duration of one event. Work that touches
//! the disk at length runs on threads and reports back through channels.

mod build;
mod bus;
mod cmd;
mod dlg;
mod drop;
mod jobs;
mod nav;
mod props;
mod side;

use crate::text;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use orbit_files::drives::{Drives, Volume};
use orbit_files::places::Bookmarks;
use orbit_files::props::SelectionSummary;
use orbit_files::thumbnails::ThumbnailCache;
use orbit_files::trash::Trash;
use orbit_files::{CancelToken, OwnerCache};
use orbit_kit::wayland::{Repeat, Runtime, Sender, Window};
use orbit_kit::{Cx, WidgetId};
use orbit_settings::{language, Store};
use orbit_xdg::{BaseDirs, Env, MimeDb, UserDirs};

use crate::args::Options;
use crate::clipboard::Clipboard;
use crate::history::History;
use crate::launch::Launcher;
use crate::loader::{LoadMsg, Sources};
use crate::location::Location;
use crate::mimetext::MimeText;
use crate::model::DirModel;
use crate::ops::JobMsg;
use crate::state::State;
use crate::tabs::TabList;
use crate::thumbs::{Done, ThumbStore, Thumbnailer, STORE_BYTES};
use crate::undo::UndoStack;
use crate::watch::{DirChanges, Watcher};

use super::icons::Icons;
use super::menus::{MenuState, Target};
use super::view::{FileView, ViewDeps};

pub use dlg::Dlg;
pub use jobs::JobState;
pub use side::{side_location, side_mark, side_rows, SideSource};

/// App id of every window, matching the desktop file.
pub const APP_ID: &str = "pinkstaros-files";
/// Changes in a folder are applied after it was quiet this long.
const SETTLE: Duration = Duration::from_millis(120);

pub type Shared = Rc<RefCell<Files>>;

/// Ids of the widgets of a main window.
#[derive(Debug, Clone, Copy)]
pub struct Ids {
    pub root: WidgetId,
    pub menubar: WidgetId,
    pub back: WidgetId,
    pub forward: WidgetId,
    pub up: WidgetId,
    pub reload: WidgetId,
    pub details: WidgetId,
    pub icons: WidgetId,
    pub new_folder: WidgetId,
    pub search_toggle: WidgetId,
    pub crumbs: WidgetId,
    pub address: WidgetId,
    pub search_bar: WidgetId,
    pub search_field: WidgetId,
    pub search_spinner: WidgetId,
    pub search_info: WidgetId,
    pub search_close: WidgetId,
    pub split: WidgetId,
    pub sidebar: WidgetId,
    pub tabstrip: WidgetId,
    pub view: WidgetId,
    pub status: WidgetId,
    pub free: WidgetId,
}

/// A running search of a tab.
#[derive(Debug)]
pub struct SearchRun {
    pub query: String,
    pub cancel: CancelToken,
    pub done: bool,
    pub hits: usize,
}

/// One tab of a main window.
#[derive(Debug)]
pub struct Tab {
    pub id: u64,
    pub location: Location,
    pub history: History,
    /// The entries while another tab of the window is shown.
    pub stash: Option<DirModel>,
    pub stash_scroll: f32,
    /// Load generation; messages of older loads are dropped.
    pub generation: u64,
    pub cancel: CancelToken,
    pub loading: bool,
    pub error: Option<String>,
    /// Names to select once they arrive.
    pub select: Vec<OsString>,
    pub scroll_to: Option<f32>,
    pub search: Option<SearchRun>,
    pub free: Option<u64>,
}

/// What a row of the sidebar stands for.
#[derive(Debug, Clone, PartialEq)]
pub enum SideTarget {
    Place(Location),
    Bookmark { uri: String, location: Location },
    Drive(Box<Volume>),
}

/// What an open context menu was opened on.
#[derive(Debug, Clone, PartialEq)]
pub enum Ctx {
    View(Target),
    Side(usize),
    Tab(usize),
}

/// A main window.
pub struct MainWin {
    pub win: Window,
    pub ids: Ids,
    pub tabs: TabList<Tab>,
    pub side: Vec<SideTarget>,
    pub ctx: Option<Ctx>,
    pub menus: Option<MenuState>,
    pub editing_address: bool,
    pub search_open: bool,
}

/// Everything the windows share.
pub struct Files {
    pub(crate) me: Weak<RefCell<Files>>,
    pub(crate) base: BaseDirs,
    pub(crate) user_dirs: UserDirs,
    pub(crate) home: PathBuf,
    pub(crate) sources: Sources,
    pub(crate) deps: ViewDeps,
    pub(crate) launcher: Launcher,
    pub(crate) trash: Trash,
    pub(crate) trash_full: bool,
    pub(crate) drives: Option<Drives>,
    pub(crate) volumes: Vec<Volume>,
    /// Bluetooth devices that take files, as of the last look.
    pub(crate) receivers: Vec<orbit_obex::devices::Device>,
    pub(crate) mock_drives: bool,
    pub(crate) bookmarks: Bookmarks,
    pub(crate) clipboard: Clipboard,
    pub(crate) undo: UndoStack,
    pub(crate) state: State,
    pub(crate) state_path: PathBuf,
    pub(crate) watcher: Option<Watcher>,
    pub(crate) pending: HashMap<PathBuf, DirChanges>,
    pub(crate) settle_armed: bool,
    pub(crate) load_tx: Option<Sender<LoadMsg>>,
    pub(crate) job_tx: Option<Sender<JobMsg>>,
    pub(crate) size_tx: Option<Sender<(Window, SelectionSummary)>>,
    pub(crate) next_id: u64,
    pub(crate) wins: Vec<MainWin>,
    pub(crate) dialogs: Vec<Dlg>,
    pub(crate) jobs: Vec<JobState>,
    pub(crate) progress: Option<jobs::ProgressWin>,
    pub(crate) opts: Options,
    pub(crate) first_frame: Option<Duration>,
    /// `--stats` has reported the first entries.
    pub(crate) first_rows: bool,
}

thread_local! {
    /// The state of this process, for callbacks that come back from
    /// worker threads and so cannot carry an `Rc` themselves.
    static CURRENT: RefCell<Weak<RefCell<Files>>> = const { RefCell::new(Weak::new()) };
}

/// [`with`] for the state of this process.
pub fn with_current(f: impl FnOnce(&mut Files)) {
    let weak = CURRENT.with(|c| c.borrow().clone());
    with(&weak, f);
}

/// Borrow `shared` for one callback; a callback that arrives while the
/// state is borrowed (it should not) is dropped with a log line instead of
/// a panic.
pub fn with(weak: &Weak<RefCell<Files>>, f: impl FnOnce(&mut Files)) {
    let Some(rc) = weak.upgrade() else {
        return;
    };
    match rc.try_borrow_mut() {
        Ok(mut files) => f(&mut files),
        Err(_) => tracing::warn!("re-entrant callback ignored"),
    };
}

impl Files {
    /// Read settings, bookmarks and the state file. Nothing touches the
    /// event loop yet; see [`Files::install`].
    pub fn new(opts: Options) -> Shared {
        let env = Env::from_process();
        let base = BaseDirs::from_env(&env);
        let user_dirs = UserDirs::load(&base);
        let home = base.home.clone();
        let db = Arc::new(MimeDb::load(&base));
        let trash = Trash::new(&base);
        let mut data_dirs = vec![base.data_home.clone()];
        data_dirs.extend(base.data_dirs.iter().cloned());
        let cache = ThumbnailCache::new(&base);
        let deps = ViewDeps {
            icons: Rc::new(RefCell::new(Icons::new(db.clone(), &home, &user_dirs))),
            describe: Rc::new(RefCell::new(MimeText::new(data_dirs))),
            thumbs: Rc::new(RefCell::new(ThumbStore::new(STORE_BYTES))),
            thumbnailer: None,
            cache_root: cache.root().to_path_buf(),
            home: home.clone(),
        };
        let store = Store::from_base(&base);
        language::apply(&store);
        let env = language::environment(&store);
        let settings = store.load::<orbit_settings::DesktopSettings>().value;
        let launcher = Launcher::new(
            base.clone(),
            env,
            db.clone(),
            settings.default_apps.terminal.clone(),
        );
        let state_path = State::default_path(&base);
        let state = State::load(&state_path);
        let bookmarks = Bookmarks::load(Bookmarks::default_path(&base));
        let mock_drives = opts.mock_drives;
        let files = Files {
            me: Weak::new(),
            sources: Sources {
                db,
                owners: OwnerCache::new(),
                trash: trash.clone(),
            },
            user_dirs,
            home,
            deps,
            launcher,
            trash_full: false,
            trash,
            drives: None,
            volumes: Vec::new(),
            receivers: Vec::new(),
            mock_drives,
            bookmarks,
            clipboard: Clipboard::default(),
            undo: UndoStack::default(),
            state,
            state_path,
            watcher: None,
            pending: HashMap::new(),
            settle_armed: false,
            load_tx: None,
            job_tx: None,
            size_tx: None,
            next_id: 1,
            wins: Vec::new(),
            dialogs: Vec::new(),
            jobs: Vec::new(),
            progress: None,
            opts,
            first_frame: None,
            first_rows: false,
            base,
        };
        let rc = Rc::new(RefCell::new(files));
        rc.borrow_mut().me = Rc::downgrade(&rc);
        CURRENT.with(|c| *c.borrow_mut() = Rc::downgrade(&rc));
        rc
    }

    pub(crate) fn weak(&self) -> Weak<RefCell<Files>> {
        self.me.clone()
    }

    pub(crate) fn next_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// Hook channels, folder watching, thumbnails and drives into the
    /// loop and open the first window.
    pub fn install(&mut self, rt: &mut Runtime) -> Result<(), orbit_kit::wayland::Error> {
        let weak = self.weak();
        self.load_tx = Some(rt.channel(move |rt, msg: LoadMsg| {
            with(&weak, |f| f.on_load(rt, msg));
        })?);
        let weak = self.weak();
        self.job_tx = Some(rt.channel(move |rt, msg: JobMsg| {
            with(&weak, |f| f.on_job(rt, msg));
        })?);
        let weak = self.weak();
        self.size_tx = Some(rt.channel(move |rt, (win, s): (Window, SelectionSummary)| {
            with(&weak, |f| f.show_size(rt, win, &s));
        })?);
        let weak = self.weak();
        let thumb_tx = rt.channel(move |rt, done: Done| {
            with(&weak, |f| f.on_thumbnail(rt, done));
        })?;
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(1, 4));
        match Thumbnailer::new(ThumbnailCache::new(&self.base), threads, move |d| {
            thumb_tx.send(d)
        }) {
            Ok(t) => self.deps.thumbnailer = Some(Rc::new(t)),
            Err(e) => tracing::warn!("no thumbnails: {e}"),
        }
        self.install_watcher(rt);
        self.trash_full = !self.trash.is_empty();
        let starts = std::mem::take(&mut self.opts.starts);
        self.install_bus(rt)?;
        if self.opts.dbus {
            // The request that started us brings the window.
            rt.stay_without_windows();
        } else if starts.is_empty() {
            self.open_main(rt, vec![(Location::Dir(self.home.clone()), Vec::new())]);
        } else {
            let tabs = starts.into_iter().map(|s| (s.location, s.select)).collect();
            self.open_main(rt, tabs);
        }
        self.install_drives(rt);
        self.install_probes(rt);
        self.follow_language(rt);
        Ok(())
    }

    /// Speak the language of the settings as soon as it changes.
    fn follow_language(&mut self, rt: &mut Runtime) {
        let store = Store::from_base(&self.base);
        let watcher = match store.watch() {
            Ok(w) => w,
            Err(e) => {
                tracing::warn!("settings are not watched: {e}");
                return;
            }
        };
        let weak = self.weak();
        let added = rt.add_fd(watcher, move |rt, w| {
            if w.dispatch().is_empty() {
                return;
            }
            let new_language = language::apply(&store);
            with(&weak, |f| {
                f.launcher.set_env(language::environment(&store));
                if new_language {
                    f.rebuild_windows(rt);
                }
            });
        });
        if let Err(e) = added {
            tracing::warn!("settings are not watched: {e}");
        }
    }

    /// Watches every trash there is by now; they are created on first use,
    /// each drive has its own.
    pub(crate) fn watch_trash(&mut self) {
        let paths = self.trash.watch_paths();
        if let Some(watcher) = &mut self.watcher {
            for p in paths {
                if !watcher.watched().any(|w| w == p) {
                    let _ = watcher.watch(&p);
                }
            }
        }
    }

    fn install_watcher(&mut self, rt: &mut Runtime) {
        let watcher = match Watcher::new() {
            Ok(w) => w,
            Err(e) => {
                tracing::warn!("folders are not watched: {e}");
                return;
            }
        };
        let fd = match watcher.loop_fd() {
            Ok(fd) => fd,
            Err(e) => {
                tracing::warn!("folders are not watched: {e}");
                return;
            }
        };
        let weak = self.weak();
        let added = rt.add_fd(fd, move |rt, _| {
            with(&weak, |f| f.on_watch(rt));
        });
        if let Err(e) = added {
            tracing::warn!("folders are not watched: {e}");
            return;
        }
        self.watcher = Some(watcher);
        self.watch_trash();
    }

    /// Measurements for `--stats` and the exit for `--quit-after`.
    fn install_probes(&mut self, rt: &mut Runtime) {
        if self.opts.stats {
            let weak = self.weak();
            let started = rt.started();
            let _ = rt.add_timer(Duration::from_millis(5), move |rt| {
                let Some(w) = rt.windows().first().copied() else {
                    return Repeat::After(Duration::from_millis(5));
                };
                match rt.stats(w).and_then(|s| s.first_commit) {
                    Some(d) => {
                        with(&weak, |f| f.first_frame = Some(d));
                        println!(
                            "{}",
                            text::stats_first_frame(
                                d.as_secs_f64() * 1e3,
                                started.elapsed().as_secs_f64() * 1e3
                            )
                        );
                        Repeat::Stop
                    }
                    None => Repeat::After(Duration::from_millis(2)),
                }
            });
        }
        if let Some(after) = self.opts.quit_after {
            let weak = self.weak();
            let stats = self.opts.stats;
            let _ = rt.add_timer(after, move |rt| {
                if stats {
                    with(&weak, |f| f.report_stats(rt));
                }
                with(&weak, |f| f.save_state(rt));
                rt.quit();
                Repeat::Stop
            });
        }
    }

    fn report_stats(&self, rt: &mut Runtime) {
        let rss = std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find(|l| l.starts_with("VmRSS:"))
                    .and_then(|l| l.split_whitespace().nth(1))
                    .and_then(|v| v.parse::<u64>().ok())
            })
            .unwrap_or(0);
        let entries: usize = self
            .wins
            .first()
            .and_then(|w| {
                let id = w.ids.view;
                rt.ui(w.win)
                    .and_then(|app| app.widget::<FileView>(id).map(|v| v.model().total()))
            })
            .unwrap_or(0);
        let frames = rt
            .windows()
            .first()
            .and_then(|w| rt.stats(*w))
            .map_or(0, |s| s.frames);
        println!(
            "{}",
            text::stats_summary(entries, rss as f64 / 1024.0, frames)
        );
    }

    /// Ask the loop to call [`Files::settle`] once the folders are quiet.
    fn arm_settle(&mut self, rt: &mut Runtime) {
        if self.settle_armed {
            return;
        }
        self.settle_armed = true;
        let weak = self.weak();
        let _ = rt.add_timer(SETTLE, move |rt| {
            with(&weak, |f| {
                f.settle_armed = false;
                f.settle(rt);
            });
            Repeat::Stop
        });
    }

    fn on_watch(&mut self, rt: &mut Runtime) {
        if let Some(w) = &mut self.watcher {
            w.read(&mut self.pending);
        }
        if !self.pending.is_empty() {
            self.arm_settle(rt);
        }
    }

    fn on_thumbnail(&mut self, rt: &mut Runtime, done: Done) {
        self.deps.thumbs.borrow_mut().put(done);
        for w in &self.wins {
            let id = w.ids.view;
            if let Some(app) = rt.ui(w.win) {
                app.with_widget::<FileView, _>(id, |_, cx| cx.request_paint());
            }
        }
    }

    pub(crate) fn win_index(&self, w: Window) -> Option<usize> {
        self.wins.iter().position(|m| m.win == w)
    }

    /// Run `f` on the folder view of window `wi`.
    pub(crate) fn view<R>(
        &self,
        rt: &mut Runtime,
        wi: usize,
        f: impl FnOnce(&mut FileView, &mut Cx<'_>) -> R,
    ) -> Option<R> {
        let w = self.wins.get(wi)?;
        let id = w.ids.view;
        rt.ui(w.win)?.with_widget::<FileView, _>(id, f)
    }

    pub(crate) fn save_state(&mut self, rt: &mut Runtime) {
        if let Some(w) = self.wins.first() {
            let (win, ids) = (w.win, w.ids);
            if let Some(app) = rt.ui(win) {
                let size = app.size();
                self.state.window.width = size.w.round();
                self.state.window.height = size.h.round();
                if let Some(v) = app.widget::<FileView>(ids.view) {
                    self.state.view.columns = v.columns().to_vec();
                    self.state.view.icon_size = v.icon_size();
                }
                if let Some(s) = app.widget::<orbit_kit::widgets::Splitter>(ids.split) {
                    self.state.window.sidebar = s.first_size().round();
                }
            }
        }
        if let Err(e) = self.state.save(&self.state_path) {
            tracing::warn!("state not saved: {e}");
        }
    }

    /// Close everything that belongs to main window `wi`.
    pub(crate) fn close_main(&mut self, rt: &mut Runtime, wi: usize) {
        if self.wins.len() == 1 {
            self.save_state(rt);
        }
        let w = self.wins.remove(wi);
        for t in w.tabs.iter() {
            t.cancel.cancel();
            if let Some(s) = &t.search {
                s.cancel.cancel();
            }
            if let Some(d) = t.location.dir() {
                if let Some(watcher) = &mut self.watcher {
                    watcher.unwatch(d);
                }
            }
        }
        rt.close_window(w.win);
        if self.wins.is_empty() {
            // Jobs keep running in their own window; the program ends
            // with the last of them.
            if self.jobs.is_empty() {
                self.close_all_dialogs(rt);
                rt.quit();
            }
        }
    }
}
