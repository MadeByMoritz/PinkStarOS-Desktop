// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The one window: search and categories on the left, the page of the
//! chosen category on the right, a status line below it.
//!
//! The window owns the [`Backend`] and the current [`Page`]. Everything
//! that happens (a widget action, a system event, a finished job, a change
//! of the settings files, the tick of a clock) is handed to the page and
//! leaves [`Effects`] behind, which the window carries out in one place.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{mpsc, Arc};
use std::time::Duration;

use orbit_i18n::tr;
use orbit_kit::event::{Keysym, Modifiers};
use orbit_kit::geom::{Insets, Size};
use orbit_kit::layout::{CrossAlign, Flex, Surface};
use orbit_kit::wayland::{self, Repeat, Runtime, SourceId, Window, WindowDesc};
use orbit_kit::widget::FocusReason;
use orbit_kit::widgets::{Button, Label, LabelStyle, ScrollArea, Separator, Shortcuts, TextField};
use orbit_kit::{Action, ActionKind, App, WidgetId};
use orbit_settings::{DesktopSettings, InputSettings, Store};
use orbit_system::EventReceiver;

use crate::args::Options;
use crate::backend::{Backend, Done, Job, Later};
use crate::catalog::{self, Category, Hit};
use crate::ui::form::Builder;
use crate::ui::pages::{self, to_pixmap, Ctx, Effects, Page, Pictures};
use crate::ui::widgets::frame::{Either, Frame, SIDEBAR_WIDTH};
use crate::ui::widgets::row::FormRow;
use crate::ui::widgets::scroll::PageScroll;
use crate::ui::widgets::sidebar::{Item, Sidebar};

/// The application ID; the desktop file carries the same name.
pub const APP_ID: &str = "pinkstaros-settings";

const SIZE: Size = Size::new(920.0, 640.0);
const MIN_SIZE: Size = Size::new(360.0, 260.0);
/// How long a note stays in the status line.
const NOTE_TIME: Duration = Duration::from_secs(8);
/// Rounds of effects handled for one happening; a page that keeps asking
/// for refreshes must not spin the loop.
const MAX_ROUNDS: usize = 4;

const CMD_SEARCH: &str = "search";
const CMD_QUIT: &str = "quit";
const CMD_CLOSE: &str = "close-search";

#[derive(Debug, Clone, Copy)]
struct Ids {
    frame: WidgetId,
    /// Stands for the search field in a narrow window.
    finder: WidgetId,
    /// Holds the search field, which is replaced when the language
    /// changes: its hint is fixed when it is built.
    search_slot: WidgetId,
    search: WidgetId,
    sidebar: WidgetId,
    heading: WidgetId,
    description: WidgetId,
    scroll: WidgetId,
    status: WidgetId,
}

struct Shell {
    window: Window,
    ids: Ids,
    backend: Backend,
    pictures: Pictures,
    category: Category,
    page: Box<dyn Page>,
    /// The page column inside the scroll area.
    content: Option<WidgetId>,
    /// Rows of the current page by catalog key.
    marks: Vec<(&'static str, WidgetId)>,
    /// The setting somebody came for. A page that is built again because
    /// the system answered shows it again.
    sought: Option<&'static str>,
    /// What the sidebar lists.
    hits: Vec<Hit>,
    query: String,
    jobs: Option<mpsc::Sender<Job>>,
    tick: Option<SourceId>,
    in_tick: bool,
    note: Option<SourceId>,
    /// The language forced on the command line; a choice made in the
    /// window replaces it.
    language: Option<orbit_i18n::Language>,
    /// The language setting last seen in `desktop.toml`.
    stored_language: orbit_settings::Language,
}

type Shared = Rc<RefCell<Shell>>;

fn items(hits: &[Hit]) -> Vec<Item> {
    hits.iter()
        .map(|h| match h {
            Hit::Category(c) => Item {
                icon: c.icon().to_owned(),
                label: c.title().to_owned(),
                detail: None,
            },
            Hit::Setting(s) => Item {
                icon: s.category.icon().to_owned(),
                label: tr(s.label).to_owned(),
                detail: Some(s.category.title().to_owned()),
            },
        })
        .collect()
}

/// The sidebar row that stands for `category`.
fn row_of(hits: &[Hit], category: Category) -> Option<usize> {
    hits.iter().position(|h| *h == Hit::Category(category))
}

fn window_title(category: Category) -> String {
    format!("{} – {}", category.title(), tr("Einstellungen"))
}

impl Shell {
    /// Applies language and theme of `desktop.toml`. Returns whether the
    /// language changed, which asks for new texts everywhere.
    fn apply_desktop(&mut self, rt: &mut Runtime) -> bool {
        let desktop = self.backend.files.load::<DesktopSettings>();
        if desktop.locale.language != self.stored_language {
            self.stored_language = desktop.locale.language;
            self.language = None;
        }
        let language = self
            .language
            .unwrap_or_else(|| orbit_i18n::resolve_from_env(desktop.locale.language.as_str()));
        let changed = language != orbit_i18n::language();
        orbit_i18n::set_language(language);
        if changed {
            self.backend.language_changed();
        }
        let theme = look(&desktop, &self.backend);
        if *rt.theme() != theme {
            rt.set_theme(theme);
        }
        changed
    }

