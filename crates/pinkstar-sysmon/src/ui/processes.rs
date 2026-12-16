// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The rows about processes: by program, by user and one by one.

use pinkstar_i18n::{mark, tr};
use pinkstar_sysmon::{
    view::{self, Filter, SortKey, SortSpec},
    AppResolver, OwnerCache, Process, ProcessState, Snapshot,
};
use std::collections::{BTreeMap, HashMap, HashSet};

use super::table::{bytes, clock, percent, Key, Query, Row, Rows};

/// What the rows are made of.
pub struct Source<'a> {
    pub snapshot: &'a Snapshot,
    pub owners: &'a OwnerCache,
    pub apps: &'a AppResolver,
    /// Processes with windows; `None` if the compositor does not tell.
    pub windows: Option<&'a HashSet<u32>>,
}

/// Users below this are services.
const FIRST_USER: u32 = 1000;

fn state(s: ProcessState) -> &'static str {
    use ProcessState::*;
    tr(match s {
        Running => mark("Läuft"),
        Sleeping => mark("Schläft"),
        DiskSleep => mark("Wartet auf E/A"),
        Stopped => mark("Angehalten"),
        Traced => mark("Verfolgt"),
        Zombie => mark("Zombie"),
        Dead => mark("Beendet"),
        Idle => mark("Leerlauf"),
        Other => mark("Unbekannt"),
    })
}

/// The state as far as it is out of the ordinary.
fn trouble(s: ProcessState) -> &'static str {
    match s {
        ProcessState::Stopped | ProcessState::Traced | ProcessState::Zombie => state(s),
        _ => "",
    }
}

fn spec(keys: &[Option<SortKey>], (column, ascending): (usize, bool)) -> SortSpec {
    SortSpec {
        key: keys.get(column).copied().flatten().unwrap_or_default(),
        descending: !ascending,
    }
}

impl Source<'_> {
    fn cores(&self) -> f64 {
        self.snapshot.core_count.max(1) as f64
    }

    fn rate(p: &Process) -> Option<f64> {
        p.io.map(|io| io.read_per_sec + io.write_per_sec)
    }

    /// CPU, memory and disk as text and heat. Shares are told of the whole
    /// machine, so that all of them together make 100 %.
    fn load(&self, p: &Process) -> ([String; 3], [f32; 3]) {
        let rate = Self::rate(p);
        let total = self.snapshot.memory.total.max(1) as f32;
        let warm = |share: f32| share.clamp(0., 1.).sqrt();
        (
            [
                percent(f64::from(p.cpu_percent) / self.cores()),
                bytes(p.rss as f64),
                rate.map_or_else(|| "–".into(), |n| format!("{}/s", bytes(n))),
            ],
            [
                // A single busy core is worth noticing.
                warm(p.cpu_percent / 100.),
                warm(p.rss as f32 / total * 2.),
                warm(rate.unwrap_or_default() as f32 / 1e8),
            ],
        )
    }

    /// The nearest process from `p` upwards that has a window.
    fn windowed(&self, p: &Process, by_pid: &HashMap<u32, usize>) -> Option<usize> {
        let windows = self.windows?;
        let mut pid = p.pid;
        for _ in 0..64 {
            let i = *by_pid.get(&pid)?;
            if windows.contains(&pid) {
                return Some(i);
            }
            pid = self.snapshot.processes[i].ppid;
        }
        None
    }
}

/// Processes that belong together.
struct Group {
    title: String,
    icon: Option<String>,
    section: u8,
    total: Process,
    members: Vec<usize>,
}

fn add(total: &mut Process, p: &Process) {
    total.cpu_percent += p.cpu_percent;
    total.rss += p.rss;
    if trouble(total.state).is_empty() {
        total.state = p.state;
    }
    if let Some(io) = p.io {
        let t = total.io.get_or_insert_default();
        t.read_per_sec += io.read_per_sec;
        t.write_per_sec += io.write_per_sec;
    }
}

const BY_PROGRAM: [Option<SortKey>; 5] = [
    Some(SortKey::Name),
    Some(SortKey::State),
    Some(SortKey::Cpu),
    Some(SortKey::Memory),
    Some(SortKey::DiskTotal),
];

