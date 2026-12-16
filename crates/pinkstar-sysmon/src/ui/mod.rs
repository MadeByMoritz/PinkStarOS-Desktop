// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The window of the task manager: commands and search in the bar on top,
//! a tab for each page, the load of the machine in the status bar.

mod gauges;
mod lists;
mod performance;
mod processes;
mod readings;
mod table;
mod worker;

use pinkstar_i18n::tr;
use pinkstar_kit::{
    event::{Keysym, Modifiers},
    geom::{Insets, Size},
    layout::{Flex, Surface, Wrap},
    wayland::{Error, Repeat, Runtime, SourceId, Window, WindowDesc},
    widgets::{
        Button, ButtonKind, Label, LabelStyle, ListView, Menu, MenuItem, MessageDialog,
        MessageKind, Separator, Shortcuts, Tabs, TextField,
    },
    Action, ActionKind, App, Placement, WidgetId,
};
use pinkstar_settings::{language, Store};
use pinkstar_sysmon::ServiceAction;
use std::{
    cell::RefCell, collections::HashMap, os::unix::net::UnixDatagram, rc::Rc, sync::mpsc,
    time::Duration,
};

use gauges::Gauges;
use performance::Performance;
use table::{Key, Page, Query, Row, Rows};
use worker::{Order, Problem, Reply, Target, Work};

/// Programs the session stands on: ending one ends it or much of it. The
/// kernel keeps 15 letters of a name.
const PILLARS: [&str; 6] = [
    "systemd",
    "pinkstar-comp",
    "pinkstar-sessio",
    "pinkstar-greete",
    "dbus-daemon",
    "dbus-broker",
];

fn shortcuts() -> Shortcuts {
    let letter = |c: u8| Keysym(u32::from(c));
    let mut keys = Shortcuts::new()
        .key(Keysym::DELETE, Modifiers::NONE, "end")
        .key(Keysym::ESCAPE, Modifiers::NONE, "unsearch")
        .key(letter(b'f'), Modifiers::CTRL, "search")
        .key(letter(b'q'), Modifiers::CTRL, "quit");
    for (n, _) in (b'1'..).zip(Page::ALL) {
        let command = format!("page-{}", n - b'1');
        keys = keys.key(letter(n), Modifiers::CTRL, &command);
    }
    keys
}

/// Buttons of the bar and the commands they give.
const TOOLS: [(&str, &str); 6] = [
    ("end", "process-stop"),
    ("start", "media-playback-start"),
    ("stop", "media-playback-stop"),
    ("restart", "view-refresh"),
    ("cores", "cpu"),
    ("view", "open-menu"),
];

fn tool_label(command: &str) -> &'static str {
    match command {
        "end" => tr("Task beenden"),
        "start" => tr("Starten"),
        "stop" => tr("Beenden"),
        "restart" => tr("Neu starten"),
        "cores" => tr("Je Kern"),
        _ => tr("Ansicht"),
    }
}

/// Whether a page has the command in its bar.
fn belongs(command: &str, page: Page) -> bool {
    match command {
        "end" => matches!(page, Page::Processes | Page::Users | Page::Details),
        "start" | "stop" | "restart" => page == Page::Services,
        "cores" => page == Page::Performance,
        _ => true,
    }
}

fn processes_text(n: usize) -> String {
    if n == 1 {
        tr("1 Prozess").to_owned()
    } else {
        tr!("{n} Prozesse", n = n)
    }
}

struct Widgets {
    tabs: WidgetId,
    search: WidgetId,
    tools: Vec<WidgetId>,
    performance: WidgetId,
    /// A table per page, so each keeps its place, widths and order.
    lists: HashMap<u8, WidgetId>,
    status: WidgetId,
    gauges: WidgetId,
}

fn placeholder(page: Page) -> &'static str {
    match page {
        Page::Services => tr("Keine passenden Dienste"),
        _ => tr("Keine passenden Prozesse"),
    }
}

fn hint(page: Page) -> &'static str {
    match page {
        Page::Services => tr("Suchen"),
        _ => tr("Name, PID oder Befehl suchen"),
    }
}

