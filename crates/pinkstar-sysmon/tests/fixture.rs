// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Samples a fixture `/proc` and `/sys` twice and checks every derived value.

use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

use pinkstar_sysmon::{view, Group, OwnerCache, ProcessState, Sampler, Sections, SensorKind};

fn write(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap_or_else(|e| panic!("mkdir {parent:?}: {e}"));
    }
    fs::write(path, content).unwrap_or_else(|e| panic!("write {path:?}: {e}"));
}

struct Counters {
    cpu: [u64; 2],
    idle: [u64; 2],
    proc_ticks: u64,
    io_read: u64,
    disk_sectors: u64,
    rx: u64,
}

struct FakeProc<'a> {
    pid: u32,
    comm: &'a str,
    state: char,
    ppid: u32,
    flags: u64,
    ticks: u64,
    nice: i32,
    start: u64,
    cmdline: &'a str,
    cgroup: &'a str,
    uid: u32,
}

impl FakeProc<'_> {
    fn stat(&self) -> String {
        format!(
            "{} ({}) {} {} {} {} 0 -1 {} 0 0 0 0 {} 0 0 0 {} {} 1 0 {} 1000000 25 0 0 0 0 0 0 0 0 0 0 0 0 17 0 0 0 0 0 0\n",
            self.pid,
            self.comm,
            self.state,
            self.ppid,
            self.pid,
            self.pid,
            self.flags,
            self.ticks,
            20 + self.nice,
            self.nice,
            self.start
        )
    }
}

const USER_APP: &str =
    "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-gnome-org.gnome.TextEditor-77.scope\n";

fn build(root: &Path, c: &Counters) {
    let p = root.join("proc");
    let s = root.join("sys");
    let total_user = c.cpu[0] + c.cpu[1];
    let total_idle = c.idle[0] + c.idle[1];
    write(
        &p.join("stat"),
        &format!(
            "cpu  {total_user} 0 0 {total_idle} 0 0 0 0 0 0\ncpu0 {} 0 0 {} 0 0 0 0 0 0\ncpu1 {} 0 0 {} 0 0 0 0 0 0\nctxt 1000\nbtime 1700000000\nprocs_running 2\n",
            c.cpu[0], c.idle[0], c.cpu[1], c.idle[1]
        ),
    );
    write(
        &p.join("meminfo"),
        "MemTotal: 8000000 kB\nMemFree: 1000000 kB\nMemAvailable: 6000000 kB\nBuffers: 100 kB\nCached: 2000000 kB\nShmem: 0 kB\nSReclaimable: 0 kB\nSwapTotal: 1000 kB\nSwapFree: 250 kB\n",
    );
    write(&p.join("loadavg"), "1.50 1.00 0.50 3/400 999\n");
    write(&p.join("uptime"), "1000.00 1500.00\n");
    write(
        &p.join("diskstats"),
        &format!(
            "   8 0 sda 10 0 {} 0 10 0 100 0 0 500 0\n   8 1 sda1 10 0 {} 0 10 0 100 0 0 500 0\n",
            c.disk_sectors, c.disk_sectors
        ),
    );
    write(
        &p.join("net/dev"),
        &format!(
            "Inter-| Receive | Transmit\n face |bytes packets|bytes\n    lo: 10 1 0 0 0 0 0 0 10 1 0 0 0 0 0 0\n  eth0: {} 5 0 0 0 0 0 0 2000 5 0 0 0 0 0 0\n",
            c.rx
        ),
    );
    write(
        &p.join("self/mountinfo"),
        "1 0 0:2 / /proc rw - proc proc rw\n2 0 8:1 / / rw - ext4 /dev/sda1 rw\n",
    );
    // PID 1: init; 2: kernel thread; 100: user shell child of 1; 101: editor child of 100.
    let procs = [
        FakeProc {
            pid: 1,
            comm: "systemd",
            state: 'S',
            ppid: 0,
            flags: 0,
            ticks: 10,
            nice: 0,
            start: 1,
            cmdline: "/sbin/init\0splash\0",
            cgroup: "0::/init.scope\n",
            uid: 0,
        },
        FakeProc {
            pid: 2,
            comm: "kthreadd",
            state: 'S',
            ppid: 0,
            flags: 0x0020_0000,
            ticks: 0,
            nice: 0,
            start: 2,
            cmdline: "",
            cgroup: "0::/\n",
            uid: 0,
        },
        FakeProc {
            pid: 100,
            comm: "bash",
            state: 'S',
            ppid: 1,
            flags: 0,
            ticks: 50,
            nice: 0,
            start: 500,
            cmdline: "-bash\0",
            cgroup: "0::/user.slice/user-1000.slice/session-2.scope\n",
            uid: 1000,
        },
        FakeProc {
            pid: 101,
            comm: "gnome-text-edi",
            state: 'R',
            ppid: 100,
            flags: 0,
            ticks: c.proc_ticks,
            nice: 5,
            start: 600,
            cmdline: "/usr/bin/gnome-text-editor\0notes.txt\0",
            cgroup: USER_APP,
            uid: 1000,
        },
    ];
    for fp in &procs {
        let d = p.join(fp.pid.to_string());
        write(&d.join("stat"), &fp.stat());
        write(
            &d.join("status"),
            &format!("Name:\t{}\nUid:\t{u}\t{u}\t{u}\t{u}\n", fp.comm, u = fp.uid),
        );
        write(&d.join("cmdline"), fp.cmdline);
        write(&d.join("cgroup"), fp.cgroup);
        if fp.pid == 101 {
            write(
                &d.join("io"),
                &format!(
                    "rchar: 0\nwchar: 0\nread_bytes: {}\nwrite_bytes: 0\n",
                    c.io_read
                ),
            );
        }
    }
    write(&s.join("block/sda/size"), "1000\n");
    write(
        &s.join("devices/system/cpu/cpu0/cpufreq/scaling_cur_freq"),
        "2400000\n",
    );
    write(&s.join("class/hwmon/hwmon0/name"), "k10temp\n");
    write(&s.join("class/hwmon/hwmon0/temp1_input"), "51500\n");
}