fn gather(s: &Source<'_>) -> BTreeMap<String, Group> {
    let all = &s.snapshot.processes;
    let by_pid: HashMap<u32, usize> = all.iter().enumerate().map(|(i, p)| (p.pid, i)).collect();
    let mut groups: BTreeMap<String, Group> = BTreeMap::new();
    for (i, p) in all.iter().enumerate() {
        let window = s.windowed(p, &by_pid);
        // Helpers without a name of their own count to the program with
        // the window they were started from.
        let app = s
            .apps
            .resolve(p)
            .or_else(|| s.apps.resolve(&all[window?]).filter(|_| !p.kernel_thread));
        let (key, title, icon) = if p.kernel_thread {
            ("2kernel".to_owned(), tr("Kernel").to_owned(), None)
        } else if let Some(app) = app {
            (
                format!("0{}", app.desktop_id),
                app.name.clone(),
                app.icon.clone(),
            )
        } else {
            let name = all[window.unwrap_or(i)].program().to_owned();
            (format!("1{name}"), name, None)
        };
        let shown = window.is_some() || (s.windows.is_none() && key.starts_with('0'));
        let section = if shown {
            0
        } else if p.uid >= FIRST_USER && !p.kernel_thread {
            1
        } else {
            2
        };
        let g = groups.entry(key).or_insert_with(|| Group {
            title,
            icon,
            section,
            total: Process::default(),
            members: Vec::new(),
        });
        g.section = g.section.min(section);
        add(&mut g.total, p);
        g.members.push(i);
    }
    for g in groups.values_mut() {
        g.total.name.clone_from(&g.title);
    }
    groups
}

fn process_row(s: &Source<'_>, p: &Process, depth: usize) -> Row {
    let (text, heat) = s.load(p);
    let [cpu, memory, disk] = text;
    let mut row = Row::new(
        Key::Process(p.pid, p.start_ticks),
        vec![
            p.program().into(),
            trouble(p.state).into(),
            cpu,
            memory,
            disk,
        ],
    );
    row.heat = vec![0., 0., heat[0], heat[1], heat[2]];
    row.depth = depth;
    row.command.clone_from(&p.cmdline);
    row.members = vec![(p.pid, p.start_ticks)];
    row
}

/// Programs with windows first, then what runs without one.
pub fn by_program(s: &Source<'_>, q: &Query) -> Rows {
    let all = &s.snapshot.processes;
    let filter = Filter {
        text: q.text.clone(),
        ..Filter::default()
    };
    let needle = q.text.trim().to_lowercase();
    let order = spec(&BY_PROGRAM, q.sorting());
    let mut groups: Vec<(String, Group)> = gather(s)
        .into_iter()
        .filter_map(|(key, mut g)| {
            if !g.title.to_lowercase().contains(&needle) {
                g.members.retain(|&i| filter.matches(&all[i], s.owners));
            }
            (!g.members.is_empty()).then_some((key, g))
        })
        .collect();
    groups.sort_by(|a, b| view::compare(&a.1.total, &b.1.total, order, s.owners));
    let mut rows = Vec::new();
    for (section, title) in [
        tr("Programme"),
        tr("Hintergrundprozesse"),
        tr("Systemprozesse"),
    ]
    .into_iter()
    .enumerate()
    {
        let section = section as u8;
        let here: Vec<_> = groups
            .iter()
            .filter(|(_, g)| g.section == section)
            .collect();
        if here.is_empty() {
            continue;
        }
        let id = Key::Section(section);
        let open = !q.toggled.contains(&id) || !needle.is_empty();
        let mut head = Row::new(id, vec![format!("{title} ({})", here.len())]);
        head.open = Some(open);
        rows.push(head);
        if !open {
            continue;
        }
        for (key, g) in here {
            let mut row = process_row(s, &g.total, 1);
            row.id = Key::Group(key.clone());
            row.count = g.members.len();
            row.icon = g
                .icon
                .clone()
                .or_else(|| Some("application-x-executable".into()));
            row.members = g
                .members
                .iter()
                .map(|&i| (all[i].pid, all[i].start_ticks))
                .collect();
            row.cells[0].clone_from(&g.title);
            if let [only] = g.members[..] {
                row.command.clone_from(&all[only].cmdline);
                rows.push(row);
                continue;
            }
            row.cells[0] += &format!(" ({})", g.members.len());
            let open = q.toggled.contains(&row.id);
            row.open = Some(open);
            rows.push(row);
            if open {
                let mut members = g.members.clone();
                members.sort_by(|&a, &b| view::compare(&all[a], &all[b], order, s.owners));
                rows.extend(members.iter().map(|&i| process_row(s, &all[i], 2)));
            }
        }
    }
    Rows(rows)
}