impl Widgets {
    fn build(app: &mut App, query: &Query) -> Self {
        let root = app.add(shortcuts());
        let ground = app.add_child(root, Flex::column().surface(Surface::Window));
        let bar = app.add_child(
            ground,
            Wrap::new()
                .spacing(4.)
                .padding(Insets::all(4.))
                .surface(Surface::Chrome),
        );
        let tools = TOOLS
            .iter()
            .map(|(command, icon)| {
                let label = tool_label(command);
                let button = match *command {
                    "end" => Button::new(label).icon(icon).kind(ButtonKind::Tool),
                    "cores" => Button::tool(icon).kind(ButtonKind::ToolToggle),
                    _ => Button::tool(icon),
                };
                let id = app.add_child(bar, button);
                app.update_props(id, |p| p.tooltip = Some(label.into()));
                id
            })
            .collect();
        app.add_child(bar, Separator::vertical());
        let search = app.add_child(bar, TextField::new("").placeholder(hint(Page::Processes)));
        app.update_props(search, |p| {
            p.flex = 1.;
            p.min.w = 150.;
        });
        let body = app.add_child(ground, Flex::column().padding(Insets::all(8.)));
        app.update_props(body, |p| p.flex = 1.);
        let strip = Page::ALL
            .iter()
            .fold(Tabs::new(), |tabs, page| tabs.tab(page.title()));
        let tabs = app.add_child(body, strip);
        app.update_props(tabs, |p| p.flex = 1.);
        let mut performance = None;
        let mut lists = HashMap::new();
        for page in Page::ALL {
            let (column, ascending) = query.sort[page as usize];
            if page == Page::Performance {
                performance = Some(app.add_child(tabs, Performance::default()));
                continue;
            }
            let list = app.add_child(
                tabs,
                ListView::new(Rows::default())
                    .placeholder(tr("Wird gelesen …"))
                    .tree(matches!(page, Page::Processes | Page::Users))
                    .multi_select(page != Page::Services)
                    .columns(table::columns(page))
                    .sorted(column, ascending),
            );
            lists.insert(page as u8, list);
        }
        let foot = app.add_child(
            ground,
            Wrap::new()
                .spacing(8.)
                .padding(Insets::xy(12., 2.))
                .surface(Surface::Chrome),
        );
        let status = app.add_child(foot, Label::new("").style(LabelStyle::Dim));
        app.update_props(status, |p| {
            p.flex = 1.;
            p.min.w = 60.;
        });
        let gauges = app.add_child(foot, Gauges::default());
        app.set_root(root);
        Self {
            tabs,
            search,
            tools,
            performance: performance.unwrap_or(tabs),
            lists,
            status,
            gauges,
        }
    }
}

fn process_menu(page: Page, command: bool) -> Menu {
    let item = MenuItem::action;
    let mut items = vec![
        item(tr("Task beenden"), "end")
            .icon("process-stop")
            .shortcut(tr("Entf")),
        item(tr("Sofort beenden"), "kill"),
        MenuItem::separator(),
        item(tr("Anhalten"), "pause"),
        item(tr("Fortsetzen"), "continue"),
        MenuItem::submenu(
            tr("Priorität"),
            vec![
                item(tr("Hoch"), "nice--10"),
                item(tr("Höher als normal"), "nice--5"),
                item(tr("Normal"), "nice-0"),
                item(tr("Niedriger als normal"), "nice-5"),
                item(tr("Niedrig"), "nice-15"),
            ],
        ),
        MenuItem::separator(),
    ];
    if page != Page::Details {
        items.push(item(tr("Zu Details wechseln"), "details"));
    }
    items.push(item(tr("Im Ordner anzeigen"), "folder").icon("folder-open"));
    items.push(item(tr("Befehlszeile kopieren"), "copy").enabled(command));
    Menu::new(items)
}

fn row_menu(page: Page, row: &Row) -> Option<Menu> {
    let item = MenuItem::action;
    match &row.id {
        Key::Section(_) | Key::User(_) => None,
        Key::Group(_) | Key::Process(..) => Some(process_menu(page, !row.command.is_empty())),
        Key::Service(..) => {
            let mut items = vec![
                item(tr("Starten"), "start"),
                item(tr("Beenden"), "stop"),
                item(tr("Neu starten"), "restart"),
            ];
            if let Some(automatic) = row.automatic {
                items.push(MenuItem::separator());
                items.push(MenuItem::check(
                    tr("Automatisch starten"),
                    "automatic",
                    automatic,
                ));
            }
            Some(Menu::new(items))
        }
    }
}

