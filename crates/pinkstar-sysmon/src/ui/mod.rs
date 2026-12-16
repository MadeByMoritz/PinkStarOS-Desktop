// SPDX-License-Identifier: LicenseRef-MOL-1.0
mod model;
mod performance;
use model::{Key, Query, Row, Rows, SORT};
use performance::Performance;
use pinkstar_i18n::tr;
use pinkstar_kit::{
    event::{Keysym, Modifiers},
    geom::{Insets, Size},
    layout::Flex,
    wayland::{Error, Repeat, Runtime, SourceId, Window, WindowDesc},
    widgets::{
        Button, ButtonKind, Column, ComboBox, Label, ListView, Menu, MenuItem, Shortcuts, TextField,
    },
    Action, ActionKind, App, Placement, WidgetId,
};
use pinkstar_settings::{language, Store};
use pinkstar_sysmon::{
    control::{self, ControlError},
    AppResolver, OwnerCache, Sampler, Sections, Signal,
};
use pinkstar_xdg::{launch::Command, spawn_detached, AppIndex, BaseDirs};
use std::{
    cell::RefCell, collections::HashMap, os::unix::net::UnixDatagram, rc::Rc, sync::mpsc,
    time::Duration,
};

fn titles() -> [&'static str; 7] {
    [
        tr("Name"),
        "CPU",
        tr("Speicher"),
        tr("Datenträger"),
        "PID",
        tr("Benutzer"),
        tr("Zustand"),
    ]
}
fn modes() -> [&'static str; 3] {
    [tr("Gruppen"), tr("Baum"), tr("Liste")]
}
fn shortcuts() -> Shortcuts {
    Shortcuts::new()
        .key(Keysym::DELETE, Modifiers::NONE, "end")
        .key(Keysym::ESCAPE, Modifiers::NONE, "cancel")
}
struct Widgets {
    processes: WidgetId,
    performance: WidgetId,
    main: WidgetId,
    page: WidgetId,
    search: WidgetId,
    mode: WidgetId,
    list: WidgetId,
    end: WidgetId,
    status: WidgetId,
    confirm: WidgetId,
    cancel: WidgetId,
}
impl Widgets {
    fn build(app: &mut App) -> Self {
        let gap = app.theme().metrics.spacing;
        let root = app.add(shortcuts());
        let body = app.add_child(root, Flex::row().spacing(gap).padding(Insets::all(gap)));
        let side = app.add_child(body, Flex::column().spacing(gap));
        let processes = app.add_child(
            side,
            Button::new(tr("Prozesse"))
                .icon("utilities-system-monitor")
                .kind(ButtonKind::ToolToggle)
                .checked(true),
        );
        let performance = app.add_child(
            side,
            Button::new(tr("Leistung")).kind(ButtonKind::ToolToggle),
        );
        let main = app.add_child(body, Flex::column().spacing(gap));
        app.update_props(main, |p| p.flex = 1.);
        let top = app.add_child(main, Flex::row().spacing(gap));
        let mode = app.add_child(top, ComboBox::new(&modes()).width(gap * 17.).selected(0));
        let search = app.add_child(
            top,
            TextField::new("").placeholder(tr("Name, PID oder Befehl suchen")),
        );
        app.update_props(search, |p| p.flex = 1.);
        let end = app.add_child(top, Button::new(tr("Beenden")));
        let columns = titles()
            .into_iter()
            .zip([32., 11., 14., 16., 10., 15., 15.])
            .map(|(s, w)| Column::new(s, w * gap))
            .collect();
        let list = app.add_child(
            main,
            ListView::new(Rows::default())
                .placeholder(tr("Keine passenden Prozesse"))
                .tree(true)
                .columns(columns)
                .sorted(1, false),
        );
        app.update_props(list, |p| p.flex = 1.);
        let bottom = app.add_child(main, Flex::row().spacing(gap));
        let status = app.add_child(bottom, Label::new(""));
        app.update_props(status, |p| p.flex = 1.);
        let confirm = app.add_child(bottom, Button::new(tr("Sofort beenden")));
        let cancel = app.add_child(bottom, Button::new(tr("Abbrechen")));
        for id in [confirm, cancel] {
            app.update_props(id, |p| p.hidden = true)
        }
        let page = app.add_child(body, Performance::default());
        app.update_props(page, |p| {
            p.flex = 1.;
            p.hidden = true
        });
        app.set_root(root);
        Self {
            processes,
            performance,
            main,
            page,
            search,
            mode,
            list,
            end,
            status,
            confirm,
            cancel,
        }
    }
}
fn menu() -> Menu {
    let item = MenuItem::action;
    Menu::new(vec![
        item(tr("Beenden"), "end"),
        item(tr("Sofort beenden"), "kill"),
        MenuItem::separator(),
        item(tr("Anhalten"), "stop"),
        item(tr("Fortsetzen"), "continue"),
        MenuItem::submenu(
            tr("Priorität"),
            vec![
                item(tr("Hoch"), "high"),
                item(tr("Normal"), "normal"),
                item(tr("Niedrig"), "low"),
            ],
        ),
        MenuItem::separator(),
        item(tr("Im Ordner anzeigen"), "folder"),
        item(tr("Befehlszeile kopieren"), "copy"),
    ])
}
enum Work {
    Resources(u64),
    Read(Query, bool),
    Act(Key, String),
}
enum Reply {
    Resources(u64, Vec<performance::Reading>, Vec<f32>),
    Rows(u64, Rows),
    Done(Result<(), ControlError>),
}
fn act(key: Key, cmd: &str, store: &Store) -> Result<(), ControlError> {
    let Key::Process(pid, start) = key else {
        return Err(ControlError::InvalidArgument);
    };
    if !control::still_running(pid, start) {
        return Err(ControlError::NoSuchProcess { pid });
    }
    match cmd {
        "end" => control::send_signal(pid, Signal::Terminate),
        "kill" => control::send_signal(pid, Signal::Kill),
        "stop" => control::send_signal(pid, Signal::Stop),
        "continue" => control::send_signal(pid, Signal::Continue),
        "high" | "low" | "normal" => control::set_nice(
            pid,
            match cmd {
                "high" => -5,
                "low" => 10,
                _ => 0,
            },
        ),
        "folder" => {
            let path = std::fs::read_link(format!("/proc/{pid}/exe"))
                .map_err(|_| ControlError::PermissionDenied { pid })?;
            let mut c = Command {
                program: "pinkstar-files".into(),
                args: vec!["--select".into(), path.to_string_lossy().into_owned()],
                ..Default::default()
            };
            if let Some(v) = language::environment(store).get(language::VARIABLE) {
                c.env.push((language::VARIABLE.into(), v.into()))
            }
            spawn_detached(&c)
                .map(|_| ())
                .map_err(|_| ControlError::InvalidArgument)
        }
        _ => Err(ControlError::InvalidArgument),
    }
}
fn worker(rx: mpsc::Receiver<Work>, tx: pinkstar_kit::wayland::Sender<Reply>) {
    let base = BaseDirs::from_process();
    let store = Store::from_base(&base);
    let mut sampler = Sampler::new();
    let owners = OwnerCache::new();
    let mut index = AppIndex::load(&base, &language::environment(&store));
    let mut resolver = AppResolver::new(&index);
    for work in rx {
        let reply = match work {
            Work::Resources(rev) => {
                let s = sampler.sample_sections(Sections {
                    processes: true,
                    disks: true,
                    ..Sections::RESOURCES
                });
                Reply::Resources(
                    rev,
                    performance::readings(s),
                    s.cores.iter().map(|c| c.total).collect(),
                )
            }
            Work::Read(q, reload) => {
                if reload {
                    index = AppIndex::load(&base, &language::environment(&store))
                }
                if reload || index.reload_if_stale() {
                    resolver = AppResolver::new(&index)
                }
                let snap = sampler.sample_sections(Sections::PROCESSES);
                Reply::Rows(
                    q.revision,
                    model::rows(&snap.processes, &q, &owners, &resolver),
                )
            }
            Work::Act(id, cmd) => Reply::Done(act(id, &cmd, &store)),
        };
        if !tx.send(reply) {
            break;
        }
    }
}
struct Monitor {
    win: Window,
    w: Widgets,
    query: Query,
    tx: mpsc::Sender<Work>,
    timer: Option<SourceId>,
    active: bool,
    performance: bool,
    reading: bool,
    reload: bool,
    pending: Option<Key>,
    error: Option<ControlError>,
    last: Option<u64>,
}
impl Monitor {
    fn read(&mut self) {
        if self.active && !self.reading {
            self.reading = self
                .tx
                .send(if self.performance {
                    Work::Resources(self.query.revision)
                } else {
                    Work::Read(self.query.clone(), std::mem::take(&mut self.reload))
                })
                .is_ok();
        }
    }
    fn changed(&mut self) {
        self.query.revision += 1;
        self.read()
    }
    fn status(&self, app: &mut App) {
        let text = if let Some(Key::Process(pid, _)) = &self.pending {
            tr!("Prozess {pid} sofort beenden?", pid = pid)
        } else {
            match &self.error {
                Some(ControlError::PermissionDenied { .. }) => {
                    tr("Keine Berechtigung für diesen Prozess.")
                }
                Some(ControlError::NoSuchProcess { .. }) => tr("Der Prozess läuft nicht mehr."),
                Some(_) => tr("Aktion fehlgeschlagen."),
                None => "",
            }
            .into()
        };
        app.with_widget::<Label, _>(self.w.status, |l, cx| l.set_text(cx, &text));
        for id in [self.w.confirm, self.w.cancel] {
            app.update_props(id, |p| p.hidden = self.pending.is_none())
        }
    }
    fn labels(&mut self, rt: &mut Runtime) {
        rt.set_title(self.win, tr("Taskmanager"));
        let Some(app) = rt.ui(self.win) else { return };
        let w = &self.w;
        app.with_widget::<ComboBox, _>(w.mode, |b, cx| {
            b.set_items(cx, &modes(), Some(self.query.mode))
        });
        app.with_widget::<TextField, _>(w.search, |b, cx| {
            b.set_placeholder(cx, tr("Name, PID oder Befehl suchen"))
        });
        app.with_widget::<ListView, _>(w.list, |l, cx| {
            l.set_titles(cx, &titles());
            l.set_placeholder(cx, tr("Keine passenden Prozesse"))
        });
        for (id, s) in [
            (w.end, tr("Beenden")),
            (w.confirm, tr("Sofort beenden")),
            (w.cancel, tr("Abbrechen")),
            (w.performance, tr("Leistung")),
            (w.processes, tr("Prozesse")),
        ] {
            app.with_widget::<Button, _>(id, |b, cx| b.set_label(cx, s));
        }
        self.status(app);
        self.reload = true;
        self.changed()
    }
    fn reply(&mut self, rt: &mut Runtime, r: Reply) {
        let Some(app) = rt.ui(self.win) else { return };
        match r {
            Reply::Resources(rev, rows, cores) => {
                self.reading = false;
                if rev != self.query.revision {
                    self.read();
                    return;
                }
                app.with_widget::<Performance, _>(self.w.page, |p, cx| p.update(cx, rows, &cores));
            }
            Reply::Done(result) => {
                self.error = result.err();
                self.status(app);
                self.read()
            }
            Reply::Rows(rev, mut rows) => {
                self.reading = false;
                if self.query.revision != rev {
                    self.read();
                    return;
                }
                let hold = self.last == Some(rev)
                    && (app.hover() == Some(self.w.list) || app.popup_count() > 0);
                self.last = Some(rev);
                app.with_widget::<ListView, _>(self.w.list, |list, cx| {
                    let selected = list.current();
                    let Some(model) = list.model_mut::<Rows>() else {
                        return;
                    };
                    let key = selected.and_then(|i| model.0.get(i)).map(|r| r.id.clone());
                    if hold && !model.0.is_empty() {
                        let mut fresh: HashMap<_, _> =
                            rows.0.drain(..).map(|r| (r.id.clone(), r)).collect();
                        for r in &mut model.0 {
                            if let Some(new) = fresh.remove(&r.id) {
                                *r = new
                            }
                        }
                    } else {
                        *model = rows
                    }
                    let next = key.and_then(|k| model.0.iter().position(|r| r.id == k));
                    list.refresh(cx);
                    if next != selected {
                        list.restore_current(cx, next)
                    }
                });
            }
        }
    }
    fn row(&self, app: &mut App, i: Option<usize>) -> Option<Row> {
        app.with_widget::<ListView, _>(self.w.list, |l, _| {
            l.model_as::<Rows>()?
                .0
                .get(i.or_else(|| l.current())?)
                .cloned()
        })
        .flatten()
    }
    fn action(&mut self, rt: &mut Runtime, a: Action) {
        let Some(app) = rt.ui(self.win) else { return };
        if matches!(a.kind, ActionKind::Toggled(_))
            && [self.w.processes, self.w.performance].contains(&a.source)
        {
            self.performance = a.source == self.w.performance;
            for id in [self.w.processes, self.w.performance] {
                app.with_widget::<Button, _>(id, |b, cx| b.set_checked(cx, id == a.source));
            }
            app.update_props(self.w.main, |p| p.hidden = self.performance);
            app.update_props(self.w.page, |p| p.hidden = !self.performance);
            self.pending = None;
            self.status(app);
            self.changed();
            return;
        }
        if self.performance {
            return;
        }
        let cmd = match a.kind {
            ActionKind::TextChanged(text) if a.source == self.w.search => {
                self.query.filter.text = text;
                self.changed();
                return;
            }
            ActionKind::Selected(Some(i)) if a.source == self.w.mode => {
                self.query.mode = i;
                self.query.toggled.clear();
                self.changed();
                return;
            }
            ActionKind::Sorted { column, ascending } => {
                if let Some(k) = SORT.get(column) {
                    self.query.sort.key = *k;
                    self.query.sort.descending = !ascending;
                    self.changed()
                }
                return;
            }
            ActionKind::Expanded(i, _) | ActionKind::Activated(i) => {
                if let Some(r) = self.row(app, Some(i)) {
                    if !self.query.toggled.remove(&r.id) {
                        self.query.toggled.insert(r.id);
                    }
                    self.changed()
                }
                return;
            }
            ActionKind::ContextMenu { pos, row } => {
                if matches!(self.row(app, row).map(|r| r.id), Some(Key::Process(..))) {
                    app.open_popup(menu(), Placement::At(pos));
                }
                return;
            }
            ActionKind::Clicked if a.source == self.w.end => "end".into(),
            ActionKind::Clicked if a.source == self.w.cancel => "cancel".into(),
            ActionKind::Clicked if a.source == self.w.confirm => "confirm".into(),
            ActionKind::Menu(cmd) => cmd,
            _ => return,
        };
        self.error = None;
        if cmd == "cancel" {
            self.pending = None
        } else if cmd == "confirm" {
            if let Some(key) = self.pending.take() {
                let _ = self.tx.send(Work::Act(key, "kill".into()));
            }
        } else if let Some(row) = self
            .row(app, None)
            .filter(|r| matches!(r.id, Key::Process(..)))
        {
            self.pending = None;
            match cmd.as_str() {
                "copy" => {
                    app.with_widget::<ListView, _>(self.w.list, |_, cx| {
                        cx.set_clipboard(row.command)
                    });
                }
                "kill" => self.pending = Some(row.id),
                _ => {
                    let _ = self.tx.send(Work::Act(row.id, cmd));
                }
            }
        }
        self.status(app)
    }
}
type Shared = Rc<RefCell<Monitor>>;
fn visible(rt: &mut Runtime, state: &Shared, active: bool) {
    let mut m = state.borrow_mut();
    if m.active == active {
        return;
    }
    m.active = active;
    if let Some(id) = m.timer.take() {
        rt.remove_source(id)
    }
    if active {
        m.read();
        let handle = state.clone();
        let sec = Duration::from_secs(1);
        m.timer = rt
            .add_timer(sec, move |_| {
                handle.borrow_mut().read();
                Repeat::After(sec)
            })
            .ok();
    }
}
pub fn install(rt: &mut Runtime, store: Store, socket: Option<UnixDatagram>) -> Result<(), Error> {
    let mut desc = WindowDesc::toplevel(
        tr("Taskmanager"),
        "pinkstaros-sysmon",
        Size::new(1080., 640.),
    );
    desc.min_size = Some(Size::new(540., 320.));
    let mut widgets = None;
    let win = rt.open_window(desc, |a| widgets = Some(Widgets::build(a)))?;
    let (tx, rx) = mpsc::channel();
    let state = Rc::new(RefCell::new(Monitor {
        win,
        w: widgets.ok_or(Error::Missing("widgets"))?,
        query: Query::default(),
        tx,
        timer: None,
        active: false,
        performance: false,
        reading: false,
        reload: false,
        pending: None,
        error: None,
        last: None,
    }));
    let handler = state.clone();
    let out = rt.channel(move |rt, r| handler.borrow_mut().reply(rt, r))?;
    std::thread::Builder::new()
        .name("sampler".into())
        .spawn(move || worker(rx, out))
        .map_err(|e| Error::EventLoop(e.to_string()))?;
    let actions = state.clone();
    rt.on_action(win, move |rt, a| actions.borrow_mut().action(rt, a));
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
    fn process_keys() {
        let s = shortcuts();
        assert_eq!(
            s.command(&KeyEvent::press(Keysym::DELETE, Modifiers::NONE)),
            Some("end")
        );
        assert_eq!(
            s.command(&KeyEvent::press(Keysym::ESCAPE, Modifiers::NONE)),
            Some("cancel")
        );
        assert_eq!(
            s.command(&KeyEvent::press(Keysym::DELETE, Modifiers::CTRL)),
            None
        );
    }
    #[test]
    fn stale_pid_is_rejected() {
        assert_eq!(
            act(
                Key::Process(std::process::id(), u64::MAX),
                "normal",
                &Store::from_base(&BaseDirs::from_process())
            ),
            Err(ControlError::NoSuchProcess {
                pid: std::process::id()
            })
        );
    }
}
