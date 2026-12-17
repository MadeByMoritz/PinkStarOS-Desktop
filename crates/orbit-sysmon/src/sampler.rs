// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The sampler: reads everything requested in one call and computes rates
//! against the previous call.

use std::{
    collections::HashSet,
    os::fd::OwnedFd,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use rustix::fs::{RawDir, SeekFrom};

use crate::{
    cpu::{CpuUsage, Stat},
    disks::{parse_diskstats, parse_mountinfo, Disk, DiskIo},
    memory::{parse_uptime, Load, Memory},
    net::{parse_net_dev, NetInterface},
    parse::{trim, u64_of},
    process::{ProcFds, Process, Reader, Refresh},
    read::{open_dir, read_path, PidPath},
    sensors::{Devices, Gpu, Sensor},
};

/// Which parts a sample reads. Parts that are off are left untouched in
/// the snapshot, so a UI can read only what its visible page shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sections {
    /// Total and per-core usage, frequencies, load, uptime.
    pub cpu: bool,
    /// Memory and swap.
    pub memory: bool,
    /// The process list (also reads `/proc/stat` for the CPU shares).
    pub processes: bool,
    /// Disk I/O for each process (only with `processes`).
    pub process_io: bool,
    /// Space on mounted file systems (`statvfs` per mount).
    pub disks: bool,
    /// Block device throughput.
    pub disk_io: bool,
    /// Network throughput.
    pub network: bool,
    /// Temperatures, fans and GPU load.
    pub sensors: bool,
}

impl Sections {
    /// Everything.
    pub const ALL: Self = Self {
        cpu: true,
        memory: true,
        processes: true,
        process_io: true,
        disks: true,
        disk_io: true,
        network: true,
        sensors: true,
    };
    /// Nothing; combine with struct update syntax.
    pub const NONE: Self = Self {
        cpu: false,
        memory: false,
        processes: false,
        process_io: false,
        disks: false,
        disk_io: false,
        network: false,
        sensors: false,
    };
    /// The graphs of a resources page: no processes, no `statvfs`.
    pub const RESOURCES: Self = Self {
        cpu: true,
        memory: true,
        disk_io: true,
        network: true,
        sensors: true,
        ..Self::NONE
    };
    /// A process table with the summary line above it.
    pub const PROCESSES: Self = Self {
        cpu: true,
        memory: true,
        processes: true,
        process_io: true,
        ..Self::NONE
    };
}

impl Default for Sections {
    fn default() -> Self {
        Self::ALL
    }
}

/// Everything one sample found. Vectors are reused between samples.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    /// When the sample was taken.
    pub taken: Option<Instant>,
    /// Wall time since the previous sample, `None` for the first one (all
    /// rates are zero then).
    pub interval: Option<Duration>,
    /// How long reading took.
    pub cost: Duration,
    /// Total CPU usage.
    pub cpu: CpuUsage,
    /// Usage per core, indexed by core number.
    pub cores: Vec<CpuUsage>,
    /// Current frequency per core in MHz, where cpufreq reports it.
    pub core_mhz: Vec<Option<u32>>,
    /// Number of cores (online or not) the kernel lists.
    pub core_count: usize,
    /// Context switches per second.
    pub context_switches_per_sec: f64,
    /// Memory and swap.
    pub memory: Memory,
    /// Load averages.
    pub load: Load,
    /// Time since boot.
    pub uptime: Duration,
    /// Boot time as seconds since the Unix epoch.
    pub boot_time: u64,
    /// All processes, sorted by PID.
    pub processes: Vec<Process>,
    /// Mounted file systems with user data.
    pub disks: Vec<Disk>,
    /// Block devices.
    pub disk_io: Vec<DiskIo>,
    /// Network interfaces.
    pub network: Vec<NetInterface>,
    /// Temperatures and fans.
    pub sensors: Vec<Sensor>,
    /// GPUs with a stable load file.
    pub gpus: Vec<Gpu>,
}