/// How often the page is read: command, milliseconds.
const PACES: [(&str, u64); 4] = [
    ("pace-fast", 500),
    ("pace-normal", 1000),
    ("pace-slow", 4000),
    ("pace-off", 0),
];

/// Answers for which rows under the pointer keep their places.
const HOLD: u8 = 4;

struct Monitor {
    win: Window,
    w: Widgets,
    query: Query,
    tx: mpsc::Sender<Work>,
    timer: Option<SourceId>,
    pace: u64,
    active: bool,
    reading: bool,
    /// The query changed while an answer was on its way.
    again: bool,
    reload: bool,
    /// An open question and what it is about.
    asking: Option<(WidgetId, Order)>,
    problem: Option<Problem>,
    /// What the status bar says when nothing went wrong.
    counted: String,
    last: Option<u64>,
    /// Answers in a row that kept the order of the rows.
    held: u8,
    /// Process to select once its row is there.
    wanted: Option<u32>,
}

impl Monitor {
    fn list(&self) -> Option<WidgetId> {
        self.w.lists.get(&(self.query.page as u8)).copied()
    }

    fn read(&mut self) {
        if !self.active {
            return;
        }
        if self.reading {
            self.again = true;
            return;
        }
        self.again = false;
        let reload = std::mem::take(&mut self.reload);
        self.reading = self.tx.send(Work::Read(self.query.clone(), reload)).is_ok();
    }

    fn changed(&mut self) {
        self.query.revision += 1;
        self.read();
    }

    fn order(&mut self, app: &mut App, order: Order) {
        self.problem = None;
        self.show_problem(app);
        let _ = self.tx.send(Work::Act(order));
    }

    fn show_problem(&self, app: &mut App) {
        let text = self.problem.map(Problem::text).unwrap_or(&self.counted);
        app.with_widget::<Label, _>(self.w.status, |l, cx| l.set_text(cx, text));
    }

    /// The selected rows.
    fn chosen(&self, app: &mut App) -> Vec<Row> {
        let Some(list) = self.list() else {
            return Vec::new();
        };
        app.with_widget::<ListView, _>(list, |l, _| {
            let rows = l.selected_rows();
            l.model_as::<Rows>().map(|model| {
                rows.iter()
                    .filter_map(|&i| model.0.get(i).cloned())
                    .collect()
            })
        })
        .flatten()
        .unwrap_or_default()
    }

    fn row(&self, app: &mut App, i: usize) -> Option<Row> {
        app.with_widget::<ListView, _>(self.list()?, |l, _| {
            l.model_as::<Rows>()?.0.get(i).cloned()
        })?
    }

    /// Shows what belongs to the page and what can be done with the
    /// selection.
    fn tools(&self, app: &mut App) {
        let page = self.query.page;
        let rows = self.chosen(app);
        let members = rows.iter().any(|r| !r.members.is_empty());
        for (&id, (command, _)) in self.w.tools.iter().zip(TOOLS) {
            app.update_props(id, |p| {
                p.hidden = !belongs(command, page);
                p.disabled = match command {
                    "end" => !members,
                    "start" | "stop" | "restart" => rows.is_empty(),
                    _ => false,
                };
            });
        }
    }

    fn show_page(&mut self, app: &mut App, page: Page) {
        self.query.page = page;
        self.problem = None;
        self.show_problem(app);
        let w = &self.w;
        app.with_widget::<Tabs, _>(w.tabs, |t, cx| t.select(cx, page as usize));
        app.with_widget::<TextField, _>(w.search, |f, cx| f.set_placeholder(cx, hint(page)));
        app.update_props(w.search, |p| p.hidden = page == Page::Performance);
        self.tools(app);
        self.changed();
    }

