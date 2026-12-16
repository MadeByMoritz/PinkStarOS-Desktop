// SPDX-License-Identifier: LicenseRef-MOL-1.0
use pinkstar_i18n::{language, tr, Language};
use pinkstar_kit::widgets::ListModel;
use pinkstar_sysmon::{
    view::{self, Filter, SortKey, SortSpec},
    AppResolver, OwnerCache, Process, ProcessState,
};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashSet},
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    Process(u32, u64),
    App(String),
    Section(bool),
}
#[derive(Clone, Default)]
pub struct Query {
    pub mode: usize,
    pub filter: Filter,
    pub sort: SortSpec,
    pub toggled: HashSet<Key>,
    pub revision: u64,
}
#[derive(Clone)]
pub struct Row {
    pub id: Key,
    pub cells: [String; 7],
    pub command: String,
    icon: Option<String>,
    depth: usize,
    open: Option<bool>,
    heat: [f32; 3],
}
#[derive(Default)]
pub struct Rows(pub Vec<Row>);
impl ListModel for Rows {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn text(&self, i: usize, c: usize) -> Cow<'_, str> {
        Cow::Borrowed(&self.0[i].cells[c])
    }
    fn icon(&self, i: usize) -> Option<&str> {
        self.0[i].icon.as_deref()
    }
    fn depth(&self, i: usize) -> usize {
        self.0[i].depth
    }
    fn expander(&self, i: usize) -> Option<bool> {
        self.0[i].open
    }
    fn emphasis(&self, i: usize, c: usize) -> f32 {
        self.0[i]
            .heat
            .get(c.wrapping_sub(1))
            .copied()
            .unwrap_or_default()
    }
}

pub fn decimal(n: f64) -> String {
    let s = format!("{n:.1}");
    if language() == Language::German {
        s.replace('.', ",")
    } else {
        s
    }
}
pub fn bytes(n: f64) -> String {
    let mut value = n;
    let mut unit = "B";
    for u in ["kB", "MB", "GB", "TB"] {
        if value < 1000. {
            break;
        }
        value /= 1000.;
        unit = u;
    }
    format!("{} {unit}", decimal(value))
}
fn status(s: ProcessState) -> &'static str {
    use ProcessState::*;
    match s {
        Running => tr("Läuft"),
        Sleeping => tr("Schläft"),
        DiskSleep => tr("Wartet auf E/A"),
        Stopped => tr("Angehalten"),
        Traced => tr("Verfolgt"),
        Zombie => tr("Zombie"),
        Dead => tr("Beendet"),
        Idle => tr("Leerlauf"),
        Other => tr("Unbekannt"),
    }
}
pub const SORT: [SortKey; 7] = [
    SortKey::Name,
    SortKey::Cpu,
    SortKey::Memory,
    SortKey::DiskTotal,
    SortKey::Pid,
    SortKey::User,
    SortKey::State,
];
fn usage(p: &Process, owners: &OwnerCache) -> Row {
    let rate = p.io.map(|io| io.read_per_sec + io.write_per_sec);
    Row {
        id: Key::Process(p.pid, p.start_ticks),
        cells: [
            p.program().into(),
            format!("{} %", decimal(p.cpu_percent.into())),
            bytes(p.rss as f64),
            rate.map_or_else(|| "—".into(), |n| format!("{}/s", bytes(n))),
            p.pid.to_string(),
            owners
                .user(p.uid)
                .map_or_else(|| p.uid.to_string(), |u| u.to_string()),
            status(p.state).into(),
        ],
        command: p.cmdline.clone(),
        icon: None,
        depth: 0,
        open: None,
        heat: [
            p.cpu_percent / 100.,
            p.rss as f32 / 1e9,
            rate.unwrap_or_default() as f32 / 1e8,
        ],
    }
}
pub fn rows(all: &[Process], q: &Query, owners: &OwnerCache, apps: &AppResolver) -> Rows {
    let mut result = Vec::new();
    if q.mode == 1 {
        let mut skip = None;
        for t in view::tree(all, &q.filter, q.sort, owners) {
            if skip.is_some_and(|d| t.depth > d) {
                continue;
            }
            skip = None;
            let p = &all[t.index];
            let mut row = usage(p, owners);
            row.depth = t.depth;
            row.icon = apps.resolve(p).and_then(|a| a.icon.clone());
            if t.children > 0 {
                let expanded = !q.toggled.contains(&row.id);
                row.open = Some(expanded);
                if !expanded {
                    skip = Some(t.depth)
                }
            }
            result.push(row)
        }
        return Rows(result);
    }
    let mut order = Vec::new();
    view::sorted_indices(all, &q.filter, q.sort, owners, &mut order);
    if q.mode == 2 {
        return Rows(
            order
                .into_iter()
                .map(|i| {
                    let p = &all[i];
                    let mut r = usage(p, owners);
                    r.icon = apps.resolve(p).and_then(|a| a.icon.clone());
                    r
                })
                .collect(),
        );
    }
    let mut groups = BTreeMap::new();
    let mut background = Vec::new();
    for i in order {
        let p = &all[i];
        if let Some(app) = apps.resolve(p) {
            let entry = groups
                .entry(app.desktop_id.clone())
                .or_insert_with(|| (app, Vec::new()));
            entry.1.push(p)
        } else {
            background.push(p)
        }
    }
    let mut grouped = Vec::new();
    for (_, (app, members)) in groups {
        let mut total = Process::default();
        total.name = app.name.clone();
        for p in &members {
            total.cpu_percent += p.cpu_percent;
            total.rss += p.rss;
            if let Some(io) = p.io {
                let t = total.io.get_or_insert_default();
                t.read_per_sec += io.read_per_sec;
                t.write_per_sec += io.write_per_sec;
            }
        }
        grouped.push((total, app, members))
    }
    grouped.sort_by(|a, b| view::compare(&a.0, &b.0, q.sort, owners));
    for apps_section in [true, false] {
        let id = Key::Section(apps_section);
        let open = !q.toggled.contains(&id);
        let mut cells: [String; 7] = Default::default();
        let title = if apps_section {
            tr("Programme")
        } else {
            tr("Hintergrund")
        };
        let count = if apps_section {
            grouped.len()
        } else {
            background.len()
        };
        cells[0] = format!("{title} ({count})");
        result.push(Row {
            id,
            cells,
            command: String::new(),
            icon: None,
            depth: 0,
            open: Some(open),
            heat: [0.; 3],
        });
        if !open {
            continue;
        }
        if apps_section {
            for (total, app, members) in &grouped {
                let mut r = usage(total, owners);
                r.id = Key::App(app.desktop_id.clone());
                r.cells[0] = format!("{} ({})", app.name, members.len());
                for cell in &mut r.cells[4..] {
                    cell.clear()
                }
                r.icon = app.icon.clone();
                r.depth = 1;
                let expanded = q.toggled.contains(&r.id) || !q.filter.text.is_empty();
                r.open = Some(expanded);
                result.push(r);
                if expanded {
                    for p in members {
                        let mut child = usage(p, owners);
                        child.depth = 2;
                        result.push(child)
                    }
                }
            }
        } else {
            for p in &background {
                let mut r = usage(p, owners);
                r.depth = 1;
                result.push(r)
            }
        }
    }
    Rows(result)
}
