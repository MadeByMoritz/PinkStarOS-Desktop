// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Measures the cost of one sample on the real system, read-only.
//!
//! `cargo run --release -p pinkstar-sysmon --example sysmon-bench -- [--spawn N] [--rounds R]`
//!
//! `--spawn N` starts N idle `sleep` children first (and kills exactly
//! those afterwards) to reach a given process count.

use std::{
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use pinkstar_sysmon::{AppResolver, Sampler, Sections};
use pinkstar_xdg::{AppIndex, BaseDirs, Env};

/// CPU time of this thread: unlike wall time it does not grow when other
/// programs keep the machine busy.
fn thread_cpu() -> Duration {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
    Duration::new(
        t.tv_sec.max(0) as u64,
        t.tv_nsec.clamp(0, 999_999_999) as u32,
    )
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let value = |flag: &str, default: usize| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    };
    let spawn = value("--spawn", 0);
    let rounds = value("--rounds", 50).max(2);

    let mut children: Vec<Child> = Vec::new();
    for _ in 0..spawn {
        match Command::new("sleep")
            .arg("120")
            .stdin(Stdio::null())
            .spawn()
        {
            Ok(c) => children.push(c),
            Err(e) => {
                eprintln!("spawn failed: {e}");
                break;
            }
        }
    }

    match pinkstar_sysmon::raise_fd_limit() {
        Ok(n) => println!("open file limit {n}"),
        Err(e) => println!("open file limit unchanged: {e}"),
    }
    let mut sampler = Sampler::new();
    let only = |f: fn(&mut Sections)| {
        let mut s = Sections::NONE;
        f(&mut s);
        s
    };
    for (label, sections) in [
        ("cpu", only(|s| s.cpu = true)),
        ("memory", only(|s| s.memory = true)),
        ("procs", only(|s| s.processes = true)),
        (
            "procs+io",
            only(|s| {
                s.processes = true;
                s.process_io = true;
            }),
        ),
        ("disks", only(|s| s.disks = true)),
        ("disk_io", only(|s| s.disk_io = true)),
        ("network", only(|s| s.network = true)),
        ("sensors", only(|s| s.sensors = true)),
        ("processes", Sections::PROCESSES),
        ("resources", Sections::RESOURCES),
        ("all", Sections::ALL),
    ] {
        sampler.sample_sections(sections);
        let mut costs = Vec::with_capacity(rounds);
        let mut cpu_costs = Vec::with_capacity(rounds);
        let mut count = 0;
        for _ in 0..rounds {
            std::thread::sleep(Duration::from_millis(20));
            let before = thread_cpu();
            let snap = sampler.sample_sections(sections);
            cpu_costs.push(thread_cpu().saturating_sub(before));
            costs.push(snap.cost);
            count = snap.processes.len();
        }
        cpu_costs.sort();
        costs.sort();
        let median = costs[costs.len() / 2];
        let max = costs[costs.len() - 1];
        println!(
            "{label:>10}: {count} processes, wall median {:.2} ms, max {:.2} ms, thread CPU median {:.2} ms",
            median.as_secs_f64() * 1e3,
            max.as_secs_f64() * 1e3,
            cpu_costs[cpu_costs.len() / 2].as_secs_f64() * 1e3
        );
    }

    let snap = sampler.sample();
    let env = Env::from_process();
    let start = Instant::now();
    let index = AppIndex::load(&BaseDirs::from_env(&env), &env);
    let resolver = AppResolver::new(&index);
    let resolved = snap
        .processes
        .iter()
        .filter(|p| resolver.resolve(p).is_some())
        .count();
    println!(
        "apps: {} entries, {resolved} of {} processes resolved in {:.2} ms",
        index.all().len(),
        snap.processes.len(),
        start.elapsed().as_secs_f64() * 1e3
    );
    println!(
        "cpu {:.1} %, mem {} MiB used, {} disks, {} net, {} sensors, {} gpus",
        snap.cpu.total,
        snap.memory.used >> 20,
        snap.disks.len(),
        snap.network.len(),
        snap.sensors.len(),
        snap.gpus.len()
    );

    for mut c in children {
        let _ = c.kill();
        let _ = c.wait();
    }
}
