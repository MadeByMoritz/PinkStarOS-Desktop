// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The window: tabs with their terminals, commands, menus, search, the
//! close question and everything that ties the terminals to the event
//! loop.

use std::cell::RefCell;
use std::ffi::OsString;
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use orbit_kit::app::{App, Cx, Placement, Props};
use orbit_kit::geom::{Insets, Point, Size};
use orbit_kit::layout::{Flex, Surface};
use orbit_kit::wayland::{self, Repeat, Runtime, SourceId, Window, WindowDesc, WindowState};
use orbit_kit::widgets::{
    Button, ButtonKind, Label, LabelStyle, Menu, MenuItem, MessageDialog, MessageKind, TextField,
};
use orbit_kit::{Action, ActionKind, WidgetId};
use orbit_settings::{language, DesktopSettings, Store, ThemeChoice};
use orbit_term::{PtyCommand, Rgb};
use orbit_xdg::BaseDirs;

use crate::args::Args;
use crate::config::{self, Config, PromptStyle};
use crate::font::{pixels, Fonts, SystemFonts};
use crate::keymap::Command;
use crate::procinfo;
use crate::settings_ui::SettingsDialog;
use crate::shell::{Shell, SEARCH_CLOSE};
use crate::shellint;
use crate::strings::{fill, texts};
use crate::tabbar::{TabBar, TabCommand};
use crate::view::{TermView, ViewEvent, ViewSettings, EVENT_ACTION, ZOOM_ACTION};
use crate::watch::Watcher;

/// Wayland app id; the compositor recognises terminals by it.
pub const APP_ID: &str = "komet";
/// Queued input is retried this often while the program does not read.
const WRITE_RETRY: Duration = Duration::from_millis(4);
/// Quiet time after a change of the settings file before it is read.
const RELOAD_DELAY: Duration = Duration::from_millis(120);
/// Titles follow the running program with this delay, so a flood of
/// output asks the kernel a few times a second at most.
const TITLE_DELAY: Duration = Duration::from_millis(150);
/// One zoom step in points.
const ZOOM_STEP: f32 = 1.0;

struct Tab {
    id: u64,
    view: WidgetId,
    pty: Option<SourceId>,
    child: Option<SourceId>,
    /// Title set by the program (OSC 0/2); empty until then.
    osc_title: String,
    /// Title shown on the tab and the window.
    title: String,
    write_timer: bool,
    sync_timer: bool,
}

struct Ids {
    shell: WidgetId,
    tab_bar: WidgetId,
    field: WidgetId,
    previous: WidgetId,
    next: WidgetId,
    case: WidgetId,
    close: WidgetId,
    status: WidgetId,
}

/// What the close question is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Closing {
    Tab(u64),
    Window,
}

pub struct Komet {
    me: Weak<RefCell<Komet>>,
    win: Window,
    ids: Ids,
    tabs: Vec<Tab>,
    active: usize,
    next_id: u64,
    fonts: Rc<RefCell<Fonts>>,
    config: Config,
    config_path: Option<PathBuf>,
    /// The desktop has its black theme.
    black: bool,
    fixed_title: Option<String>,
    /// Points added to the configured font size (Ctrl+Plus/Minus).
    zoom: f32,
    window_active: bool,
    fullscreen: bool,
    blink_timer: bool,
    title_timer: bool,
    reload_timer: bool,
    search_case: bool,
    confirm: Option<(WidgetId, Closing)>,
    /// The first-start question about the prompt, while it is open.
    prompt_question: Option<WidgetId>,
    /// Ask about the prompt once the window is shown.
    ask_prompt: bool,
    /// The compositor has configured the window.
    shown: bool,
    /// Link under the pointer when the context menu opened.
    menu_link: Option<String>,
    settings: Option<SettingsDialog>,
}

type Shared = Rc<RefCell<Komet>>;

fn with(weak: &Weak<RefCell<Komet>>, f: impl FnOnce(&mut Komet)) {
    if let Some(k) = weak.upgrade() {
        // Callbacks never nest: the loop runs one at a time.
        if let Ok(mut k) = k.try_borrow_mut() {
            f(&mut k);
        }
    }
}

/// Whether the desktop has its black theme.
fn black_theme(store: &Store) -> bool {
    let desktop = store.load::<DesktopSettings>().value;
    desktop.appearance.theme == ThemeChoice::Oled || desktop.accessibility.high_contrast
}

impl Komet {
    /// The emulation's settings. On the black theme the terminal is black,
    /// too, unless its own file names a colour.
    fn core(&self) -> orbit_term::Config {
        let mut core = self.config.core();
        if self.black && self.config.colors.background.is_none() {
            core.scheme.background = Rgb::hex(0);
            core.scheme.cursor_text = Rgb::hex(0);
        }
        core
    }

