// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Sorting, filtering, the process tree and per-group totals. All of it
//! works on index lists, so the snapshot itself is never reordered.

use std::{cmp::Ordering, collections::HashMap};

use pinkstar_files::OwnerCache;

use crate::{cgroup::Group, process::Process};

/// Column to sort by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SortKey {
    /// Process ID.
    Pid,
    /// Program name, case-insensitive.
    Name,
    /// User name.
    User,
    /// CPU usage.
    #[default]
    Cpu,
    /// Resident memory.
    Memory,
    /// Disk read rate.
    DiskRead,
    /// Disk write rate.
    DiskWrite,
    DiskTotal,
    State,
    /// Thread count.
    Threads,
    /// Nice value.
    Nice,
    /// Start time.
    Started,
    /// CPU time used so far.
    CpuTime,
    /// Command line.
    Command,
}

/// Sort column and direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SortSpec {
    /// Column.
    pub key: SortKey,
    /// Largest first. The natural default for numbers.
    pub descending: bool,
}

impl Default for SortSpec {
    fn default() -> Self {
        Self {
            key: SortKey::Cpu,
            descending: true,
        }
    }
}

fn cmp_f(a: f64, b: f64) -> Ordering {
    a.partial_cmp(&b).unwrap_or(Ordering::Equal)
}

/// Compares two processes; ties fall back to the PID so the order is stable
/// between samples.
pub fn compare(a: &Process, b: &Process, spec: SortSpec, owners: &OwnerCache) -> Ordering {
    let ord = match spec.key {
        SortKey::Pid => a.pid.cmp(&b.pid),
        SortKey::Name => {
            let (x, y) = (a.program(), b.program());
            x.bytes()
                .map(|c| c.to_ascii_lowercase())
                .cmp(y.bytes().map(|c| c.to_ascii_lowercase()))
        }
        SortKey::User => {
            if a.uid == b.uid {
                Ordering::Equal
            } else {
                owners.user(a.uid).cmp(&owners.user(b.uid))
            }
        }
        SortKey::Cpu => cmp_f(f64::from(a.cpu_percent), f64::from(b.cpu_percent)),
        SortKey::Memory => a.rss.cmp(&b.rss),
        SortKey::DiskRead => cmp_f(
            a.io.map_or(0.0, |i| i.read_per_sec),
            b.io.map_or(0.0, |i| i.read_per_sec),
        ),
        SortKey::DiskWrite => cmp_f(
            a.io.map_or(0.0, |i| i.write_per_sec),
            b.io.map_or(0.0, |i| i.write_per_sec),
        ),
        SortKey::DiskTotal => cmp_f(
            a.io.map_or(0., |i| i.read_per_sec + i.write_per_sec),
            b.io.map_or(0., |i| i.read_per_sec + i.write_per_sec),
        ),
        SortKey::State => a.state.cmp(&b.state),
        SortKey::Threads => a.threads.cmp(&b.threads),
        SortKey::Nice => a.nice.cmp(&b.nice),
        SortKey::CpuTime => a.cpu_time.cmp(&b.cpu_time),
        SortKey::Command => a.cmdline.cmp(&b.cmdline),
        SortKey::Started => a.start_ticks.cmp(&b.start_ticks),
    };
    let ord = if spec.descending { ord.reverse() } else { ord };
    ord.then(a.pid.cmp(&b.pid))
}

/// Which processes to show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    /// Case-insensitive text matched against name, command line, user name
    /// and PID. Empty matches everything.
    pub text: String,
    /// Only processes of this user.
    pub uid: Option<u32>,
    /// Hide kernel threads.
    pub hide_kernel: bool,
}

impl Filter {
    /// Whether `p` passes.
    pub fn matches(&self, p: &Process, owners: &OwnerCache) -> bool {
        if self.hide_kernel && p.kernel_thread {
            return false;
        }
        if self.uid.is_some_and(|u| u != p.uid) {
            return false;
        }
        let needle = self.text.trim();
        if needle.is_empty() {
            return true;
        }
        let needle = needle.to_lowercase();
        contains_ci(&p.name, &needle)
            || contains_ci(&p.cmdline, &needle)
            || p.pid.to_string() == needle
            || owners.user(p.uid).is_some_and(|u| contains_ci(&u, &needle))
    }
}

fn contains_ci(hay: &str, needle_lower: &str) -> bool {
    if hay.is_ascii() && needle_lower.is_ascii() {
        let h = hay.as_bytes();
        let n = needle_lower.as_bytes();
        n.is_empty()
            || h.windows(n.len())
                .any(|w| w.iter().zip(n).all(|(a, b)| a.to_ascii_lowercase() == *b))
    } else {
        hay.to_lowercase().contains(needle_lower)
    }
}