    fn labels(&mut self, rt: &mut Runtime) {
        rt.set_title(self.win, tr("Taskmanager"));
        let Some(app) = rt.ui(self.win) else { return };
        for page in Page::ALL {
            if let Some(&list) = self.w.lists.get(&(page as u8)) {
                app.with_widget::<ListView, _>(list, |l, cx| {
                    l.set_titles(cx, &table::titles(page));
                    l.set_placeholder(cx, placeholder(page));
                });
            }
        }
        for (&id, (command, _)) in self.w.tools.iter().zip(TOOLS) {
            let label = tool_label(command);
            app.update_props(id, |p| p.tooltip = Some(label.into()));
            if command == "end" {
                app.with_widget::<Button, _>(id, |b, cx| b.set_label(cx, label));
            }
        }
        app.with_widget::<Tabs, _>(self.w.tabs, |t, cx| {
            for page in Page::ALL {
                t.set_title(cx, page as usize, page.title());
            }
        });
        app.with_widget::<Gauges, _>(self.w.gauges, |_, cx| cx.request_layout());
        self.reload = true;
        let page = self.query.page;
        self.show_page(app, page);
    }

    fn fill(&mut self, app: &mut App, revision: u64, mut rows: Rows) {
        let Some(id) = self.list() else { return };
        // Rows do not run away under an open menu, and under the pointer
        // only now and then. The first answer knows no rates yet.
        let quiet = app.popup_count() > 0 || (app.hover() == Some(id) && self.held < HOLD);
        let hold = quiet && self.last == Some(revision) && self.held > 0;
        self.held = if hold { self.held + 1 } else { 1 };
        if self.last != Some(revision) {
            self.held = 0;
        }
        self.last = Some(revision);
        self.counted = match self.query.page {
            Page::Services => tr!("{n} Dienste", n = rows.0.len()),
            Page::Details => processes_text(rows.0.len()),
            _ => {
                // Members of folded rows count with the row above them.
                let top = rows.0.iter().filter(|r| !matches!(r.id, Key::Process(..)));
                let n: usize = top.map(|r| r.count).sum();
                processes_text(n)
            }
        };
        self.show_problem(app);
        let text = placeholder(self.query.page);
        let wanted = self.wanted;
        let found = app.with_widget::<ListView, _>(id, |list, cx| {
            list.set_placeholder(cx, text);
            let picked = list.selected_rows();
            let current = list.current();
            let model = list.model_mut::<Rows>()?;
            let key = |i: &usize| model.0.get(*i).map(|r| r.id.clone());
            let keys: Vec<Key> = picked.iter().filter_map(key).collect();
            let current_key = current.as_ref().and_then(key);
            if hold && !model.0.is_empty() {
                let mut fresh: HashMap<_, _> =
                    rows.0.drain(..).map(|r| (r.id.clone(), r)).collect();
                for r in &mut model.0 {
                    if let Some(new) = fresh.remove(&r.id) {
                        *r = new;
                    }
                }
            } else {
                *model = rows;
            }
            let at: HashMap<&Key, usize> = model
                .0
                .iter()
                .enumerate()
                .map(|(i, r)| (&r.id, i))
                .collect();
            let mut next: Vec<usize> = keys.iter().filter_map(|k| at.get(k).copied()).collect();
            let mut now = current_key.and_then(|k| at.get(&k).copied());
            let hit = wanted.and_then(|pid| {
                model
                    .0
                    .iter()
                    .position(|r| matches!(r.id, Key::Process(p, _) if p == pid))
            });
            if hit.is_some() {
                now = hit;
                next = hit.into_iter().collect();
            }
            list.refresh(cx);
            if hit.is_some() {
                list.select(cx, hit);
            } else if next != picked || now != current {
                if next.len() > 1 {
                    list.select_rows(cx, &next);
                } else {
                    list.restore_current(cx, now.filter(|_| !next.is_empty()));
                }
            }
            hit
        });
        if found.flatten().is_some() {
            self.wanted = None;
        }
        self.tools(app);
    }

    fn reply(&mut self, rt: &mut Runtime, r: Reply) {
        let Some(app) = rt.ui(self.win) else { return };
        match r {
            Reply::Devices(revision, devices, cores, summary) => {
                self.reading = false;
                app.with_widget::<Gauges, _>(self.w.gauges, |g, cx| g.show(cx, summary));
                if revision == self.query.revision {
                    app.with_widget::<Performance, _>(self.w.performance, |p, cx| {
                        p.update(cx, devices, &cores)
                    });
                }
            }
            Reply::Rows(revision, rows, summary) => {
                self.reading = false;
                app.with_widget::<Gauges, _>(self.w.gauges, |g, cx| g.show(cx, summary));
                if revision == self.query.revision {
                    self.fill(app, revision, rows);
                }
            }
            Reply::Done(result) => {
                self.problem = result.err();
                self.show_problem(app);
                self.read();
                return;
            }
        }
        if self.again {
            self.read();
        }
    }

