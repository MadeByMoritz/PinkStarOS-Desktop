// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Prints every snapshot of the running system without changing anything,
//! then logs events for a while (30 s by default) and reports the CPU time
//! the background thread used meanwhile.
//!
//! `cargo run -p pinkstar-system --example sysdump -- [--secs N] [--serve]`
//!
//! `--serve` also runs the notification server and the tray watcher (they
//! queue behind existing ones); without it the tray only acts as a host.

use std::time::{Duration, Instant};

use pinkstar_system::{tray::TrayMode, Config, Event, System};

/// CPU time (user + system, in clock ticks) of the threads whose name
/// starts with `prefix`, or of the whole process for an empty prefix.
fn cpu_ticks(prefix: &str) -> u64 {
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
        return 0;
    };
    tasks
        .flatten()
        .filter_map(|t| {
            let comm = std::fs::read_to_string(t.path().join("comm")).ok()?;
            if !comm.trim().starts_with(prefix) {
                return None;
            }
            let stat = std::fs::read_to_string(t.path().join("stat")).ok()?;
            // Fields after the parenthesised name: state is field 3,
            // utime and stime are fields 14 and 15.
            let rest = stat.rsplit_once(')')?.1;
            let f: Vec<&str> = rest.split_whitespace().collect();
            Some(f.get(11)?.parse::<u64>().ok()? + f.get(12)?.parse::<u64>().ok()?)
        })
        .sum()
}

/// Context switches (wakeups) of all threads of the process.
fn wakeups() -> u64 {
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
        return 0;
    };
    tasks
        .flatten()
        .filter_map(|t| std::fs::read_to_string(t.path().join("status")).ok())
        .flat_map(|status| {
            status
                .lines()
                .filter(|l| l.contains("ctxt_switches"))
                .filter_map(|l| l.split_whitespace().last()?.parse::<u64>().ok())
                .collect::<Vec<_>>()
        })
        .sum()
}

fn main() -> std::io::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();
    let args: Vec<String> = std::env::args().collect();
    let secs = args
        .iter()
        .position(|a| a == "--secs")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(30u64);
    let serve = args.iter().any(|a| a == "--serve");

    let mut config = Config::default();
    if !serve {
        config.notifications = None;
        config.tray = Some(TrayMode::HostOnly);
    }
    let started = Instant::now();
    let (system, events) = System::start(config)?;

    // Give every module a moment to fetch its first snapshot, consuming
    // the start-up events.
    let settle = Instant::now();
    let mut initial = 0;
    while settle.elapsed() < Duration::from_secs(2) {
        if events.recv_timeout(Duration::from_millis(200)).is_some() {
            initial += 1;
        }
    }
    println!(
        "start-up: {initial} events in {:.1} s",
        started.elapsed().as_secs_f64()
    );

    println!("\n== power\n{:#?}", system.power().state());
    println!("\n== backlight\n{:#?}", system.backlight().state());
    let net = system.network().state();
    println!("\n== network\n{net:#?}");
    for w in net.wifi_networks() {
        println!(
            "wifi {:<32} {:>3}% {:?}{}",
            w.access_point.ssid,
            w.access_point.strength,
            w.access_point.security,
            if w.access_point.connected {
                " connected"
            } else {
                ""
            }
        );
    }
    println!("\n== bluetooth\n{:#?}", system.bluetooth().state());
    println!("\n== audio\n{:#?}", system.audio().state());
    println!("\n== time\n{:#?}", system.time().state());
    let zones = pinkstar_system::time::timezones();
    println!("time zones in tzdata: {}", zones.len());
    println!("\n== notifications\n{:#?}", system.notifications().state());
    println!("\n== tray\n{:#?}", system.tray().state());

    println!("\n== events for {secs} s");
    let cpu_bg = cpu_ticks("pinkstar-system");
    let cpu_all = cpu_ticks("");
    let wake = wakeups();
    let begin = Instant::now();
    let end = begin + Duration::from_secs(secs);
    let mut count = 0;
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        let Some(event) = events.recv_timeout(left) else {
            continue;
        };
        count += 1;
        let t = begin.elapsed().as_secs_f64();
        match event {
            Event::Power(e) => println!("{t:7.2} power {e:?}"),
            Event::Backlight(s) => println!(
                "{t:7.2} backlight {:?}",
                s.devices
                    .iter()
                    .map(|d| (&d.name, d.brightness))
                    .collect::<Vec<_>>()
            ),
            Event::Network(e) => println!("{t:7.2} network {e:?}"),
            Event::Bluetooth(e) => println!("{t:7.2} bluetooth {e:?}"),
            Event::Audio(s) => println!(
                "{t:7.2} audio output {:?} input {:?} streams {}",
                s.output().map(|d| (&d.description, d.volume, d.muted)),
                s.input().map(|d| (&d.description, d.volume, d.muted)),
                s.playback.len()
            ),
            Event::Time(s) => println!("{t:7.2} time {s:?}"),
            Event::Notifications(e) => println!("{t:7.2} notifications {e:?}"),
            Event::Tray(s) => println!("{t:7.2} tray {} items", s.items.len()),
            Event::ActionFinished { id, result } => println!("{t:7.2} action {id:?} {result:?}"),
        }
    }
    // Clock ticks are 1/100 s on Linux.
    let bg = cpu_ticks("pinkstar-system").saturating_sub(cpu_bg);
    let all = cpu_ticks("").saturating_sub(cpu_all);
    // The main thread's own wakeups for each received event are included.
    let woke = wakeups().saturating_sub(wake);
    println!(
        "\n{count} events; CPU while listening: background thread {:.2} s, whole process {:.2} s, {woke} context switches over {secs} s",
        bg as f64 / 100.0,
        all as f64 / 100.0
    );
    drop(system);
    Ok(())
}