/// Indices of the processes that pass `filter`, sorted by `spec`. `out` is
/// cleared and reused.
pub fn sorted_indices(
    processes: &[Process],
    filter: &Filter,
    spec: SortSpec,
    owners: &OwnerCache,
    out: &mut Vec<usize>,
) {
    out.clear();
    out.extend((0..processes.len()).filter(|&i| filter.matches(&processes[i], owners)));
    out.sort_by(|&a, &b| compare(&processes[a], &processes[b], spec, owners));
}

/// One row of the tree view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TreeRow {
    /// Index into the process list.
    pub index: usize,
    /// Nesting depth, 0 for roots.
    pub depth: usize,
    /// Number of direct children shown below it.
    pub children: usize,
}

/// Builds the process tree in display order: every process below its
/// parent, siblings sorted by `spec`.
///
/// With a filter, a process that does not match is still shown when one of
/// its descendants matches, so the path to every hit stays visible.
/// Processes whose parent is not in the list are roots.
pub fn tree(
    processes: &[Process],
    filter: &Filter,
    spec: SortSpec,
    owners: &OwnerCache,
) -> Vec<TreeRow> {
    let index_of: HashMap<u32, usize> = processes
        .iter()
        .enumerate()
        .map(|(i, p)| (p.pid, i))
        .collect();
    let parent = |i: usize| -> Option<usize> {
        let pp = processes[i].ppid;
        (pp != processes[i].pid)
            .then(|| index_of.get(&pp).copied())
            .flatten()
    };
    let mut visible = vec![false; processes.len()];
    for i in 0..processes.len() {
        if visible[i] || !filter.matches(&processes[i], owners) {
            continue;
        }
        // Mark the hit and its ancestors; the step limit guards against a
        // cycle from PID reuse between reads.
        let mut cur = Some(i);
        let mut steps = 0;
        while let Some(c) = cur {
            if visible[c] && c != i || steps > processes.len() {
                break;
            }
            visible[c] = true;
            cur = parent(c);
            steps += 1;
        }
    }
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); processes.len()];
    let mut roots = Vec::new();
    for i in (0..processes.len()).filter(|&i| visible[i]) {
        match parent(i) {
            Some(p) if visible[p] => children[p].push(i),
            _ => roots.push(i),
        }
    }
    let sort = |v: &mut Vec<usize>| {
        v.sort_by(|&a, &b| compare(&processes[a], &processes[b], spec, owners));
    };
    sort(&mut roots);
    children.iter_mut().for_each(sort);

    let mut rows = Vec::with_capacity(processes.len());
    let mut emitted = vec![false; processes.len()];
    // Roots first; then anything a parent cycle (PID reuse between reads)
    // kept unreachable, so every visible process appears exactly once.
    let starts: Vec<usize> = roots
        .iter()
        .copied()
        .chain((0..processes.len()).filter(|&i| visible[i]))
        .collect();
    let mut stack: Vec<(usize, usize)> = Vec::new();
    for start in starts {
        if emitted[start] {
            continue;
        }
        stack.push((start, 0));
        while let Some((i, depth)) = stack.pop() {
            if std::mem::replace(&mut emitted[i], true) {
                continue;
            }
            rows.push(TreeRow {
                index: i,
                depth,
                children: children[i].len(),
            });
            stack.extend(children[i].iter().rev().map(|&c| (c, depth + 1)));
        }
    }
    rows
}

/// Totals of one group (application, service, session).
#[derive(Clone, Debug, PartialEq)]
pub struct GroupSummary {
    /// The group.
    pub group: Group,
    /// Indices of its processes.
    pub members: Vec<usize>,
    /// Sum of CPU usage (100 = one core).
    pub cpu_percent: f32,
    /// Sum of resident memory. Shared pages are counted per process, so
    /// this overestimates groups with many processes sharing libraries.
    pub rss: u64,
}