    fn settings(&self) -> ViewSettings {
        ViewSettings {
            font_size: self.config.font.size,
            opacity: (self.config.window.opacity * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8,
            scrollbar: self.config.window.scrollbar,
            visual_bell: self.config.bell.visual,
        }
    }

    /// Opens the window with its first tab.
    pub fn open(
        rt: &mut Runtime,
        args: Args,
        config: Config,
        config_path: Option<PathBuf>,
    ) -> Result<Shared, wayland::Error> {
        let fonts = Rc::new(RefCell::new(Fonts::new(&config.font.family)));
        let cell = fonts.borrow_mut().metrics(pixels(config.font.size, 1.0));
        let bar = if config.window.scrollbar {
            rt.theme().metrics.scrollbar
        } else {
            0.0
        };
        let size = Size::new(
            80.0 * cell.width as f32 + 12.0 + bar,
            24.0 * cell.height as f32 + 8.0,
        );
        let title = args
            .title
            .clone()
            .unwrap_or_else(|| texts().app_name.to_owned());
        let mut desc = WindowDesc::toplevel(&title, APP_ID, size);
        desc.min_size = Some(Size::new(
            20.0 * cell.width as f32 + 12.0 + bar,
            4.0 * cell.height as f32 + 8.0,
        ));
        let mut ids = None;
        let translucent = config.window.opacity < 1.0;
        let win = rt.open_window(desc, |app| {
            if translucent {
                make_translucent(app);
            }
            ids = Some(build(app));
        })?;
        let ids = ids.ok_or(wayland::Error::Frame)?;
        // The question concerns the prompt of shells; a window opened for
        // one program has none.
        let ask_prompt = config.shell.prompt.is_none() && args.command.is_empty();
        let komet = Rc::new_cyclic(|me| {
            RefCell::new(Komet {
                me: me.clone(),
                win,
                ids,
                tabs: Vec::new(),
                active: 0,
                next_id: 1,
                fonts,
                config,
                config_path,
                black: black_theme(&Store::from_base(&BaseDirs::from_process())),
                fixed_title: args.title.clone(),
                zoom: 0.0,
                window_active: false,
                fullscreen: false,
                blink_timer: false,
                title_timer: false,
                reload_timer: false,
                search_case: false,
                confirm: None,
                prompt_question: None,
                ask_prompt,
                shown: false,
                menu_link: None,
                settings: None,
            })
        });
        let weak = Rc::downgrade(&komet);
        rt.on_action(win, {
            let weak = weak.clone();
            move |rt, action| with(&weak, |k| k.action(rt, action))
        });
        rt.on_close(win, {
            let weak = weak.clone();
            move |rt| with(&weak, |k| k.request_close(rt, Closing::Window))
        });
        rt.on_state(win, {
            let weak = weak.clone();
            move |rt, state| with(&weak, |k| k.state_changed(rt, state))
        });
        {
            let mut k = komet.borrow_mut();
            k.watch_config(rt);
            k.follow_language(rt);
            let cwd = args.working_directory.clone();
            let command = if args.command.is_empty() {
                k.shell_command(cwd)
            } else {
                command_from(&args.command, cwd)
            };
            k.new_tab(rt, command);
        }
        Ok(komet)
    }

    fn watch_config(&mut self, rt: &mut Runtime) {
        let Some(path) = self.config_path.clone() else {
            return;
        };
        let watcher = match Watcher::new(&path) {
            Ok(w) => w,
            Err(e) => {
                tracing::warn!("settings are not reloaded live: {e}");
                return;
            }
        };
        let weak = self.me.clone();
        let added = rt.add_fd(watcher, move |rt, watcher| {
            if watcher.drain() {
                with(&weak, |k| k.schedule_reload(rt));
            }
        });
        if let Err(e) = added {
            tracing::warn!("settings are not reloaded live: {e}");
        }
    }

    /// Speak the language of the desktop settings as soon as it changes.
    /// Menus and dialogs ask for their texts when they open; only the
    /// search bar is there all the time.
    fn follow_language(&mut self, rt: &mut Runtime) {
        let store = Store::from_base(&BaseDirs::from_process());
        let watcher = match store.watch() {
            Ok(w) => w,
            Err(e) => {
                tracing::warn!("the language is not followed live: {e}");
                return;
            }
        };
        let weak = self.me.clone();
        let added = rt.add_fd(watcher, move |rt, w| {
            if w.dispatch().is_empty() {
                return;
            }
            let new_language = language::apply(&store);
            with(&weak, |k| {
                if new_language {
                    if let Some(app) = rt.ui(k.win) {
                        label_search(app, &k.ids);
                    }
                }
                let black = black_theme(&store);
                if black != k.black {
                    k.black = black;
                    k.refresh_views(rt, false);
                }
            });
        });
        if let Err(e) = added {
            tracing::warn!("the language is not followed live: {e}");
        }
    }

    /// Saving produces a burst of file events; read once it is quiet.
    fn schedule_reload(&mut self, rt: &mut Runtime) {
        if self.reload_timer {
            return;
        }
        let weak = self.me.clone();
        self.reload_timer = rt
            .add_timer(RELOAD_DELAY, move |rt| {
                with(&weak, |k| {
                    k.reload_timer = false;
                    k.reload(rt);
                });
                Repeat::Stop
            })
            .is_ok();
    }

    fn reload(&mut self, rt: &mut Runtime) {
        let Some(path) = &self.config_path else {
            return;
        };
        let (config, warnings) = Config::load(path);
        report(path, &warnings);
        self.apply_config(rt, config);
    }

    /// Makes a new configuration take effect in every tab.
    pub fn apply_config(&mut self, rt: &mut Runtime, config: Config) {
        if config == self.config {
            return;
        }
        let family_changed = config.font.family != self.config.font.family;
        let opacity_changed = (config.window.opacity < 1.0) != (self.config.window.opacity < 1.0);
        self.config = config;
        if family_changed {
            self.fonts.borrow_mut().set_family(&self.config.font.family);
        }
        self.refresh_views(rt, opacity_changed);
        self.ensure_blink(rt);
    }

    /// Gives every tab the colours and settings in effect.
    fn refresh_views(&self, rt: &mut Runtime, opacity_changed: bool) {
        let core = self.core();
        let settings = self.settings();
        let views: Vec<WidgetId> = self.tabs.iter().map(|t| t.view).collect();
        let win = self.win;
        if let Some(app) = rt.ui(win) {
            if opacity_changed {
                if settings.opacity < 255 {
                    make_translucent(app);
                } else {
                    let mut theme = app.theme().clone();
                    theme.palette.window = theme.palette.window.with_alpha(255);
                    app.set_theme(theme);
                }
            }
            for view in views {
                app.with_widget::<TermView, _>(view, |v, cx| v.apply(cx, &core, settings));
            }
        }
    }

    // ---- access to the widgets ----

    fn view<R>(
        &self,
        rt: &mut Runtime,
        index: usize,
        f: impl FnOnce(&mut TermView, &mut Cx<'_>) -> R,
    ) -> Option<R> {
        let id = self.tabs.get(index)?.view;
        rt.ui(self.win)?.with_widget::<TermView, _>(id, f)
    }

    fn active_view<R>(
        &self,
        rt: &mut Runtime,
        f: impl FnOnce(&mut TermView, &mut Cx<'_>) -> R,
    ) -> Option<R> {
        self.view(rt, self.active, f)
    }

    fn index_of(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    // ---- tabs ----

    /// Working directory for a new tab: where the shell of the current
    /// one says it is (OSC 7), otherwise where its process is.
    fn current_directory(&self, rt: &mut Runtime) -> Option<PathBuf> {
        self.active_view(rt, |v, _| {
            let reported = v
                .terminal()
                .working_directory()
                .map(PathBuf::from)
                .filter(|p| p.is_dir());
            reported.or_else(|| v.session().and_then(|s| procinfo::cwd(s.pty().pid())))
        })
        .flatten()
    }

    /// The user's shell with the prompt style of the settings.
    fn shell_command(&self, cwd: Option<PathBuf>) -> PtyCommand {
        let mut command = shellint::command(self.config.shell.style());
        command.cwd = cwd.filter(|p| p.is_dir());
        command
    }

    fn new_tab(&mut self, rt: &mut Runtime, command: PtyCommand) {
        let mut view = TermView::spawn(&command, self.core(), self.settings(), self.fonts.clone());
        let fds = view.session().map(|s| {
            (
                s.pty_fd().try_clone_to_owned(),
                s.child_fd().map(|fd| fd.try_clone_to_owned()),
            )
        });
        let id = self.next_id;
        self.next_id += 1;
        let zoom = self.zoom;
        let Some(app) = rt.ui(self.win) else {
            return;
        };
        if zoom != 0.0 {
            // The widget is not in a window yet; the zoom is applied
            // right after it is.
            view = view.with_zoom(zoom);
        }
        let view_id = app.add_child(self.ids.shell, view);
        let mut tab = Tab {
            id,
            view: view_id,
            pty: None,
            child: None,
            osc_title: String::new(),
            title: String::new(),
            write_timer: false,
            sync_timer: false,
        };
        if let Some((pty, child)) = fds {
            match pty {
                Ok(fd) => tab.pty = self.watch_pty(rt, id, fd),
                Err(e) => tracing::error!("cannot watch the pty: {e}"),
            }
            if let Some(Ok(fd)) = child {
                tab.child = self.watch_child(rt, id, fd);
            }
        }
        let index = (self.active + 1).min(self.tabs.len());
        self.tabs.insert(index, tab);
        self.refresh_title(rt, index);
        self.select(rt, index);
    }

    fn watch_pty(&mut self, rt: &mut Runtime, id: u64, fd: OwnedFd) -> Option<SourceId> {
        let weak = self.me.clone();
        rt.add_fd(fd, move |rt, _| with(&weak, |k| k.pty_ready(rt, id)))
            .map_err(|e| tracing::error!("cannot watch the pty: {e}"))
            .ok()
    }

    fn watch_child(&mut self, rt: &mut Runtime, id: u64, fd: OwnedFd) -> Option<SourceId> {
        let weak = self.me.clone();
        rt.add_fd(fd, move |rt, _| with(&weak, |k| k.child_ready(rt, id)))
            .map_err(|e| tracing::debug!("cannot watch the child: {e}"))
            .ok()
    }

    fn pty_ready(&mut self, rt: &mut Runtime, id: u64) {
        let Some(index) = self.index_of(id) else {
            return;
        };
        let open = self
            .view(rt, index, |v, cx| v.on_readable(cx))
            .unwrap_or(false);
        if !open {
            // A closed PTY stays readable forever; stop watching it.
            if let Some(source) = self.tabs[index].pty.take() {
                rt.remove_source(source);
            }
        }
        self.drain(rt, id);
    }

    fn child_ready(&mut self, rt: &mut Runtime, id: u64) {
        let Some(index) = self.index_of(id) else {
            return;
        };
        if let Some(source) = self.tabs[index].child.take() {
            rt.remove_source(source);
        }
        self.view(rt, index, |v, cx| v.on_child(cx));
        self.drain(rt, id);
    }

    /// Handles what a view reported.
    fn drain(&mut self, rt: &mut Runtime, id: u64) {
        let Some(index) = self.index_of(id) else {
            return;
        };
        let events = self
            .view(rt, index, |v, _| v.take_events())
            .unwrap_or_default();
        let mut activity = false;
        for event in events {
            let Some(index) = self.index_of(id) else {
                return;
            };
            match event {
                ViewEvent::Title(title) => {
                    self.tabs[index].osc_title = title;
                    self.refresh_title(rt, index);
                }
                ViewEvent::Bell => {
                    rt.ring(self.win);
                    let (bar, win, active) = (self.ids.tab_bar, self.win, self.window_active);
                    if let Some(app) = rt.ui(win) {
                        app.with_widget::<TabBar, _>(bar, |t, cx| t.set_bell(cx, index));
                    }
                    if !active {
                        rt.request_attention(win);
                    }
                }
                ViewEvent::Exited { keep } => {
                    if keep {
                        self.refresh_title(rt, index);
                    } else {
                        self.close_tab(rt, id);
                        return;
                    }
                }
                ViewEvent::OpenUrl(url) => open_link(rt, url),
                ViewEvent::WantsWrite => self.flush_later(rt, id),
                ViewEvent::Activity => activity = true,
            }
        }
        if activity {
            self.after_activity(rt, id);
        }
    }

    fn after_activity(&mut self, rt: &mut Runtime, id: u64) {
        let Some(index) = self.index_of(id) else {
            return;
        };
        // Synchronized output hides damage until it ends or times out.
        let deadline = self.view(rt, index, |v, _| v.sync_deadline()).flatten();
        if let (Some(deadline), false) = (deadline, self.tabs[index].sync_timer) {
            let weak = self.me.clone();
            let wait =
                deadline.saturating_duration_since(Instant::now()) + Duration::from_millis(1);
            self.tabs[index].sync_timer = rt
                .add_timer(wait, move |rt| {
                    with(&weak, |k| {
                        if let Some(i) = k.index_of(id) {
                            k.tabs[i].sync_timer = false;
                            k.view(rt, i, |v, cx| v.after_output(cx));
                            k.drain(rt, id);
                        }
                    });
                    Repeat::Stop
                })
                .is_ok();
        }
        if self.tabs[index].osc_title.is_empty() && !self.title_timer {
            let weak = self.me.clone();
            self.title_timer = rt
                .add_timer(TITLE_DELAY, move |rt| {
                    with(&weak, |k| {
                        k.title_timer = false;
                        for i in 0..k.tabs.len() {
                            if k.tabs[i].osc_title.is_empty() {
                                k.refresh_title(rt, i);
                            }
                        }
                    });
                    Repeat::Stop
                })
                .is_ok();
        }
        if index == self.active {
            self.ensure_blink(rt);
        }
    }

    fn flush_later(&mut self, rt: &mut Runtime, id: u64) {
        let Some(index) = self.index_of(id) else {
            return;
        };
        if self.tabs[index].write_timer {
            return;
        }
        let weak = self.me.clone();
        self.tabs[index].write_timer = rt
            .add_timer(WRITE_RETRY, move |rt| {
                let mut again = false;
                with(&weak, |k| {
                    if let Some(i) = k.index_of(id) {
                        again = k.view(rt, i, |v, _| v.on_writable()).unwrap_or(false);
                        k.tabs[i].write_timer = again;
                    }
                });
                if again {
                    Repeat::After(WRITE_RETRY)
                } else {
                    Repeat::Stop
                }
            })
            .is_ok();
    }

    /// Title of a tab: the fixed one, else what the program set, else the
    /// running program, else the name of the terminal.
    fn refresh_title(&mut self, rt: &mut Runtime, index: usize) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        let title = if let Some(fixed) = &self.fixed_title {
            fixed.clone()
        } else if !tab.osc_title.trim().is_empty() {
            tab.osc_title.clone()
        } else {
            self.view(rt, index, |v, _| {
                v.session()
                    .and_then(|s| procinfo::foreground(s.pty_fd()).and_then(procinfo::name))
            })
            .flatten()
            .unwrap_or_else(|| texts().app_name.to_owned())
        };
        if self.tabs[index].title == title {
            return;
        }
        self.tabs[index].title = title.clone();
        let (bar, win) = (self.ids.tab_bar, self.win);
        if let Some(app) = rt.ui(win) {
            app.with_widget::<TabBar, _>(bar, |t, cx| t.set_title(cx, index, &title));
        }
        if index == self.active {
            rt.set_title(win, &self.title_for_window(index));
        }
    }

    fn title_for_window(&self, index: usize) -> String {
        let Some(tab) = self.tabs.get(index) else {
            return texts().app_name.to_owned();
        };
        let wanted = self.fixed_title.is_some() || !tab.osc_title.trim().is_empty();
        window_title(&tab.title, wanted)
    }

    /// Brings tab bar and shell in line with `self.tabs`.
    fn sync_tabs(&mut self, rt: &mut Runtime) {
        let titles: Vec<String> = self.tabs.iter().map(|t| t.title.clone()).collect();
        let active = self.active;
        let view = self.tabs.get(active).map(|t| t.view);
        let many = self.tabs.len() > 1;
        let (shell, bar, win) = (self.ids.shell, self.ids.tab_bar, self.win);
        let Some(app) = rt.ui(win) else {
            return;
        };
        app.with_widget::<TabBar, _>(bar, |t, cx| t.set_tabs(cx, &titles, active));
        app.with_widget::<Shell, _>(shell, |s, cx| {
            s.show_tabs(cx, many);
            s.set_active(cx, view);
        });
        if active < titles.len() {
            rt.set_title(win, &self.title_for_window(active));
        }
    }

    fn select(&mut self, rt: &mut Runtime, index: usize) {
        if self.tabs.is_empty() {
            return;
        }
        let index = index.min(self.tabs.len() - 1);
        let previous = self.active;
        self.active = index;
        if previous != index {
            self.view(rt, previous, |v, cx| v.set_focused(cx, false));
        }
        self.sync_tabs(rt);
        self.focus_terminal(rt);
        self.search_again(rt);
    }

    /// Gives the keyboard to the selected terminal.
    fn focus_terminal(&mut self, rt: &mut Runtime) {
        let Some(view) = self.tabs.get(self.active).map(|t| t.view) else {
            return;
        };
        let active = self.window_active;
        if let Some(app) = rt.ui(self.win) {
            app.set_focus(Some(view));
            app.with_widget::<TermView, _>(view, |v, cx| v.set_focused(cx, active));
        }
        self.ensure_blink(rt);
    }

    fn move_tab(&mut self, rt: &mut Runtime, from: usize, to: usize) {
        if from >= self.tabs.len() || to >= self.tabs.len() || from == to {
            return;
        }
        let active_id = self.tabs[self.active].id;
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = self.index_of(active_id).unwrap_or(0);
        self.sync_tabs(rt);
    }

    fn close_tab(&mut self, rt: &mut Runtime, id: u64) {
        let Some(index) = self.index_of(id) else {
            return;
        };
        let tab = self.tabs.remove(index);
        for source in [tab.pty, tab.child].into_iter().flatten() {
            rt.remove_source(source);
        }
        if let Some(app) = rt.ui(self.win) {
            // Dropping the widget hangs up the terminal: the programs in
            // it get SIGHUP.
            app.remove(tab.view);
        }
        if self.tabs.is_empty() {
            rt.close_window(self.win);
            rt.quit();
            return;
        }
        if index < self.active || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        self.select(rt, self.active);
    }

    /// Programs that would be killed by closing `what`.
    fn running(&self, rt: &mut Runtime, what: Closing) -> Vec<String> {
        let indices: Vec<usize> = match what {
            Closing::Tab(id) => self.index_of(id).into_iter().collect(),
            Closing::Window => (0..self.tabs.len()).collect(),
        };
        indices
            .into_iter()
            .filter_map(|i| {
                self.view(rt, i, |v, _| {
                    let s = v.session().filter(|_| !v.exited())?;
                    procinfo::running_program(s.pty_fd(), s.pty().pid())
                })
                .flatten()
            })
            .collect()
    }

    fn request_close(&mut self, rt: &mut Runtime, what: Closing) {
        if self.confirm.is_some() {
            return;
        }
        let running = self.running(rt, what);
        if running.is_empty() {
            self.close_now(rt, what);
            return;
        }
        let t = texts();
        let text = match what {
            Closing::Tab(_) => fill(t.close_tab_text, &running[0]),
            Closing::Window => fill(t.close_window_text, &running.join(", ")),
        };
        let dialog = MessageDialog::new(MessageKind::Question, t.close_title, &text)
            .buttons(&[t.close_confirm, t.close_cancel])
            .default_button(1)
            .cancel_button(1);
        if let Some(app) = rt.ui(self.win) {
            let popup = app.open_popup(dialog, Placement::Center);
            app.set_focus(Some(popup));
            self.confirm = Some((popup, what));
        }
    }

    fn close_now(&mut self, rt: &mut Runtime, what: Closing) {
        match what {
            Closing::Tab(id) => self.close_tab(rt, id),
            Closing::Window => {
                let ids: Vec<u64> = self.tabs.iter().map(|t| t.id).collect();
                for id in ids {
                    self.close_tab(rt, id);
                }
            }
        }
    }

    // ---- blinking ----

    /// Runs the blink timer exactly while something blinks: the window
    /// has the focus and the cursor (or text) of the selected tab blinks.
    fn ensure_blink(&mut self, rt: &mut Runtime) {
        if self.blink_timer || !self.window_active {
            return;
        }
        let now = Instant::now();
        let Some(next) = self.active_view(rt, |v, _| v.next_blink(now)).flatten() else {
            return;
        };
        let weak = self.me.clone();
        self.blink_timer = rt
            .add_timer(next.saturating_duration_since(now), move |rt| {
                let mut repeat = Repeat::Stop;
                with(&weak, |k| {
                    let now = Instant::now();
                    let next = k
                        .active_view(rt, |v, cx| {
                            v.blink_tick(cx);
                            v.next_blink(now)
                        })
                        .flatten()
                        .filter(|_| k.window_active);
                    match next {
                        Some(t) => {
                            let wait = t.saturating_duration_since(now);
                            repeat = Repeat::After(wait.max(Duration::from_millis(1)));
                        }
                        None => k.blink_timer = false,
                    }
                });
                repeat
            })
            .is_ok();
    }

    fn state_changed(&mut self, rt: &mut Runtime, state: WindowState) {
        self.fullscreen = state.fullscreen;
        if !self.shown {
            self.shown = true;
            self.log_start(rt);
        }
        if self.ask_prompt {
            self.ask_prompt = false;
            self.ask_prompt_style(rt);
        }
        if state.active != self.window_active {
            self.window_active = state.active;
            let active = state.active;
            self.active_view(rt, |v, cx| v.set_focused(cx, active));
            if let Some(id) = self.tabs.get(self.active).map(|t| t.id) {
                self.drain(rt, id);
            }
            self.ensure_blink(rt);
        }
    }

    /// Logs how long the first frame took (`RUST_LOG=komet=info`), for
    /// start-up measurements. The frame is on its way when the window is
    /// configured, so the value is read a moment later.
    fn log_start(&mut self, rt: &mut Runtime) {
        if !tracing::enabled!(tracing::Level::INFO) {
            return;
        }
        let win = self.win;
        let _ = rt.add_timer(Duration::from_millis(500), move |rt| {
            if let Some(first) = rt.stats(win).and_then(|s| s.first_commit) {
                tracing::info!(first_frame_ms = first.as_secs_f64() * 1000.0, "started");
            }
            Repeat::Stop
        });
    }

    // ---- first start ----

    /// Asks once which prompt the shells should show.
    fn ask_prompt_style(&mut self, rt: &mut Runtime) {
        let t = texts();
        let dialog = MessageDialog::new(MessageKind::Question, t.prompt_title, t.prompt_text)
            .buttons(&[t.prompt_pinkstar, t.prompt_classic])
            .default_button(0);
        if let Some(app) = rt.ui(self.win) {
            let popup = app.open_popup(dialog, Placement::Center);
            app.set_focus(Some(popup));
            self.prompt_question = Some(popup);
        }
    }

    /// Stores the answer. A closed question counts as the default, so it
    /// is asked only once.
    fn prompt_chosen(&mut self, rt: &mut Runtime, style: PromptStyle) {
        if let Some(popup) = self.prompt_question.take() {
            if let Some(app) = rt.ui(self.win) {
                app.close_popup(popup);
            }
        }
        let previous = self.config.shell.style();
        self.config.shell.prompt = Some(style);
        if let Some(path) = &self.config_path {
            if let Err(e) = config::save(path, &self.config) {
                tracing::warn!("prompt style not saved: {e}");
            }
        }
        // The shell that is already waiting was started with the default
        // style; a fresh one replaces it when the answer differs.
        if style != previous && self.tabs.len() == 1 {
            let old = self.tabs[0].id;
            let untouched = self.running(rt, Closing::Tab(old)).is_empty();
            if untouched {
                let cwd = self.current_directory(rt);
                let command = self.shell_command(cwd);
                self.new_tab(rt, command);
                self.close_tab(rt, old);
            }
        }
        self.focus_terminal(rt);
    }

    // ---- actions ----

    fn action(&mut self, rt: &mut Runtime, action: Action) {
        let source = action.source;
        if let Some((popup, what)) = self.confirm {
            if source == popup {
                match action.kind {
                    ActionKind::Activated(0) => {
                        self.end_confirm(rt);
                        self.close_now(rt, what);
                    }
                    // A click next to the question closes it without an
                    // answer, which means no.
                    ActionKind::Activated(_) | ActionKind::Cancelled | ActionKind::PopupClosed => {
                        self.end_confirm(rt)
                    }
                    _ => {}
                }
                return;
            }
        }
        if self.prompt_question == Some(source) {
            match action.kind {
                ActionKind::Activated(i) => {
                    let style = PromptStyle::ALL.get(i).copied().unwrap_or_default();
                    self.prompt_chosen(rt, style);
                }
                ActionKind::Cancelled | ActionKind::PopupClosed => {
                    self.prompt_chosen(rt, PromptStyle::default());
                }
                _ => {}
            }
            return;
        }
        match action.kind {
            ActionKind::Menu(id) => self.menu_command(rt, source, &id),
            ActionKind::ContextMenu { pos, .. } => self.context_menu(rt, pos),
            ActionKind::TextChanged(_) if source == self.ids.field => self.search_again(rt),
            ActionKind::Submitted(_) if source == self.ids.field => self.search_step(rt, true),
            ActionKind::Clicked if source == self.ids.previous => self.search_step(rt, true),
            ActionKind::Clicked if source == self.ids.next => self.search_step(rt, false),
            ActionKind::Clicked if source == self.ids.close => self.close_search(rt),
            ActionKind::Toggled(on) if source == self.ids.case => {
                self.search_case = on;
                self.search_again(rt);
            }
            _ => {}
        }
    }

    fn end_confirm(&mut self, rt: &mut Runtime) {
        if let Some((popup, _)) = self.confirm.take() {
            if let Some(app) = rt.ui(self.win) {
                app.close_popup(popup);
            }
            self.focus_terminal(rt);
        }
    }

    fn menu_command(&mut self, rt: &mut Runtime, source: WidgetId, id: &str) {
        if id == EVENT_ACTION {
            if let Some(tab) = self.tabs.iter().find(|t| t.view == source).map(|t| t.id) {
                self.drain(rt, tab);
            }
            return;
        }
        if let Some(points) = id.strip_prefix(ZOOM_ACTION) {
            if let Ok(points) = points.parse::<f32>() {
                self.zoom_by(rt, Some(points));
            }
            return;
        }
        if id == SEARCH_CLOSE {
            self.close_search(rt);
            return;
        }
        if let Some(tab) = TabCommand::parse(id) {
            match tab {
                TabCommand::Select(i) => self.select(rt, i),
                TabCommand::Close(i) => {
                    if let Some(id) = self.tabs.get(i).map(|t| t.id) {
                        self.request_close(rt, Closing::Tab(id));
                    }
                }
                TabCommand::Move { from, to } => self.move_tab(rt, from, to),
                TabCommand::New => self.command(rt, Command::NewTab),
            }
            return;
        }
        if let Some(command) = Command::from_id(id) {
            self.command(rt, command);
        }
    }

    pub fn command(&mut self, rt: &mut Runtime, command: Command) {
        let count = self.tabs.len();
        match command {
            Command::Copy => {
                self.active_view(rt, |v, cx| v.copy(cx));
            }
            Command::Paste => {
                self.active_view(rt, |v, cx| v.paste(cx, false));
            }
            Command::PastePrimary => {
                self.active_view(rt, |v, cx| v.paste(cx, true));
            }
            Command::SelectAll => {
                self.active_view(rt, |v, cx| v.select_all(cx));
            }
            Command::Find => self.open_search(rt),
            Command::NewTab => {
                let cwd = self.current_directory(rt);
                let command = self.shell_command(cwd);
                self.new_tab(rt, command);
            }
            Command::CloseTab => {
                if let Some(id) = self.tabs.get(self.active).map(|t| t.id) {
                    self.request_close(rt, Closing::Tab(id));
                }
            }
            Command::NextTab => self.select(rt, (self.active + 1) % count.max(1)),
            Command::PreviousTab => {
                self.select(rt, (self.active + count.max(1) - 1) % count.max(1))
            }
            Command::MoveTabLeft if self.active > 0 => {
                self.move_tab(rt, self.active, self.active - 1);
            }
            Command::MoveTabRight if self.active + 1 < count => {
                self.move_tab(rt, self.active, self.active + 1);
            }
            Command::MoveTabLeft | Command::MoveTabRight => {}
            // Keys move to whole points, so a wheel zoom in between does
            // not leave odd sizes behind.
            Command::ZoomIn => self.zoom_keys(rt, true),
            Command::ZoomOut => self.zoom_keys(rt, false),
            Command::ZoomReset => self.zoom_by(rt, None),
            Command::Fullscreen => rt.set_fullscreen(self.win, !self.fullscreen),
            Command::PageUp => {
                self.active_view(rt, |v, cx| v.scroll_pages(cx, 1));
            }
            Command::PageDown => {
                self.active_view(rt, |v, cx| v.scroll_pages(cx, -1));
            }
            Command::ScrollTop => {
                self.active_view(rt, |v, cx| v.scroll_to_end(cx, true));
            }
            Command::ScrollBottom => {
                self.active_view(rt, |v, cx| v.scroll_to_end(cx, false));
            }
            Command::OpenLink => {
                if let Some(url) = self.menu_link.clone() {
                    open_link(rt, url);
                }
            }
            Command::CopyLink => {
                if let Some(url) = self.menu_link.clone() {
                    self.active_view(rt, |_, cx| cx.set_clipboard(url));
                }
            }
            Command::Settings => self.open_settings(rt),
        }
        if let Some(id) = self.tabs.get(self.active).map(|t| t.id) {
            self.drain(rt, id);
        }
    }

    fn zoom_keys(&mut self, rt: &mut Runtime, larger: bool) {
        let size = self
            .active_view(rt, |v, _| v.font_size())
            .unwrap_or(self.config.font.size);
        let target = if larger {
            (size / ZOOM_STEP).floor() * ZOOM_STEP + ZOOM_STEP
        } else {
            (size / ZOOM_STEP).ceil() * ZOOM_STEP - ZOOM_STEP
        };
        self.zoom_by(rt, Some(target - size));
    }

    fn zoom_by(&mut self, rt: &mut Runtime, step: Option<f32>) {
        let base = self.config.font.size;
        let size = self
            .active_view(rt, |v, cx| {
                v.zoom(cx, step);
                v.font_size()
            })
            .unwrap_or(base);
        self.zoom = size - base;
        // All tabs of a window share one size.
        for i in 0..self.tabs.len() {
            if i != self.active {
                self.view(rt, i, |v, cx| v.set_font_size(cx, size));
            }
        }
    }

    fn context_menu(&mut self, rt: &mut Runtime, pos: Point) {
        let t = texts();
        let state = self.active_view(rt, |v, _| {
            (v.has_selection(), v.hovered_link().map(str::to_owned))
        });
        let (selection, link) = state.unwrap_or((false, None));
        let key = |c: &str| format!("{}{c}", t.key_ctrl_shift);
        let mut items = vec![
            MenuItem::action(t.menu_copy, Command::Copy.id())
                .shortcut(&key("C"))
                .enabled(selection),
            MenuItem::action(t.menu_paste, Command::Paste.id()).shortcut(&key("V")),
            MenuItem::action(t.menu_select_all, Command::SelectAll.id()).shortcut(&key("A")),
        ];
        if link.is_some() {
            items.push(MenuItem::separator());
            items.push(MenuItem::action(t.menu_open_link, Command::OpenLink.id()));
            items.push(MenuItem::action(t.menu_copy_link, Command::CopyLink.id()));
        }
        items.extend([
            MenuItem::separator(),
            MenuItem::action(t.menu_find, Command::Find.id()).shortcut(&key("F")),
            MenuItem::separator(),
            MenuItem::action(t.menu_new_tab, Command::NewTab.id()).shortcut(&key("T")),
            MenuItem::action(t.menu_close_tab, Command::CloseTab.id()).shortcut(&key("W")),
            MenuItem::separator(),
            MenuItem::action(t.menu_settings, Command::Settings.id()),
        ]);
        self.menu_link = link;
        if let Some(app) = rt.ui(self.win) {
            app.open_popup(Menu::new(items), Placement::At(pos));
        }
    }

    // ---- search ----

    fn open_search(&mut self, rt: &mut Runtime) {
        let (shell, field, win) = (self.ids.shell, self.ids.field, self.win);
        if let Some(app) = rt.ui(win) {
            app.with_widget::<Shell, _>(shell, |s, cx| s.show_search(cx, true));
            app.set_focus(Some(field));
            app.with_widget::<TextField, _>(field, |f, cx| f.select_all(cx));
        }
        self.active_view(rt, |v, cx| v.set_focused(cx, false));
        self.search_again(rt);
    }

    fn close_search(&mut self, rt: &mut Runtime) {
        let shell = self.ids.shell;
        if let Some(app) = rt.ui(self.win) {
            app.with_widget::<Shell, _>(shell, |s, cx| s.show_search(cx, false));
        }
        self.active_view(rt, |v, cx| v.clear_search(cx));
        self.focus_terminal(rt);
    }

    fn search_shown(&self, rt: &mut Runtime) -> bool {
        let shell = self.ids.shell;
        rt.ui(self.win)
            .and_then(|app| app.widget::<Shell>(shell).map(Shell::search_shown))
            .unwrap_or(false)
    }

    fn search_text(&self, rt: &mut Runtime) -> String {
        let field = self.ids.field;
        rt.ui(self.win)
            .and_then(|app| app.widget::<TextField>(field).map(|f| f.text().to_owned()))
            .unwrap_or_default()
    }

    fn set_status(&self, rt: &mut Runtime, found: bool, text: &str) {
        let status = self.ids.status;
        let message = if found || text.is_empty() {
            ""
        } else {
            texts().search_none
        };
        if let Some(app) = rt.ui(self.win) {
            app.with_widget::<Label, _>(status, |l, cx| l.set_text(cx, message));
        }
    }

    /// Searches from the newest line again (the text or the tab changed).
    fn search_again(&mut self, rt: &mut Runtime) {
        if !self.search_shown(rt) {
            return;
        }
        let text = self.search_text(rt);
        let case = self.search_case;
        let found = self
            .active_view(rt, |v, cx| v.find_fresh(cx, &text, case))
            .unwrap_or(false);
        self.set_status(rt, found, &text);
    }

    fn search_step(&mut self, rt: &mut Runtime, backwards: bool) {
        let text = self.search_text(rt);
        if text.is_empty() {
            return;
        }
        let case = self.search_case;
        let found = self
            .active_view(rt, |v, cx| v.find(cx, &text, backwards, case))
            .unwrap_or(false);
        self.set_status(rt, found, &text);
    }

    // ---- fonts and settings ----

    /// Preloads the fonts of the system on another thread, so the first
    /// emoji or CJK character does not stall the window.
    pub fn preload_fonts(&mut self, rt: &mut Runtime) {
        if self.fonts.borrow().system_loaded() {
            return;
        }
        // The window state is not `Send`, so the result comes back
        // through a channel of the loop instead of a posted closure.
        let weak = self.me.clone();
        let sender = rt.channel(move |rt, fonts: SystemFonts| {
            with(&weak, |k| {
                k.fonts.borrow_mut().adopt_system(fonts);
                for i in 0..k.tabs.len() {
                    k.view(rt, i, |v, cx| v.fonts_changed(cx));
                }
            });
        });
        let started = sender.map_err(|e| e.to_string()).and_then(|sender| {
            std::thread::Builder::new()
                .name("komet-fonts".into())
                .spawn(move || {
                    sender.send(SystemFonts::load());
                })
                .map_err(|e| e.to_string())
        });
        if let Err(e) = started {
            tracing::debug!("fonts are loaded on demand: {e}");
        }
    }

    fn open_settings(&mut self, rt: &mut Runtime) {
        if let Some(dialog) = &self.settings {
            if rt.windows().contains(&dialog.window()) {
                rt.request_attention(dialog.window());
                return;
            }
        }
        let weak = self.me.clone();
        let path = self.config_path.clone();
        self.settings = SettingsDialog::open(rt, &self.config, path, move |rt, config| {
            with(&weak, |k| k.apply_config(rt, config));
        });
    }
}

/// Builds the widget tree of the window.
fn build(app: &mut App) -> Ids {
    let shell = app.add(Shell::new());
    let tab_bar = app.add_child(shell, TabBar::new());
    let search_bar = app.add_child(
        shell,
        Flex::row()
            .spacing(4.0)
            .padding(Insets::all(4.0))
            .surface(Surface::Chrome),
    );
    let field = app.add_child(search_bar, TextField::new(""));
    app.update_props(field, |p| p.flex = 1.0);
    let status = app.add_child(search_bar, Label::new("").style(LabelStyle::Dim));
    let mut tool =
        |icon: &str, kind: ButtonKind| app.add_child(search_bar, Button::tool(icon).kind(kind));
    let previous = tool("go-up", ButtonKind::Tool);
    let next = tool("go-down", ButtonKind::Tool);
    let case = tool("format-text-bold", ButtonKind::ToolToggle);
    let close = tool("window-close", ButtonKind::Tool);
    app.with_widget::<Shell, _>(shell, |s, _| s.set_bars(tab_bar, search_bar));
    app.set_root(shell);
    let ids = Ids {
        shell,
        tab_bar,
        field,
        previous,
        next,
        case,
        close,
        status,
    };
    label_search(app, &ids);
    ids
}

/// Put the texts of the current language on the search bar.
fn label_search(app: &mut App, ids: &Ids) {
    let t = texts();
    app.with_widget::<TextField, _>(ids.field, |f, cx| {
        f.set_placeholder(cx, t.search_placeholder);
    });
    for (id, tip) in [
        (ids.previous, t.search_previous),
        (ids.next, t.search_next),
        (ids.case, t.search_case),
        (ids.close, t.search_close),
    ] {
        app.update_props(id, |p: &mut Props| p.tooltip = Some(tip.to_owned()));
    }
}

/// Whether a program is a shell waiting for commands; its name says
/// nothing in a window title.
fn is_shell(program: &str) -> bool {
    matches!(
        program.trim_start_matches('-'),
        "bash" | "zsh" | "sh" | "dash" | "fish" | "ksh" | "mksh" | "ash" | "nu"
    )
}

/// The title of the window for a tab: what the user or the program asked
/// for as it is, the name of the terminal for a shell, and both names for
/// any other program.
fn window_title(tab: &str, wanted: bool) -> String {
    let app = texts().app_name;
    if wanted {
        tab.to_owned()
    } else if tab.is_empty() || tab == app || is_shell(tab) {
        app.to_owned()
    } else {
        format!("{tab} – {app}")
    }
}

/// Lets the desktop show through the terminal's background: the kit
/// clears the window to its theme's window colour, so that colour has to
/// be transparent. Bars and popups paint their own opaque surfaces.
fn make_translucent(app: &mut App) {
    let mut theme = app.theme().clone();
    theme.palette.window = theme.palette.window.with_alpha(0);
    app.set_theme(theme);
}

/// The command of a tab: the given program or the login shell.
pub fn command_from(command: &[OsString], cwd: Option<PathBuf>) -> PtyCommand {
    let mut cmd = match command.split_first() {
        Some((program, args)) => PtyCommand {
            program: Some(PathBuf::from(program)),
            args: args.to_vec(),
            ..PtyCommand::default()
        },
        None => PtyCommand::login_shell(),
    };
    cmd.cwd = cwd.filter(|p| p.is_dir());
    cmd
}

fn open_link(rt: &mut Runtime, url: String) {
    let spawned = rt.spawn(
        move || crate::open::open_url(&url),
        |_, result| {
            if let Err(e) = result {
                tracing::warn!("link not opened: {e}");
            }
        },
    );
    if let Err(e) = spawned {
        tracing::warn!("link not opened: {e}");
    }
}

/// Logs the warnings of a settings file.
pub fn report(path: &std::path::Path, warnings: &[String]) {
    for w in warnings {
        tracing::warn!(
            "{}",
            fill(&fill(texts().config_broken, &path.display().to_string()), w)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_for_tabs() {
        let shell = command_from(&[], Some(PathBuf::from("/")));
        assert!(shell.program.is_none());
        assert_eq!(shell.cwd, Some(PathBuf::from("/")));
        let args = [
            OsString::from("vim"),
            OsString::from("-R"),
            OsString::from("a b"),
        ];
        let cmd = command_from(&args, Some(PathBuf::from("/gibt/es/nicht")));
        assert_eq!(cmd.program, Some(PathBuf::from("vim")));
        assert_eq!(cmd.args, [OsString::from("-R"), OsString::from("a b")]);
        assert_eq!(cmd.cwd, None, "a missing directory is not passed on");
    }
}