const BY_USER: [Option<SortKey>; 4] = [
    Some(SortKey::Name),
    Some(SortKey::Cpu),
    Some(SortKey::Memory),
    Some(SortKey::DiskTotal),
];

fn user_name(s: &Source<'_>, uid: u32) -> String {
    s.owners
        .user(uid)
        .map_or_else(|| uid.to_string(), |u| u.to_string())
}

/// Everybody who has something running.
pub fn by_user(s: &Source<'_>, q: &Query) -> Rows {
    let all = &s.snapshot.processes;
    let filter = Filter {
        text: q.text.clone(),
        ..Filter::default()
    };
    let order = spec(&BY_USER, q.sorting());
    let mut users: BTreeMap<u32, (Process, Vec<usize>)> = BTreeMap::new();
    for (i, p) in all.iter().enumerate() {
        if filter.matches(p, s.owners) {
            let (total, members) = users.entry(p.uid).or_default();
            total.name = user_name(s, p.uid);
            add(total, p);
            members.push(i);
        }
    }
    let mut users: Vec<_> = users.into_iter().collect();
    users.sort_by(|a, b| view::compare(&a.1 .0, &b.1 .0, order, s.owners));
    let mut rows = Vec::new();
    let strip = |mut row: Row| {
        // The state has no column here.
        row.cells.remove(1);
        row.heat.remove(1);
        row
    };
    for (uid, (total, mut members)) in users {
        let mut row = strip(process_row(s, &total, 0));
        row.id = Key::User(uid);
        row.icon = Some(
            if uid >= FIRST_USER {
                "avatar-default"
            } else {
                "applications-system"
            }
            .into(),
        );
        row.cells[0] = format!("{} ({})", total.name, members.len());
        row.count = members.len();
        row.members.clear();
        let open = q.toggled.contains(&row.id);
        row.open = Some(open);
        rows.push(row);
        if open {
            members.sort_by(|&a, &b| view::compare(&all[a], &all[b], order, s.owners));
            rows.extend(members.iter().map(|&i| strip(process_row(s, &all[i], 1))));
        }
    }
    Rows(rows)
}

const IN_DETAIL: [Option<SortKey>; 10] = [
    Some(SortKey::Name),
    Some(SortKey::Pid),
    Some(SortKey::State),
    Some(SortKey::User),
    Some(SortKey::Cpu),
    Some(SortKey::CpuTime),
    Some(SortKey::Memory),
    Some(SortKey::Threads),
    Some(SortKey::Nice),
    Some(SortKey::Command),
];