/// Groups processes by their cgroup classification; largest CPU first.
pub fn groups(processes: &[Process]) -> Vec<GroupSummary> {
    let mut map: HashMap<&Group, usize> = HashMap::new();
    let mut out: Vec<GroupSummary> = Vec::new();
    for (i, p) in processes.iter().enumerate() {
        let slot = *map.entry(&p.group).or_insert_with(|| {
            out.push(GroupSummary {
                group: p.group.clone(),
                members: Vec::new(),
                cpu_percent: 0.0,
                rss: 0,
            });
            out.len() - 1
        });
        let g = &mut out[slot];
        g.members.push(i);
        g.cpu_percent += p.cpu_percent;
        g.rss += p.rss;
    }
    out.sort_by(|a, b| {
        cmp_f(f64::from(b.cpu_percent), f64::from(a.cpu_percent)).then(b.rss.cmp(&a.rss))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: u32, ppid: u32, name: &str, cpu: f32, rss: u64) -> Process {
        Process {
            pid,
            ppid,
            name: name.into(),
            cpu_percent: cpu,
            rss,
            ..Default::default()
        }
    }

    fn sample() -> Vec<Process> {
        vec![
            p(1, 0, "systemd", 0.1, 10),
            p(2, 0, "kthreadd", 0.0, 0),
            p(10, 1, "bash", 1.0, 5),
            p(11, 10, "vim", 5.0, 50),
            p(12, 10, "Make", 3.0, 20),
            p(13, 2, "kworker", 0.5, 0),
            p(20, 99, "orphan", 0.0, 1),
        ]
    }

    #[test]
    fn sorting() {
        let ps = sample();
        let owners = OwnerCache::new();
        let mut idx = Vec::new();
        sorted_indices(
            &ps,
            &Filter::default(),
            SortSpec::default(),
            &owners,
            &mut idx,
        );
        assert_eq!(ps[idx[0]].name, "vim");
        assert_eq!(ps[idx[1]].name, "Make");
        let spec = SortSpec {
            key: SortKey::Name,
            descending: false,
        };
        sorted_indices(&ps, &Filter::default(), spec, &owners, &mut idx);
        let names: Vec<_> = idx.iter().map(|&i| ps[i].name.as_str()).collect();
        assert_eq!(
            names,
            ["bash", "kthreadd", "kworker", "Make", "orphan", "systemd", "vim"]
        );
        let spec = SortSpec {
            key: SortKey::Memory,
            descending: false,
        };
        sorted_indices(&ps, &Filter::default(), spec, &owners, &mut idx);
        // Equal memory sorts by PID.
        assert_eq!(&idx[..2], &[1, 5]);
    }

    #[test]
    fn filtering() {
        let mut ps = sample();
        ps[5].kernel_thread = true;
        ps[3].cmdline = "/usr/bin/vim notes.TXT".into();
        let owners = OwnerCache::new();
        let f = Filter {
            text: "txt".into(),
            ..Default::default()
        };
        assert!(f.matches(&ps[3], &owners));
        assert!(!f.matches(&ps[2], &owners));
        let f = Filter {
            text: "12".into(),
            ..Default::default()
        };
        assert!(f.matches(&ps[4], &owners));
        let f = Filter {
            hide_kernel: true,
            ..Default::default()
        };
        assert!(!f.matches(&ps[5], &owners));
        let f = Filter {
            uid: Some(1000),
            ..Default::default()
        };
        assert!(!f.matches(&ps[0], &owners));
        assert!(contains_ci("Grüße", "grü"));
    }

    #[test]
    fn tree_order() {
        let ps = sample();
        let owners = OwnerCache::new();
        let spec = SortSpec {
            key: SortKey::Pid,
            descending: false,
        };
        let rows = tree(&ps, &Filter::default(), spec, &owners);
        let shown: Vec<_> = rows.iter().map(|r| (ps[r.index].pid, r.depth)).collect();
        assert_eq!(
            shown,
            [(1, 0), (10, 1), (11, 2), (12, 2), (2, 0), (13, 1), (20, 0)]
        );
        assert_eq!(rows[1].children, 2);

        let f = Filter {
            text: "vim".into(),
            ..Default::default()
        };
        let rows = tree(&ps, &f, spec, &owners);
        let shown: Vec<_> = rows.iter().map(|r| ps[r.index].pid).collect();
        assert_eq!(shown, [1, 10, 11]);
    }

    #[test]
    fn tree_survives_cycles() {
        let ps = vec![p(5, 6, "a", 0.0, 0), p(6, 5, "b", 0.0, 0)];
        let rows = tree(
            &ps,
            &Filter::default(),
            SortSpec::default(),
            &OwnerCache::new(),
        );
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn group_totals() {
        let mut ps = sample();
        let app = Group::App {
            app_id: "org.example.Editor".into(),
            unit: "app-org.example.Editor-1.scope".into(),
        };
        ps[3].group = app.clone();
        ps[4].group = app.clone();
        let g = groups(&ps);
        assert_eq!(g[0].group, app);
        assert_eq!(g[0].members, [3, 4]);
        assert!((g[0].cpu_percent - 8.0).abs() < 1e-6);
        assert_eq!(g[0].rss, 70);
    }
}