    fn close_asking(&mut self, app: &mut App) {
        if let Some((popup, _)) = self.asking.take() {
            app.close_popup(popup);
        }
    }

    /// Ends `targets`, after a question if the session stands on them.
    fn end(&mut self, app: &mut App, order: Order, targets: &[Target]) {
        let pillar = targets.iter().find_map(|(pid, _)| {
            let name = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
            PILLARS
                .contains(&name.trim())
                .then(|| name.trim().to_owned())
        });
        let Some(name) = pillar else {
            self.order(app, order);
            return;
        };
        let text = tr!(
            "„{name}“ gehört zum System. Beendest du es, kann deine Sitzung sofort enden und nicht gespeicherte Arbeit verloren gehen.",
            name = name
        );
        let question = MessageDialog::new(MessageKind::Warning, tr("Wirklich beenden?"), &text)
            .buttons(&[tr("Trotzdem beenden"), tr("Abbrechen")])
            .default_button(1)
            .cancel_button(1);
        let popup = app.open_popup(question, Placement::Center);
        app.set_focus(Some(popup));
        self.asking = Some((popup, order));
    }

    /// Handles the answer to an open question; returns whether the action
    /// was one.
    fn answer(&mut self, app: &mut App, a: &Action) -> bool {
        let Some((popup, order)) = &self.asking else {
            return false;
        };
        if a.source != *popup {
            return false;
        }
        let order = order.clone();
        match a.kind {
            ActionKind::Activated(0) => {
                self.close_asking(app);
                self.order(app, order);
            }
            ActionKind::Activated(_) | ActionKind::Cancelled => self.close_asking(app),
            ActionKind::PopupClosed => self.asking = None,
            _ => {}
        }
        true
    }

    fn view_menu(&self) -> Menu {
        let paces = [tr("Schnell"), tr("Normal"), tr("Langsam"), tr("Angehalten")];
        let mut items = vec![MenuItem::submenu(
            tr("Aktualisierung"),
            PACES
                .iter()
                .zip(paces)
                .map(|((command, ms), label)| MenuItem::radio(label, command, *ms == self.pace))
                .collect(),
        )];
        items.push(MenuItem::action(tr("Jetzt aktualisieren"), "refresh"));
        if self.query.page == Page::Details {
            items.push(MenuItem::separator());
            items.push(MenuItem::check(tr("Baumansicht"), "tree", self.query.tree));
            items.push(MenuItem::check(
                tr("Prozesse des Kernels"),
                "kernel",
                self.query.kernel,
            ));
        }
        Menu::new(items)
    }

    /// Commands for the selected rows.
    fn command(&mut self, app: &mut App, command: &str) {
        let rows = self.chosen(app);
        let Some(first) = rows.first() else { return };
        let mut targets: Vec<Target> = rows.iter().flat_map(|r| r.members.clone()).collect();
        targets.sort_unstable();
        targets.dedup();
        if command == "copy" {
            let line = first.command.clone();
            app.copy(line);
            return;
        }
        if let Key::Service(name, user) = &first.id {
            let action = match command {
                "start" => ServiceAction::Start,
                "stop" => ServiceAction::Stop,
                "restart" => ServiceAction::Restart,
                "automatic" if first.automatic == Some(true) => ServiceAction::Disable,
                "automatic" => ServiceAction::Enable,
                _ => return,
            };
            self.order(app, Order::Service(name.clone(), *user, action));
            return;
        }
        let Some(&target) = targets.first() else {
            return;
        };
        match command {
            "end" => self.end(app, Order::End(targets.clone()), &targets),
            "kill" => self.end(app, Order::Kill(targets.clone()), &targets),
            "pause" => self.order(app, Order::Pause(targets)),
            "continue" => self.order(app, Order::Continue(targets)),
            "folder" => self.order(app, Order::Folder(target)),
            "details" => {
                self.wanted = Some(target.0);
                app.with_widget::<TextField, _>(self.w.search, |f, cx| f.set_text(cx, ""));
                self.query.text.clear();
                self.show_page(app, Page::Details);
            }
            _ => {
                let nice = command.strip_prefix("nice-").and_then(|n| n.parse().ok());
                if let Some(nice) = nice {
                    self.order(app, Order::Nice(targets, nice));
                }
            }
        }
    }