/// Every process for itself, flat or below its parent.
pub fn in_detail(s: &Source<'_>, q: &Query) -> Rows {
    let all = &s.snapshot.processes;
    let filter = Filter {
        text: q.text.clone(),
        uid: None,
        hide_kernel: !q.kernel,
    };
    let order = spec(&IN_DETAIL, q.sorting());
    let row = |p: &Process| {
        let mut row = process_row(s, p, 0);
        let [_, _, cpu, memory, _] =
            <[String; 5]>::try_from(std::mem::take(&mut row.cells)).unwrap_or_default();
        row.heat = vec![0., 0., 0., 0., row.heat[2], 0., row.heat[3]];
        row.cells = vec![
            p.program().into(),
            p.pid.to_string(),
            state(p.state).into(),
            user_name(s, p.uid),
            cpu,
            clock(p.cpu_time.as_secs()),
            memory,
            p.threads.to_string(),
            p.nice.to_string(),
            p.cmdline.clone(),
        ];
        row.icon = s.apps.resolve(p).and_then(|a| a.icon.clone());
        row.icon
            .get_or_insert_with(|| "application-x-executable".into());
        row
    };
    if !q.tree {
        let mut order_of = Vec::new();
        view::sorted_indices(all, &filter, order, s.owners, &mut order_of);
        return Rows(order_of.into_iter().map(|i| row(&all[i])).collect());
    }
    let mut rows = Vec::new();
    let mut skip = None;
    for t in view::tree(all, &filter, order, s.owners) {
        if skip.is_some_and(|d| t.depth > d) {
            continue;
        }
        skip = None;
        let mut r = row(&all[t.index]);
        r.depth = t.depth;
        if t.children > 0 {
            let open = !q.toggled.contains(&r.id);
            r.open = Some(open);
            if !open {
                skip = Some(t.depth);
            }
        }
        rows.push(r);
    }
    Rows(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::table::Page;
    use pinkstar_xdg::DesktopEntry;
    use std::path::Path;

    #[allow(clippy::field_reassign_with_default)] // it has private fields
    fn process(pid: u32, ppid: u32, name: &str) -> Process {
        let mut p = Process::default();
        p.pid = pid;
        p.ppid = ppid;
        p.name = name.into();
        p.uid = 1000;
        p.cpu_percent = 100.;
        p
    }

    fn apps() -> AppResolver {
        let entry = |id: &str, name: &str, exec: &str| {
            let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\n");
            let mut e = DesktopEntry::parse(text.as_bytes(), Path::new(id), None)
                .unwrap_or_else(|e| panic!("{e:?}"));
            e.id = Some(id.into());
            e
        };
        AppResolver::from_entries(&[
            entry("komet.desktop", "Komet", "komet"),
            entry("mzed.desktop", "MoritzEdit", "mzed"),
        ])
    }

    fn snapshot() -> Snapshot {
        Snapshot {
            core_count: 8,
            processes: vec![
                process(1, 0, "systemd"),
                process(10, 1, "komet"),
                process(11, 10, "bash"),
                process(12, 1, "mzed"),
            ],
            ..Snapshot::default()
        }
    }

    fn names(rows: &Rows) -> Vec<&str> {
        rows.0.iter().map(|r| r.cells[0].as_str()).collect()
    }

    #[test]
    fn only_programs_with_windows_are_programs() {
        pinkstar_i18n::set_language(pinkstar_i18n::Language::German);
        let (snapshot, owners, apps) = (snapshot(), OwnerCache::new(), apps());
        let windows = HashSet::from([10]);
        let s = Source {
            snapshot: &snapshot,
            owners: &owners,
            apps: &apps,
            windows: Some(&windows),
        };
        let q = Query {
            sort: [(0, true); 5],
            ..Query::default()
        };
        let rows = by_program(&s, &q);
        // The shell counts to the terminal it runs in; the editor whose
        // terminal is gone does not pass for an open program.
        assert_eq!(
            names(&rows),
            [
                "Programme (1)",
                "Komet (2)",
                "Hintergrundprozesse (2)",
                "MoritzEdit",
                "systemd"
            ]
        );
        assert_eq!(rows.0[1].members.len(), 2);
        // One of eight busy cores.
        assert_eq!(rows.0[3].cells[2], percent(12.5));
        assert!(rows.0[3].heat[2] > 0.9);

        let q = Query {
            text: "bash".into(),
            ..q
        };
        assert_eq!(
            names(&by_program(&s, &q)),
            ["Programme (1)", "Komet"],
            "a hit among the members shows the program"
        );
    }

    #[test]
    fn details_and_users_fill_their_columns() {
        let (snapshot, owners, apps) = (snapshot(), OwnerCache::new(), apps());
        let s = Source {
            snapshot: &snapshot,
            owners: &owners,
            apps: &apps,
            windows: None,
        };
        let mut q = Query {
            page: Page::Details,
            ..Query::default()
        };
        let rows = in_detail(&s, &q);
        assert_eq!(rows.0.len(), 4);
        assert!(rows.0.iter().all(|r| r.cells.len() == IN_DETAIL.len()));
        q.tree = true;
        let rows = in_detail(&s, &q);
        assert_eq!(rows.0.iter().map(|r| r.depth).max(), Some(2));
        q.page = Page::Users;
        let rows = by_user(&s, &q);
        assert_eq!(rows.0.len(), 1);
        assert_eq!(rows.0[0].cells.len(), BY_USER.len());
    }
}