/// Reads `/proc` and `/sys` on demand.
///
/// There is no timer: each [`Sampler::sample`] reads once, and rates are
/// computed against the previous call. Nothing is read between calls.
pub struct Sampler {
    proc_root: PathBuf,
    sys_root: PathBuf,
    proc_fd: Option<OwnedFd>,
    snapshot: Snapshot,
    buf: Vec<u8>,
    dir_buf: Vec<u8>,
    pids: Vec<u32>,
    spare: Vec<Process>,
    fds: Vec<ProcFds>,
    fd_spare: Vec<ProcFds>,
    last_cpu: Option<Stat>,
    stat: Stat,
    last_proc_ticks: Option<(u64, usize)>,
    last_proc_time: Option<Instant>,
    last_disk_io: Option<Instant>,
    last_net: Option<Instant>,
    last_ctxt: Option<(u64, Instant)>,
    whole_disks: HashSet<String>,
    whole_disks_read: bool,
    freq_paths: Vec<PathBuf>,
    devices: Devices,
    page_size: u64,
    ticks_per_second: u64,
}

impl Default for Sampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Sampler {
    /// Reads the real `/proc` and `/sys`.
    pub fn new() -> Self {
        Self::with_roots("/proc", "/sys")
    }

    /// Reads from other roots, for tests with fixture trees.
    pub fn with_roots(proc_root: impl Into<PathBuf>, sys_root: impl Into<PathBuf>) -> Self {
        Self {
            proc_root: proc_root.into(),
            sys_root: sys_root.into(),
            proc_fd: None,
            snapshot: Snapshot::default(),
            buf: Vec::with_capacity(4096),
            dir_buf: Vec::with_capacity(32 * 1024),
            pids: Vec::new(),
            spare: Vec::new(),
            fds: Vec::new(),
            fd_spare: Vec::new(),
            last_cpu: None,
            stat: Stat::default(),
            last_proc_ticks: None,
            last_proc_time: None,
            last_disk_io: None,
            last_net: None,
            last_ctxt: None,
            whole_disks: HashSet::new(),
            whole_disks_read: false,
            freq_paths: Vec::new(),
            devices: Devices::default(),
            page_size: rustix::param::page_size() as u64,
            ticks_per_second: rustix::param::clock_ticks_per_second(),
        }
    }

    /// Clock ticks per second (`USER_HZ`), for [`Process::started_after_boot`].
    pub fn ticks_per_second(&self) -> u64 {
        self.ticks_per_second
    }

    /// The `/proc` root this sampler reads.
    pub fn proc_root(&self) -> &Path {
        &self.proc_root
    }