    /// Returns whether the pace changed, which needs a new timer.
    fn menu(&mut self, rt: &mut Runtime, command: &str) -> bool {
        if command == "quit" {
            rt.quit();
            return false;
        }
        let Some(app) = rt.ui(self.win) else {
            return false;
        };
        if let Some((_, ms)) = PACES.iter().find(|(c, _)| *c == command) {
            self.pace = *ms;
            let pace = self.pace;
            app.with_widget::<Performance, _>(self.w.performance, |p, cx| p.set_pace(cx, pace));
            return true;
        }
        if let Some(page) = command
            .strip_prefix("page-")
            .and_then(|n| n.parse::<usize>().ok())
            .and_then(|n| Page::ALL.get(n))
        {
            self.show_page(app, *page);
            return false;
        }
        let search = self.w.search;
        match command {
            "search" if self.query.page != Page::Performance => {
                app.set_focus(Some(search));
                app.with_widget::<TextField, _>(search, |f, cx| f.select_all(cx));
            }
            "unsearch" => {
                if !self.query.text.is_empty() {
                    app.with_widget::<TextField, _>(search, |f, cx| f.set_text(cx, ""));
                    self.query.text.clear();
                    self.changed();
                }
                app.set_focus(self.list());
            }
            "refresh" => self.changed(),
            "tree" => {
                self.query.tree = !self.query.tree;
                self.changed();
            }
            "kernel" => {
                self.query.kernel = !self.query.kernel;
                self.changed();
            }
            _ => self.command(app, command),
        }
        false
    }

    fn action(&mut self, rt: &mut Runtime, a: Action) -> bool {
        let Some(app) = rt.ui(self.win) else {
            return false;
        };
        if self.answer(app, &a) {
            return false;
        }
        let tool = self
            .w
            .tools
            .iter()
            .position(|id| *id == a.source)
            .map(|i| TOOLS[i].0);
        match a.kind {
            ActionKind::Selected(Some(i)) if a.source == self.w.tabs => {
                if let Some(page) = Page::ALL.get(i) {
                    self.show_page(app, *page);
                }
            }
            ActionKind::Selected(_) => self.tools(app),
            ActionKind::TextChanged(text) if a.source == self.w.search => {
                self.query.text = text;
                self.changed();
            }
            ActionKind::Sorted { column, ascending } => {
                self.query.sort[self.query.page as usize] = (column, ascending);
                self.changed();
            }
            ActionKind::Expanded(i, _) | ActionKind::Activated(i) => {
                if let Some(row) = self.row(app, i).filter(|r| r.open.is_some()) {
                    if !self.query.toggled.remove(&row.id) {
                        self.query.toggled.insert(row.id);
                    }
                    self.changed();
                }
            }
            ActionKind::ContextMenu { pos, row } => {
                self.tools(app);
                let row = row.and_then(|i| self.row(app, i));
                if let Some(menu) = row.and_then(|r| row_menu(self.query.page, &r)) {
                    app.open_popup(menu, Placement::At(pos));
                }
            }
            ActionKind::Toggled(on) if tool == Some("cores") => {
                app.with_widget::<Performance, _>(self.w.performance, |p, cx| {
                    p.set_per_core(cx, on)
                });
            }
            ActionKind::Clicked if tool == Some("view") => {
                let menu = self.view_menu();
                if let Some(rect) = app.rect(a.source) {
                    app.open_popup(menu, Placement::Below(rect));
                }
            }
            ActionKind::Clicked => {
                if let Some(command) = tool {
                    return self.menu(rt, command);
                }
            }
            ActionKind::Menu(command) => return self.menu(rt, &command),
            _ => {}
        }
        false
    }
}

type Shared = Rc<RefCell<Monitor>>;