    /// Fills sidebar, heading and search hint in the current language.
    fn show_chrome(&mut self, rt: &mut Runtime) {
        self.hits = catalog::search(&self.query);
        let list = items(&self.hits);
        let selected = row_of(&self.hits, self.category);
        let (ids, category) = (self.ids, self.category);
        rt.set_title(self.window, &window_title(category));
        let Some(app) = rt.ui(self.window) else {
            return;
        };
        app.remove(ids.search);
        self.ids.search = app.add_child(ids.search_slot, search_field(&self.query));
        app.update_props(ids.finder, |p| p.tooltip = Some(tr("Suchen").into()));
        app.with_widget::<Sidebar, _>(ids.sidebar, |w, cx| {
            w.set_placeholder(cx, tr("Keine Treffer"));
            w.set_items(cx, list, selected);
        });
        pages::set_text(app, ids.heading, category.title());
        pages::set_text(app, ids.description, category.description());
    }

    fn build_page(&mut self, rt: &mut Runtime) -> Effects {
        let Some(app) = rt.ui(self.window) else {
            return Effects::default();
        };
        if let Some(old) = self.content.take() {
            app.remove(old);
        }
        let mut b = Builder::new(app);
        let content = b.page(self.ids.scroll);
        let mut cx = Ctx::new(&mut self.backend, &mut self.pictures);
        self.page.build(&mut b, content, &mut cx);
        self.marks = b.marks;
        self.content = Some(content);
        cx.out
    }