    /// The latest snapshot without reading anything.
    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }

    /// Makes the next sample look for new sensors, GPUs and block devices
    /// again (after hotplug).
    pub fn rescan_devices(&mut self) {
        self.devices.mark_stale();
        self.whole_disks_read = false;
    }

    /// Reads everything.
    pub fn sample(&mut self) -> &Snapshot {
        self.sample_sections(Sections::ALL)
    }

    /// Reads the given sections now.
    pub fn sample_sections(&mut self, sections: Sections) -> &Snapshot {
        self.sample_at(sections, Instant::now())
    }

    /// Reads the given sections and treats `now` as the current time, for
    /// replaying fixtures with a known interval.
    pub fn sample_at(&mut self, sections: Sections, now: Instant) -> &Snapshot {
        let start = Instant::now();
        let mut snap = std::mem::take(&mut self.snapshot);
        snap.interval = snap.taken.and_then(|t| now.checked_duration_since(t));
        snap.taken = Some(now);

        let need_stat = sections.cpu || sections.processes;
        if need_stat {
            let path = self.proc_root.join("stat");
            if read_path(&path, &mut self.buf).is_ok() {
                self.stat.parse_into(&self.buf);
            }
        }
        if sections.cpu {
            self.sample_cpu(&mut snap, now);
        }
        if sections.memory && read_path(&self.proc_root.join("meminfo"), &mut self.buf).is_ok() {
            snap.memory = Memory::parse(&self.buf);
        }
        if sections.processes {
            self.sample_processes(&mut snap, sections.process_io, now);
        }
        if sections.disks {
            self.sample_disks(&mut snap);
        }
        if sections.disk_io {
            self.sample_disk_io(&mut snap, now);
        }
        if sections.network {
            self.sample_net(&mut snap, now);
        }
        if sections.sensors {
            self.devices.sample(
                &self.sys_root,
                &mut self.buf,
                &mut snap.sensors,
                &mut snap.gpus,
            );
        }
        snap.cost = start.elapsed();
        self.snapshot = snap;
        &self.snapshot
    }

    fn sample_cpu(&mut self, snap: &mut Snapshot, now: Instant) {
        let stat = &self.stat;
        snap.core_count = stat.cores.len();
        snap.boot_time = stat.boot_time;
        match &self.last_cpu {
            Some(old) => {
                snap.cpu = CpuUsage::between(&old.all, &stat.all);
                snap.cores.clear();
                snap.cores
                    .extend(stat.cores.iter().enumerate().map(|(i, new)| {
                        old.cores
                            .get(i)
                            .map_or(CpuUsage::default(), |old| CpuUsage::between(old, new))
                    }));
            }
            None => {
                snap.cpu = CpuUsage::default();
                snap.cores.clear();
                snap.cores.resize(stat.cores.len(), CpuUsage::default());
            }
        }
        snap.context_switches_per_sec = match self.last_ctxt {
            Some((old, t)) => {
                let dt = now.saturating_duration_since(t).as_secs_f64();
                if dt > 0.0 {
                    stat.context_switches.saturating_sub(old) as f64 / dt
                } else {
                    0.0
                }
            }
            None => 0.0,
        };
        self.last_ctxt = Some((stat.context_switches, now));
        match &mut self.last_cpu {
            Some(old) => old.clone_from(stat),
            None => self.last_cpu = Some(stat.clone()),
        }

        if self.freq_paths.len() != stat.cores.len() {
            self.freq_paths = (0..stat.cores.len())
                .map(|i| {
                    self.sys_root.join(format!(
                        "devices/system/cpu/cpu{i}/cpufreq/scaling_cur_freq"
                    ))
                })
                .collect();
        }
        snap.core_mhz.clear();
        for path in &self.freq_paths {
            let khz = read_path(path, &mut self.buf)
                .ok()
                .and_then(|()| u64_of(trim(&self.buf)));
            snap.core_mhz
                .push(khz.and_then(|k| u32::try_from(k / 1000).ok()));
        }

        if read_path(&self.proc_root.join("loadavg"), &mut self.buf).is_ok() {
            snap.load = Load::parse(&self.buf);
        }
        if read_path(&self.proc_root.join("uptime"), &mut self.buf).is_ok() {
            snap.uptime = parse_uptime(&self.buf);
        }
    }

    fn list_pids(&mut self) -> bool {
        self.pids.clear();
        let Some(fd) = &self.proc_fd else {
            return false;
        };
        if rustix::fs::seek(fd, SeekFrom::Start(0)).is_err() {
            return false;
        }
        loop {
            let mut grow = false;
            {
                let mut dir = RawDir::new(fd, self.dir_buf.spare_capacity_mut());
                while let Some(entry) = dir.next() {
                    match entry {
                        Ok(e) => {
                            if let Some(pid) =
                                u64_of(e.file_name().to_bytes()).and_then(|v| u32::try_from(v).ok())
                            {
                                self.pids.push(pid);
                            }
                        }
                        Err(rustix::io::Errno::INVAL) => {
                            grow = true;
                            break;
                        }
                        Err(_) => return false,
                    }
                }
            }
            if !grow {
                break;
            }
            // The buffer could not hold a single entry; retry from the
            // start with a bigger one.
            self.pids.clear();
            let cap = self.dir_buf.capacity().max(4096) * 2;
            self.dir_buf.reserve(cap);
            if rustix::fs::seek(fd, SeekFrom::Start(0)).is_err() {
                return false;
            }
        }
        self.pids.sort_unstable();
        true
    }

    fn sample_processes(&mut self, snap: &mut Snapshot, read_io: bool, now: Instant) {
        if self.proc_fd.is_none() {
            self.proc_fd = open_dir(&self.proc_root).ok();
        }
        if !self.list_pids() {
            // Drop a broken descriptor so the next sample reopens it.
            self.proc_fd = None;
            snap.processes.clear();
            return;
        }
        let Some(fd) = &self.proc_fd else { return };

        // CPU time a single core could have used since the last process
        // sample, from the total of /proc/stat divided by the core count.
        // This keeps process shares consistent with the CPU graph and
        // independent from the wall clock.
        let total = self.stat.all.total();
        let cores = self
            .stat
            .cores
            .iter()
            .filter(|c| c.total() > 0)
            .count()
            .max(1);
        let elapsed_ticks = self
            .last_proc_ticks
            .and_then(|(old, _)| (total > old).then(|| (total - old) as f64 / cores as f64));
        self.last_proc_ticks = Some((total, cores));
        let elapsed = self
            .last_proc_time
            .and_then(|t| now.checked_duration_since(t));
        self.last_proc_time = Some(now);

        // Merge the sorted PID list with the sorted previous entries,
        // moving surviving entries over so their strings and descriptors
        // are reused. `fds` runs in lockstep with `processes`.
        std::mem::swap(&mut snap.processes, &mut self.spare);
        std::mem::swap(&mut self.fds, &mut self.fd_spare);
        snap.processes.clear();
        self.fds.clear();
        let mut reader = Reader {
            proc_dir: fd,
            buf: &mut self.buf,
            path: PidPath::new(),
            page_size: self.page_size,
            ticks_per_second: self.ticks_per_second,
            read_io,
            fd_budget: fd_budget(),
        };
        let mut j = 0;
        for &pid in &self.pids {
            while j < self.spare.len() && self.spare[j].pid < pid {
                j += 1;
            }
            let (mut entry, mut fds) = if j < self.spare.len() && self.spare[j].pid == pid {
                (
                    std::mem::take(&mut self.spare[j]),
                    self.fd_spare
                        .get_mut(j)
                        .map(std::mem::take)
                        .unwrap_or_default(),
                )
            } else {
                (Process::default(), ProcFds::default())
            };
            match reader.refresh(pid, &mut entry, &mut fds, elapsed_ticks, elapsed) {
                Refresh::Updated => {
                    snap.processes.push(entry);
                    self.fds.push(fds);
                }
                Refresh::Gone => {}
                Refresh::Replaced => {
                    let mut fresh = Process::default();
                    let mut fresh_fds = ProcFds::default();
                    if let Refresh::Updated =
                        reader.refresh(pid, &mut fresh, &mut fresh_fds, elapsed_ticks, elapsed)
                    {
                        snap.processes.push(fresh);
                        self.fds.push(fresh_fds);
                    }
                }
            }
        }
        self.spare.clear();
        // Closes the descriptors of processes that are gone.
        self.fd_spare.clear();
    }

    fn sample_disks(&mut self, snap: &mut Snapshot) {
        snap.disks.clear();
        if read_path(&self.proc_root.join("self/mountinfo"), &mut self.buf).is_err() {
            return;
        }
        for m in parse_mountinfo(&self.buf) {
            // statvfs can block on a hung network mount; those are
            // excluded by the mount filter, local ones answer at once.
            let Ok(st) = rustix::fs::statvfs(&m.mount_point) else {
                continue;
            };
            let frsize = if st.f_frsize > 0 {
                st.f_frsize
            } else {
                st.f_bsize
            };
            let total = st.f_blocks.saturating_mul(frsize);
            let free = st.f_bfree.saturating_mul(frsize);
            if total == 0 {
                continue;
            }
            snap.disks.push(Disk {
                device: m.source,
                mount_point: m.mount_point,
                fs_type: m.fs_type,
                total,
                available: st.f_bavail.saturating_mul(frsize),
                used: total.saturating_sub(free),
                read_only: m.read_only,
            });
        }
    }

    fn sample_disk_io(&mut self, snap: &mut Snapshot, now: Instant) {
        if !self.whole_disks_read {
            self.whole_disks = std::fs::read_dir(self.sys_root.join("block"))
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .collect();
            self.whole_disks_read = true;
        }
        let dt = self
            .last_disk_io
            .and_then(|t| now.checked_duration_since(t))
            .map(|d| d.as_secs_f64())
            .filter(|d| *d > 0.0);
        self.last_disk_io = Some(now);
        if read_path(&self.proc_root.join("diskstats"), &mut self.buf).is_err() {
            snap.disk_io.clear();
            return;
        }
        let mut seen = 0usize;
        for (name, c) in parse_diskstats(&self.buf, &self.whole_disks) {
            match snap.disk_io[seen..].iter().position(|d| d.name == name) {
                Some(i) => snap.disk_io.swap(seen, seen + i),
                None => {
                    snap.disk_io.push(DiskIo {
                        name: name.to_owned(),
                        read_total: c.read_bytes,
                        written_total: c.written_bytes,
                        busy_ms: c.io_ms,
                        ..Default::default()
                    });
                    let last = snap.disk_io.len() - 1;
                    snap.disk_io.swap(seen, last);
                }
            }
            let d = &mut snap.disk_io[seen];
            match dt {
                Some(dt) => {
                    d.read_per_sec = c.read_bytes.saturating_sub(d.read_total) as f64 / dt;
                    d.write_per_sec = c.written_bytes.saturating_sub(d.written_total) as f64 / dt;
                    d.busy_percent =
                        (c.io_ms.saturating_sub(d.busy_ms) as f64 / (dt * 10.0)).min(100.0) as f32;
                }
                None => {
                    d.read_per_sec = 0.0;
                    d.write_per_sec = 0.0;
                    d.busy_percent = 0.0;
                }
            }
            d.read_total = c.read_bytes;
            d.written_total = c.written_bytes;
            d.busy_ms = c.io_ms;
            seen += 1;
        }
        snap.disk_io.truncate(seen);
    }

    fn sample_net(&mut self, snap: &mut Snapshot, now: Instant) {
        let dt = self
            .last_net
            .and_then(|t| now.checked_duration_since(t))
            .map(|d| d.as_secs_f64())
            .filter(|d| *d > 0.0);
        self.last_net = Some(now);
        if read_path(&self.proc_root.join("net/dev"), &mut self.buf).is_err() {
            snap.network.clear();
            return;
        }
        let mut seen = 0usize;
        for (name, rx, tx) in parse_net_dev(&self.buf) {
            match snap.network[seen..].iter().position(|n| n.name == name) {
                Some(i) => snap.network.swap(seen, seen + i),
                None => {
                    snap.network.push(NetInterface {
                        name: name.to_owned(),
                        rx_total: rx,
                        tx_total: tx,
                        loopback: name == "lo",
                        ..Default::default()
                    });
                    let last = snap.network.len() - 1;
                    snap.network.swap(seen, last);
                }
            }
            let n = &mut snap.network[seen];
            match dt {
                // Counters restart when a driver reloads; a drop is shown
                // as zero rather than a huge spike.
                Some(dt) => {
                    n.rx_per_sec = rx.saturating_sub(n.rx_total) as f64 / dt;
                    n.tx_per_sec = tx.saturating_sub(n.tx_total) as f64 / dt;
                }
                None => {
                    n.rx_per_sec = 0.0;
                    n.tx_per_sec = 0.0;
                }
            }
            n.rx_total = rx;
            n.tx_total = tx;
            seen += 1;
        }
        snap.network.truncate(seen);
    }
}

/// Descriptors the process sampler may keep open: what the soft
/// `RLIMIT_NOFILE` leaves after a reserve for the rest of the program,
/// at most 16384. A UI that wants every process cached calls
/// [`raise_fd_limit`] once at startup.
fn fd_budget() -> usize {
    let soft = rustix::process::getrlimit(rustix::process::Resource::Nofile)
        .current
        .unwrap_or(16_384 + 512);
    usize::try_from(soft.saturating_sub(512).min(16_384)).unwrap_or(0)
}

/// Raises the soft limit of open files to the hard limit (capped at
/// 65536), as recommended for programs that need many descriptors and do
/// not use `select()`. Returns the new soft limit.
pub fn raise_fd_limit() -> std::io::Result<u64> {
    use rustix::process::{getrlimit, setrlimit, Resource};
    let mut lim = getrlimit(Resource::Nofile);
    let target = lim.maximum.unwrap_or(65_536).min(65_536);
    if lim.current.is_some_and(|c| c >= target) {
        return Ok(lim.current.unwrap_or(target));
    }
    lim.current = Some(target);
    setrlimit(Resource::Nofile, lim)?;
    Ok(target)
}
