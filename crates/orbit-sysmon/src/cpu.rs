// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! CPU times from `/proc/stat` and the usage between two samples.

use crate::parse::{fields, lines, u64_of};

/// Cumulative CPU time of one line of `/proc/stat`, in clock ticks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CpuTimes {
    /// Normal processes in user mode, including guest time.
    pub user: u64,
    /// Niced processes in user mode.
    pub nice: u64,
    /// Kernel mode.
    pub system: u64,
    /// Idle.
    pub idle: u64,
    /// Waiting for I/O (counted as idle).
    pub iowait: u64,
    /// Hardware interrupts.
    pub irq: u64,
    /// Software interrupts.
    pub softirq: u64,
    /// Time stolen by the hypervisor.
    pub steal: u64,
}

impl CpuTimes {
    /// Parses the numbers after the `cpu`/`cpuN` label. Missing trailing
    /// columns (older kernels) count as zero. `guest` and `guest_nice` are
    /// already part of `user` and `nice` and are skipped.
    pub(crate) fn parse<'a>(mut cols: impl Iterator<Item = &'a [u8]>) -> Option<Self> {
        let mut next = || cols.next().map_or(Some(0), u64_of);
        Some(Self {
            user: next()?,
            nice: next()?,
            system: next()?,
            idle: next()?,
            iowait: next()?,
            irq: next()?,
            softirq: next()?,
            steal: next()?,
        })
    }

    fn idle_all(&self) -> u64 {
        self.idle + self.iowait
    }

    /// All ticks, busy and idle.
    pub fn total(&self) -> u64 {
        self.user + self.nice + self.system + self.idle_all() + self.irq + self.softirq + self.steal
    }
}

/// Usage between two samples, each in percent (0 to 100).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CpuUsage {
    /// Everything but idle and I/O wait.
    pub total: f32,
    /// User mode including nice.
    pub user: f32,
    /// Kernel mode including interrupts.
    pub system: f32,
    /// Waiting for I/O.
    pub iowait: f32,
    /// Stolen by the hypervisor.
    pub steal: f32,
}

impl CpuUsage {
    /// Usage between `old` and `new`. A counter going backwards (CPU hotplug
    /// resets it) yields zero instead of nonsense.
    pub fn between(old: &CpuTimes, new: &CpuTimes) -> Self {
        let total = new.total().saturating_sub(old.total());
        if total == 0 || new.total() < old.total() {
            return Self::default();
        }
        let pct = |a: u64, b: u64| (a.saturating_sub(b) as f64 * 100.0 / total as f64) as f32;
        let idle = pct(new.idle_all(), old.idle_all());
        Self {
            total: (100.0 - idle).clamp(0.0, 100.0),
            user: pct(new.user + new.nice, old.user + old.nice),
            system: pct(
                new.system + new.irq + new.softirq,
                old.system + old.irq + old.softirq,
            ),
            iowait: pct(new.iowait, old.iowait),
            steal: pct(new.steal, old.steal),
        }
    }
}

/// The parsed parts of `/proc/stat` the monitor needs.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Stat {
    pub(crate) all: CpuTimes,
    /// Per core, indexed by the number in `cpuN`. Offline cores keep their
    /// slot with zero times so indices stay stable.
    pub(crate) cores: Vec<CpuTimes>,
    pub(crate) boot_time: u64,
    pub(crate) running: u32,
    pub(crate) context_switches: u64,
}

impl Stat {
    /// Parses `buf` into `self`, reusing the core vector.
    pub(crate) fn parse_into(&mut self, buf: &[u8]) {
        self.cores.iter_mut().for_each(|c| *c = CpuTimes::default());
        for line in lines(buf) {
            let mut cols = fields(line);
            let Some(label) = cols.next() else { continue };
            if label == b"cpu" {
                if let Some(t) = CpuTimes::parse(cols) {
                    self.all = t;
                }
            } else if let Some(n) = label.strip_prefix(b"cpu") {
                let (Some(n), Some(t)) = (u64_of(n), CpuTimes::parse(cols)) else {
                    continue;
                };
                let Ok(n) = usize::try_from(n) else { continue };
                if n >= 4096 {
                    continue;
                }
                if self.cores.len() <= n {
                    self.cores.resize(n + 1, CpuTimes::default());
                }
                self.cores[n] = t;
            } else if label == b"btime" {
                self.boot_time = cols.next().and_then(u64_of).unwrap_or(0);
            } else if label == b"procs_running" {
                self.running = cols
                    .next()
                    .and_then(u64_of)
                    .and_then(|v| u32::try_from(v).ok())
                    .unwrap_or(0);
            } else if label == b"ctxt" {
                self.context_switches = cols.next().and_then(u64_of).unwrap_or(0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAT: &[u8] = b"cpu  100 0 50 800 50 0 0 0 0 0\n\
cpu0 50 0 25 400 25 0 0 0 0 0\n\
cpu1 50 0 25 400 25 0 0 0 0 0\n\
intr 1 2 3\nctxt 999\nbtime 1700000000\nprocesses 50\nprocs_running 3\nprocs_blocked 0\n";

    #[test]
    fn parses_stat() {
        let mut s = Stat::default();
        s.parse_into(STAT);
        assert_eq!(s.all.user, 100);
        assert_eq!(s.all.total(), 1000);
        assert_eq!(s.cores.len(), 2);
        assert_eq!(s.boot_time, 1_700_000_000);
        assert_eq!(s.running, 3);
        assert_eq!(s.context_switches, 999);
    }

    #[test]
    fn short_lines_are_padded() {
        let t = CpuTimes::parse(fields(b"1 2 3 4")).unwrap_or_default();
        assert_eq!(t.idle, 4);
        assert_eq!(t.steal, 0);
        assert!(CpuTimes::parse(fields(b"1 x 3")).is_none());
    }

    #[test]
    fn usage_between_samples() {
        let a = CpuTimes {
            user: 100,
            idle: 900,
            ..Default::default()
        };
        let b = CpuTimes {
            user: 150,
            system: 25,
            idle: 1000,
            iowait: 25,
            ..Default::default()
        };
        let u = CpuUsage::between(&a, &b);
        // 200 ticks: 50 user, 25 system, 100 idle, 25 iowait.
        assert!((u.total - 37.5).abs() < 0.01);
        assert!((u.user - 25.0).abs() < 0.01);
        assert!((u.system - 12.5).abs() < 0.01);
        assert!((u.iowait - 12.5).abs() < 0.01);
        assert_eq!(CpuUsage::between(&b, &a), CpuUsage::default());
        assert_eq!(CpuUsage::between(&a, &a), CpuUsage::default());
    }
}