    /// Runs `f` with the page and returns what it asks for.
    fn with_page(
        &mut self,
        rt: &mut Runtime,
        f: impl FnOnce(&mut dyn Page, &mut App, &mut Ctx<'_>),
    ) -> Effects {
        let Some(app) = rt.ui(self.window) else {
            return Effects::default();
        };
        let mut cx = Ctx::new(&mut self.backend, &mut self.pictures);
        f(self.page.as_mut(), app, &mut cx);
        cx.out
    }

    fn show_note(&mut self, rt: &mut Runtime, me: &Shared, text: &str) {
        if let Some(app) = rt.ui(self.window) {
            pages::set_text(app, self.ids.status, text);
        }
        if let Some(old) = self.note.take() {
            rt.remove_source(old);
        }
        if text.is_empty() {
            return;
        }
        let me = Rc::clone(me);
        self.note = rt
            .add_timer(NOTE_TIME, move |rt| {
                // Taken out first: the timer is over once this returns.
                let Ok(mut shell) = me.try_borrow_mut() else {
                    return Repeat::After(Duration::from_millis(50));
                };
                shell.note = None;
                if let Some(app) = rt.ui(shell.window) {
                    pages::set_text(app, shell.ids.status, "");
                }
                Repeat::Stop
            })
            .ok();
    }

    /// Carries out what a page asked for, including what the follow-ups
    /// ask for in turn.
    fn settle(&mut self, rt: &mut Runtime, me: &Shared, mut fx: Effects) {
        for _ in 0..MAX_ROUNDS {
            for job in std::mem::take(&mut fx.jobs) {
                if let Some(tx) = &self.jobs {
                    if tx.send(job).is_err() {
                        self.jobs = None;
                    }
                }
            }
            if let Some(text) = fx.message.take() {
                self.show_note(rt, me, &text);
            }
            let mut relabel = false;
            if std::mem::take(&mut fx.theme) {
                relabel = self.apply_desktop(rt);
            }
            let next = if relabel {
                self.show_chrome(rt);
                self.build_page(rt)
            } else if std::mem::take(&mut fx.rebuild) {
                let next = self.build_page(rt);
                if let Some(key) = self.sought {
                    self.show_setting(rt, key);
                }
                next
            } else if std::mem::take(&mut fx.refresh) {
                self.with_page(rt, |p, app, cx| p.refresh(app, cx))
            } else {
                break;
            };
            fx = next;
        }
        self.sync_tick(rt, me);
    }

    fn wants_tick(&self, rt: &Runtime) -> bool {
        let visible = rt.window_state(self.window).is_none_or(|s| !s.suspended);
        visible && self.page.ticks()
    }

    /// The clock runs only while the page shows something that moves and
    /// the window can be seen.
    fn sync_tick(&mut self, rt: &mut Runtime, me: &Shared) {
        if self.in_tick {
            // The timer decides for itself when its callback returns; a
            // source must not be removed from inside its own callback.
            return;
        }
        match (self.wants_tick(rt), self.tick) {
            (true, None) => {
                let me = Rc::clone(me);
                self.tick = rt
                    .add_timer(Duration::from_secs(1), move |rt| {
                        let Ok(mut shell) = me.try_borrow_mut() else {
                            return Repeat::After(Duration::from_secs(1));
                        };
                        shell.in_tick = true;
                        let fx = shell.with_page(rt, |p, app, cx| p.tick(app, cx));
                        shell.settle(rt, &me, fx);
                        shell.in_tick = false;
                        if shell.wants_tick(rt) {
                            Repeat::After(Duration::from_secs(1))
                        } else {
                            shell.tick = None;
                            Repeat::Stop
                        }
                    })
                    .ok();
            }
            (false, Some(id)) => {
                rt.remove_source(id);
                self.tick = None;
            }
            _ => {}
        }
    }

    fn show_category(&mut self, rt: &mut Runtime, me: &Shared, category: Category) {
        if category != self.category {
            let fx = self.with_page(rt, |p, _, cx| p.leave(cx));
            self.settle(rt, me, fx);
            self.category = category;
            self.sought = None;
            self.page = pages::create(category);
            let (ids, window) = (self.ids, self.window);
            rt.set_title(window, &window_title(category));
            if let Some(app) = rt.ui(window) {
                pages::set_text(app, ids.heading, category.title());
                pages::set_text(app, ids.description, category.description());
            }
            let fx = self.build_page(rt);
            self.settle(rt, me, fx);
        }
        let row = row_of(&self.hits, category);
        let sidebar = self.ids.sidebar;
        if let Some(app) = rt.ui(self.window) {
            app.with_widget::<Sidebar, _>(sidebar, |w, cx| {
                if w.selected().is_none() {
                    w.select(cx, row);
                }
            });
        }
    }

    /// Shows the row of a search hit: it takes the focus, which scrolls
    /// it into view, and carries the selection look until the focus moves.
    fn show_setting(&mut self, rt: &mut Runtime, key: &'static str) {
        self.sought = Some(key);
        let Some(&(_, row)) = self.marks.iter().find(|(k, _)| *k == key) else {
            return;
        };
        if let Some(app) = rt.ui(self.window) {
            self.page.reveal(app, key);
            if app.widget::<FormRow>(row).is_some() {
                app.with_widget::<FormRow, _>(row, |w, cx| {
                    w.mark(cx);
                    cx.focus(row, FocusReason::Program);
                });
            } else {
                app.set_focus(Some(row));
            }
        }
    }

    fn pick(&mut self, rt: &mut Runtime, me: &Shared, index: usize) {
        let Some(&hit) = self.hits.get(index) else {
            return;
        };
        self.show_category(rt, me, hit.category());
        if let Hit::Setting(s) = hit {
            self.show_setting(rt, s.key);
        }
    }

    /// Goes to a row of the list and ends the search of a narrow window.
    fn close_search_for(&mut self, rt: &mut Runtime, me: &Shared, index: usize) {
        // The row is looked up before the search is emptied; the focus a
        // setting takes needs the page to be in sight.
        let hit = self.hits.get(index).copied();
        self.close_search(rt);
        let index = hit.and_then(|h| self.hits.iter().position(|o| *o == h));
        match (hit, index) {
            (_, Some(i)) => {
                self.pick(rt, me, i);
                self.mark_category(rt);
            }
            (Some(hit), None) => {
                self.show_category(rt, me, hit.category());
                if let Hit::Setting(s) = hit {
                    self.show_setting(rt, s.key);
                }
                self.mark_category(rt);
            }
            (None, None) => {}
        }
    }

    /// Marks the category of the page once the list shows all of them.
    fn mark_category(&mut self, rt: &mut Runtime) {
        if !self.query.is_empty() {
            return;
        }
        let row = row_of(&self.hits, self.category);
        let sidebar = self.ids.sidebar;
        if let Some(app) = rt.ui(self.window) {
            app.with_widget::<Sidebar, _>(sidebar, |w, cx| w.select(cx, row));
        }
    }

    /// Opens the search. A narrow window gives it all its room.
    fn open_search(&mut self, rt: &mut Runtime) {
        let ids = self.ids;
        if let Some(app) = rt.ui(self.window) {
            app.with_widget::<Frame, _>(ids.frame, |w, cx| w.set_open(cx, true));
            app.set_focus(Some(ids.search));
            app.with_widget::<TextField, _>(ids.search, |w, cx| w.select_all(cx));
        }
    }

    /// Gives a narrow window back to the page, with all categories in the
    /// strip again.
    fn close_search(&mut self, rt: &mut Runtime) {
        let ids = self.ids;
        let Some(app) = rt.ui(self.window) else {
            return;
        };
        let narrow = app.with_widget::<Frame, _>(ids.frame, |w, cx| {
            w.set_open(cx, false);
            w.narrow()
        });
        if narrow == Some(true) && !self.query.is_empty() {
            app.with_widget::<TextField, _>(ids.search, |w, cx| w.set_text(cx, ""));
            self.search(rt, "");
        }
    }

    fn search(&mut self, rt: &mut Runtime, query: &str) {
        self.query = query.to_owned();
        self.hits = catalog::search(query);
        let list = items(&self.hits);
        let selected = row_of(&self.hits, self.category);
        let sidebar = self.ids.sidebar;
        if let Some(app) = rt.ui(self.window) {
            app.with_widget::<Sidebar, _>(sidebar, |w, cx| w.set_items(cx, list, selected));
        }
    }

    fn on_action(&mut self, rt: &mut Runtime, me: &Shared, action: Action) {
        self.sought = None;
        let ids = self.ids;
        match &action.kind {
            ActionKind::Menu(cmd) if cmd == CMD_QUIT => {
                let fx = self.with_page(rt, |p, _, cx| p.leave(cx));
                self.settle(rt, me, fx);
                rt.quit();
            }
            ActionKind::Menu(cmd) if cmd == CMD_SEARCH => {
                self.open_search(rt);
            }
            ActionKind::Clicked if action.source == ids.finder => self.open_search(rt),
            ActionKind::Menu(cmd) if cmd == CMD_CLOSE => self.close_search(rt),
            ActionKind::TextChanged(q) if action.source == ids.search => self.search(rt, q),
            ActionKind::Submitted(_) if action.source == ids.search => {
                // Enter opens the best hit: the first setting if the query
                // names one, the first category otherwise.
                let best = self
                    .hits
                    .iter()
                    .position(|h| matches!(h, Hit::Setting(_)))
                    .filter(|_| !self.query.trim().is_empty())
                    .or((!self.hits.is_empty()).then_some(0));
                if let Some(i) = best {
                    let sidebar = ids.sidebar;
                    if let Some(app) = rt.ui(self.window) {
                        app.with_widget::<Sidebar, _>(sidebar, |w, cx| w.select(cx, Some(i)));
                    }
                    self.close_search_for(rt, me, i);
                }
            }
            ActionKind::Selected(Some(i)) if action.source == ids.sidebar => {
                self.close_search_for(rt, me, *i);
            }
            _ => {
                let fx = self.with_page(rt, |p, app, cx| {
                    p.action(app, cx, &action);
                });
                self.settle(rt, me, fx);
            }
        }
    }

    fn on_done(&mut self, rt: &mut Runtime, me: &Shared, done: Done) {
        match &done {
            Done::Thumbnail(path, result) | Done::Square(path, result) => {
                let picture = result.as_ref().ok().and_then(to_pixmap);
                if let Err(e) = result {
                    tracing::debug!("no preview for {}: {e}", path.display());
                }
                self.pictures.insert(path.clone(), picture);
            }
            Done::Users(users) => {
                self.backend.snap.users = users.clone();
                if self.category == Category::Users {
                    let fx = self.with_page(rt, |p, app, cx| p.refresh(app, cx));
                    self.settle(rt, me, fx);
                }
                return;
            }
            Done::Handling(handling) => {
                self.backend.snap.handling = Some(handling.clone());
                if self.category == Category::Power {
                    let fx = self.with_page(rt, |p, app, cx| p.refresh(app, cx));
                    self.settle(rt, me, fx);
                }
                return;
            }
            Done::Locale(state) => {
                self.backend.snap.locale = state.clone();
                self.backend.snap.locale_loaded = true;
                if self.category == Category::DateTime {
                    let fx = self.with_page(rt, |p, app, cx| p.refresh(app, cx));
                    self.settle(rt, me, fx);
                }
                return;
            }
            Done::LocaleSet(Ok(entries)) => {
                self.backend.snap.locale.entries = entries.clone();
            }
            Done::User(user) => {
                let changed = self.backend.snap.user != *user;
                self.backend.snap.user = user.clone();
                if changed && self.category == Category::Users {
                    let fx = self.with_page(rt, |p, app, cx| p.refresh(app, cx));
                    self.settle(rt, me, fx);
                }
                return;
            }
            _ => {}
        }
        let fx = self.with_page(rt, |p, app, cx| p.done(app, cx, &done));
        self.settle(rt, me, fx);
    }

    fn on_system(&mut self, rt: &mut Runtime, me: &Shared, events: Vec<orbit_system::Event>) {
        let mut refresh = false;
        let mut note = None;
        for e in events {
            let update = self.backend.on_event(e);
            refresh |= update.category == Some(self.category);
            note = update.message.or(note);
        }
        let mut fx = if refresh {
            self.with_page(rt, |p, app, cx| p.refresh(app, cx))
        } else {
            Effects::default()
        };
        if fx.message.is_none() {
            fx.message = note;
        }
        self.settle(rt, me, fx);
    }

    /// The settings files changed on disk: another program, an editor, or
    /// this window itself a moment ago.
    fn on_files(&mut self, rt: &mut Runtime, me: &Shared) {
        if self.apply_desktop(rt) {
            self.show_chrome(rt);
            let fx = self.build_page(rt);
            self.settle(rt, me, fx);
        }
    }
}

fn search_field(query: &str) -> TextField {
    TextField::new(query).placeholder(tr("Suchen"))
}

/// The widgets around the page.
fn build_chrome(app: &mut App, category: Category) -> Ids {
    let root = app.add(
        Shortcuts::new()
            .key(Keysym(u32::from(b'f')), Modifiers::CTRL, CMD_SEARCH)
            .key(Keysym(u32::from(b'q')), Modifiers::CTRL, CMD_QUIT)
            .key(Keysym::ESCAPE, Modifiers::NONE, CMD_CLOSE),
    );
    let ground = app.add_child(
        root,
        Flex::row()
            .cross(CrossAlign::Stretch)
            .surface(Surface::Window),
    );
    let row = app.add_child(ground, Frame::default());
    app.update_props(row, |p| p.flex = 1.0);

    let left = app.add_child(
        row,
        Flex::column()
            .spacing(8.0)
            .padding(Insets::all(8.0))
            .cross(CrossAlign::Stretch),
    );
    let top = app.add_child(left, Either::new(SIDEBAR_WIDTH / 2.0));
    let search_slot = app.add_child(top, Flex::column().cross(CrossAlign::Stretch));
    let finder = app.add_child(top, Button::tool("edit-find"));
    app.update_props(finder, |p| p.tooltip = Some(tr("Suchen").into()));
    let search = app.add_child(search_slot, search_field(""));
    let list = app.add_child(left, ScrollArea::vertical());
    app.update_props(list, |p| p.flex = 1.0);
    let hits = catalog::search("");
    let selected = row_of(&hits, category);
    let sidebar = app.add_child(
        list,
        Sidebar::new(items(&hits), selected).placeholder(tr("Keine Treffer")),
    );

    app.add_child(row, Separator::vertical());

    let right = app.add_child(row, Flex::column().cross(CrossAlign::Stretch));
    app.update_props(right, |p| p.flex = 1.0);
    let head = app.add_child(
        right,
        Flex::column()
            .spacing(4.0)
            .padding(Insets {
                left: 16.0,
                top: 16.0,
                right: 16.0,
                bottom: 4.0,
            })
            .cross(CrossAlign::Stretch),
    );
    let heading = app.add_child(
        head,
        Label::new(category.title()).style(LabelStyle::Heading),
    );
    let description = app.add_child(
        head,
        Label::paragraph(category.description()).style(LabelStyle::Dim),
    );
    let scroll = app.add_child(right, PageScroll::new());
    app.update_props(scroll, |p| p.flex = 1.0);
    let bar = app.add_child(
        right,
        Flex::row()
            .padding(Insets::xy(16.0, 4.0))
            .cross(CrossAlign::Center)
            .surface(Surface::Chrome),
    );
    let status = app.add_child(bar, Label::new("").style(LabelStyle::Dim));
    app.update_props(status, |p| p.flex = 1.0);
    let row_height = app.theme().metrics.row_height;
    app.update_props(bar, |p| p.min.h = row_height);
    app.set_root(root);
    Ids {
        frame: row,
        finder,
        search_slot,
        search,
        sidebar,
        heading,
        description,
        scroll,
        status,
    }
}

fn resident_kib() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmRSS:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

/// The look of this window, with changes that are not saved to disk in
/// demo mode.
fn look(desktop: &DesktopSettings, backend: &Backend) -> orbit_kit::theme::Theme {
    let mut theme = orbit_look::theme(desktop);
    let ms = backend
        .files
        .load::<InputSettings>()
        .pointer
        .double_click_ms;
    theme.double_click = std::time::Duration::from_millis(u64::from(ms));
    theme
}

fn print_stats(rt: &Runtime, window: Window) {
    let stats = rt.stats(window).unwrap_or_default();
    let first = stats.first_commit.map_or_else(
        || "-".to_owned(),
        |d| format!("{:.1} ms", d.as_secs_f64() * 1000.0),
    );
    println!("first frame: {first}");
    println!("frames: {}", stats.frames);
    match resident_kib() {
        Some(kib) => println!("rss: {:.1} MiB", kib as f64 / 1024.0),
        None => println!("rss: -"),
    }
}

/// Opens the window and wires everything to the loop.
pub fn open(
    rt: &mut Runtime,
    options: &Options,
    backend: Backend,
    events: Option<EventReceiver>,
) -> Result<(), wayland::Error> {
    let desktop = backend.files.load::<DesktopSettings>();
    let language = options.language;
    orbit_i18n::set_language(
        language.unwrap_or_else(|| orbit_i18n::resolve_from_env(desktop.locale.language.as_str())),
    );
    rt.set_theme(look(&desktop, &backend));

    let category = options.category;
    let mut ids = None;
    let mut desc = WindowDesc::toplevel(&window_title(category), APP_ID, SIZE);
    desc.min_size = Some(MIN_SIZE);
    let window = rt.open_window(desc, |app| ids = Some(build_chrome(app, category)))?;
    let Some(ids) = ids else {
        return Err(wayland::Error::EventLoop("window was not built".into()));
    };

    let runner = backend.runner();
    let load_user = (!backend.is_demo()).then(|| Job::LoadUser(backend.snap.user.clone()));
    let watcher = (!backend.files.is_memory())
        .then(|| Store::from_env().watch())
        .and_then(|w| match w {
            Ok(w) => Some(w),
            Err(e) => {
                tracing::warn!("settings are not watched: {e}");
                None
            }
        });
    let me: Shared = Rc::new(RefCell::new(Shell {
        window,
        ids,
        backend,
        pictures: Pictures::default(),
        category,
        page: pages::create(category),
        content: None,
        marks: Vec::new(),
        sought: None,
        hits: catalog::search(""),
        query: String::new(),
        jobs: None,
        tick: None,
        in_tick: false,
        note: None,
        language,
        stored_language: desktop.locale.language,
    }));

    // Blocking work runs on one worker in the order it was asked for.
    let s = Rc::clone(&me);
    let results = rt.channel(move |rt, done: Done| {
        if let Ok(mut shell) = s.try_borrow_mut() {
            shell.on_done(rt, &s, done);
        }
    })?;
    let later = results.clone();
    let runner = runner.later(Later(Arc::new(move |done| {
        later.send(done);
    })));
    let (tx, rx) = mpsc::channel::<Job>();
    std::thread::Builder::new()
        .name("orbit-settings-work".into())
        .spawn(move || {
            for job in rx {
                runner.run(job, &mut |done| {
                    results.send(done);
                });
            }
        })
        .map_err(|e| wayland::Error::EventLoop(e.to_string()))?;

    {
        let mut shell = me.borrow_mut();
        shell.jobs = Some(tx);
        let mut fx = shell.build_page(rt);
        fx.jobs.extend(load_user);
        shell.settle(rt, &me, fx);
        if let Some(key) = options.setting {
            shell.show_setting(rt, key);
        }
    }

    let s = Rc::clone(&me);
    rt.on_action(window, move |rt, action| {
        if let Ok(mut shell) = s.try_borrow_mut() {
            shell.on_action(rt, &s, action);
        }
    });
    let s = Rc::clone(&me);
    rt.on_close(window, move |rt| {
        if let Ok(mut shell) = s.try_borrow_mut() {
            let fx = shell.with_page(rt, |p, _, cx| p.leave(cx));
            shell.settle(rt, &s, fx);
        }
        rt.quit();
    });
    let s = Rc::clone(&me);
    rt.on_state(window, move |rt, _| {
        if let Ok(mut shell) = s.try_borrow_mut() {
            shell.sync_tick(rt, &s);
        }
    });
    if let Some(events) = events {
        let s = Rc::clone(&me);
        rt.add_fd(events, move |rt, events| {
            let list = events.drain();
            if let Ok(mut shell) = s.try_borrow_mut() {
                shell.on_system(rt, &s, list);
            }
        })?;
    }
    if let Some(watcher) = watcher {
        let s = Rc::clone(&me);
        rt.add_fd(watcher, move |rt, w| {
            if !w.dispatch().is_empty() {
                if let Ok(mut shell) = s.try_borrow_mut() {
                    shell.on_files(rt, &s);
                }
            }
        })?;
    }
    if let Some(after) = options.quit_after {
        let stats = options.stats;
        rt.add_timer(after, move |rt| {
            if stats {
                print_stats(rt, window);
            }
            rt.quit();
            Repeat::Stop
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories_and_hits_become_sidebar_rows() {
        let hits = catalog::search("");
        let list = items(&hits);
        assert_eq!(list.len(), Category::ALL.len());
        assert!(list
            .iter()
            .all(|i| i.detail.is_none() && !i.icon.is_empty()));
        assert_eq!(row_of(&hits, Category::ALL[2]), Some(2));

        let hits = catalog::search("akzent");
        let list = items(&hits);
        assert!(list.iter().any(|i| i.detail.is_some()));
        assert_eq!(row_of(&hits, Category::Appearance), Some(0));
        assert_eq!(row_of(&hits, Category::Sound), None);
    }

    #[test]
    fn the_title_names_the_page() {
        assert!(window_title(Category::Sound).ends_with("Einstellungen"));
    }
}