#[test]
fn two_samples_of_a_fixture() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let mut c = Counters {
        cpu: [100, 100],
        idle: [900, 900],
        proc_ticks: 40,
        io_read: 0,
        disk_sectors: 1000,
        rx: 1000,
    };
    build(dir.path(), &c);
    let mut s = Sampler::with_roots(dir.path().join("proc"), dir.path().join("sys"));
    let t0 = Instant::now();
    let first = s.sample_at(Sections::ALL, t0);
    assert_eq!(first.interval, None);
    assert_eq!(first.processes.len(), 4);
    assert_eq!(first.cpu.total, 0.0);
    assert_eq!(first.core_count, 2);
    assert_eq!(first.core_mhz, [Some(2400), None]);
    assert_eq!(first.memory.total, 8_000_000 * 1024);
    assert_eq!(first.memory.swap_used, 750 * 1024);
    assert_eq!(first.load.tasks, 400);
    assert_eq!(first.uptime, Duration::from_secs(1000));
    assert_eq!(first.boot_time, 1_700_000_000);
    assert_eq!(
        first.disks.len(),
        1,
        "only the ext4 root survives the filter"
    );
    assert_eq!(first.disk_io.len(), 1);
    assert_eq!(first.network.len(), 2);
    assert!(first.network[0].loopback);
    assert_eq!(first.sensors.len(), 1);
    assert_eq!(
        first.sensors[0].kind,
        SensorKind::Temperature {
            celsius: 51.5,
            high: None,
            critical: None
        }
    );

    // One core-second of wall time passes: 200 ticks over 2 cores with
    // 100 ticks per second each; the editor uses 50 of them.
    c.cpu = [150, 130];
    c.idle = [950, 970];
    c.proc_ticks = 90;
    c.io_read = 4096 * 10;
    c.disk_sectors = 1000 + 2048;
    c.rx = 1000 + 500_000;
    build(dir.path(), &c);
    let snap = s.sample_at(Sections::ALL, t0 + Duration::from_secs(2));
    assert_eq!(snap.interval, Some(Duration::from_secs(2)));
    assert!(
        (snap.cpu.total - 40.0).abs() < 0.01,
        "cpu {}",
        snap.cpu.total
    );
    assert!((snap.cores[0].total - 50.0).abs() < 0.01);
    assert!((snap.cores[1].total - 30.0).abs() < 0.01);

    let editor = snap.processes.iter().find(|p| p.pid == 101);
    let Some(editor) = editor else {
        panic!("editor missing")
    };
    assert_eq!(editor.name, "gnome-text-edi");
    assert_eq!(editor.program(), "gnome-text-editor");
    assert_eq!(editor.cmdline, "/usr/bin/gnome-text-editor notes.txt");
    assert_eq!(editor.state, ProcessState::Running);
    assert_eq!(editor.uid, 1000);
    assert_eq!(editor.nice, 5);
    // 50 ticks of 100 available to one core.
    assert!(
        (editor.cpu_percent - 50.0).abs() < 0.01,
        "{}",
        editor.cpu_percent
    );
    let io = editor.io.unwrap_or_default();
    assert!((io.read_per_sec - 20480.0).abs() < 0.01);
    assert_eq!(
        editor.group,
        Group::App {
            app_id: "org.gnome.TextEditor".into(),
            unit: "app-gnome-org.gnome.TextEditor-77.scope".into()
        }
    );
    let kthread = snap.processes.iter().find(|p| p.pid == 2);
    assert!(kthread
        .is_some_and(|k| k.kernel_thread && k.group == Group::Kernel && k.cmdline.is_empty()));

    assert!((snap.disk_io[0].read_per_sec - 524_288.0).abs() < 0.01);
    let eth = snap.network.iter().find(|n| n.name == "eth0");
    assert!(eth.is_some_and(|n| (n.rx_per_sec - 250_000.0).abs() < 0.01));

    let owners = OwnerCache::new();
    let rows = view::tree(
        &snap.processes,
        &view::Filter::default(),
        view::SortSpec {
            key: view::SortKey::Pid,
            descending: false,
        },
        &owners,
    );
    let order: Vec<_> = rows
        .iter()
        .map(|r| (snap.processes[r.index].pid, r.depth))
        .collect();
    assert_eq!(order, [(1, 0), (100, 1), (101, 2), (2, 0)]);

    // PID reuse: same PID, different start time, new command line.
    let d = dir.path().join("proc/101");
    let other = FakeProc {
        pid: 101,
        comm: "other",
        state: 'S',
        ppid: 1,
        flags: 0,
        ticks: 5,
        nice: 0,
        start: 900,
        cmdline: "",
        cgroup: "",
        uid: 0,
    };
    write(&d.join("stat"), &other.stat());
    write(&d.join("cmdline"), "/usr/bin/other\0");
    fs::remove_dir_all(dir.path().join("proc/100")).unwrap_or_else(|e| panic!("rm: {e}"));
    let snap = s.sample_at(Sections::PROCESSES, t0 + Duration::from_secs(3));
    assert_eq!(snap.processes.len(), 3);
    let reused = snap.processes.iter().find(|p| p.pid == 101);
    assert!(reused.is_some_and(|p| p.cmdline == "/usr/bin/other"
        && p.cpu_percent == 0.0
        && p.start_ticks == 900));
    // Sections that were off keep their previous values.
    assert_eq!(snap.network.len(), 2);
}

#[test]
fn missing_roots_give_empty_snapshot() {
    let mut s = Sampler::with_roots("/nonexistent-proc-root", "/nonexistent-sys-root");
    let snap = s.sample();
    assert!(snap.processes.is_empty());
    assert!(snap.disks.is_empty());
    assert_eq!(snap.memory.total, 0);
}