/// Reads at the chosen pace while the window can be seen.
fn set_timer(rt: &mut Runtime, state: &Shared) {
    let mut m = state.borrow_mut();
    if let Some(id) = m.timer.take() {
        rt.remove_source(id);
    }
    if !m.active || m.pace == 0 {
        return;
    }
    let pace = Duration::from_millis(m.pace);
    let handle = state.clone();
    m.timer = rt
        .add_timer(pace, move |_| {
            let mut m = handle.borrow_mut();
            // An answer still under way counts for this turn.
            if !m.reading {
                m.read();
            }
            Repeat::After(pace)
        })
        .ok();
}

fn visible(rt: &mut Runtime, state: &Shared, active: bool) {
    if state.borrow().active == active {
        return;
    }
    state.borrow_mut().active = active;
    if active {
        state.borrow_mut().read();
    }
    set_timer(rt, state);
}

pub fn install(rt: &mut Runtime, store: Store, socket: Option<UnixDatagram>) -> Result<(), Error> {
    let mut desc = WindowDesc::toplevel(
        tr("Taskmanager"),
        "pinkstaros-sysmon",
        Size::new(1080., 680.),
    );
    desc.min_size = Some(Size::new(320., 260.));
    let query = Query::default();
    let mut widgets = None;
    let win = rt.open_window(desc, |a| widgets = Some(Widgets::build(a, &query)))?;
    let (tx, rx) = mpsc::channel();
    let state = Rc::new(RefCell::new(Monitor {
        win,
        w: widgets.ok_or(Error::Missing("widgets"))?,
        query,
        tx,
        timer: None,
        pace: 1000,
        active: false,
        reading: false,
        again: false,
        reload: false,
        asking: None,
        problem: None,
        counted: String::new(),
        last: None,
        held: 0,
        wanted: None,
    }));
    if let Some(app) = rt.ui(win) {
        let mut m = state.borrow_mut();
        m.show_page(app, Page::Processes);
        let list = m.list();
        app.set_focus(list);
    }
    let handler = state.clone();
    let out = rt.channel(move |rt, r| handler.borrow_mut().reply(rt, r))?;
    std::thread::Builder::new()
        .name("sampler".into())
        .spawn(move || worker::work(rx, out))
        .map_err(|e| Error::EventLoop(e.to_string()))?;
    let actions = state.clone();
    rt.on_action(win, move |rt, a| {
        let pace = actions.borrow_mut().action(rt, a);
        if pace {
            set_timer(rt, &actions);
        }
    });
    if let Some(s) = socket {
        rt.add_fd(s, move |rt, s| {
            let mut buf = [0; 5];
            if s.recv(&mut buf).is_ok() && &buf == b"raise" {
                rt.request_attention(win)
            }
        })?;
    }
    if let Ok(watch) = store.watch() {
        let lang = state.clone();
        rt.add_fd(watch, move |rt, w| {
            if !w.dispatch().is_empty() && language::apply(&store) {
                lang.borrow_mut().labels(rt)
            }
        })?;
    }
    visible(rt, &state, true);
    rt.on_state(win, move |rt, s| visible(rt, &state, !s.suspended));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinkstar_kit::event::KeyEvent;

    #[test]
    fn keys_reach_their_commands() {
        let s = shortcuts();
        let command = |key, mods| s.command(&KeyEvent::press(key, mods)).map(str::to_owned);
        assert_eq!(
            command(Keysym::DELETE, Modifiers::NONE).as_deref(),
            Some("end")
        );
        assert_eq!(command(Keysym::DELETE, Modifiers::CTRL), None);
        assert_eq!(
            command(Keysym(u32::from(b'2')), Modifiers::CTRL).as_deref(),
            Some("page-1")
        );
    }

    #[test]
    fn every_page_has_its_commands() {
        for page in Page::ALL {
            assert!(TOOLS.iter().any(|(c, _)| belongs(c, page)));
        }
        assert!(!belongs("end", Page::Services));
    }

    #[test]
    fn sections_have_no_menu() {
        let row = |id| Row::new(id, vec![]);
        assert!(row_menu(Page::Processes, &row(Key::Section(0))).is_none());
        assert!(row_menu(Page::Processes, &row(Key::Process(1, 1))).is_some());
        assert!(row_menu(Page::Services, &row(Key::Service("a".into(), false))).is_some());
    }
}
