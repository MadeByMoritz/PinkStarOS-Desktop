// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Read-only samples of the real `/proc` and `/sys` of the test machine.

use std::time::Duration;

use pinkstar_sysmon::{view, OwnerCache, Sampler, Sections};

#[test]
fn samples_this_machine() {
    let mut s = Sampler::new();
    s.sample();
    std::thread::sleep(Duration::from_millis(50));
    let snap = s.sample();
    let own = std::process::id();
    let me = snap.processes.iter().find(|p| p.pid == own);
    let Some(me) = me else {
        panic!("own process {own} missing among {}", snap.processes.len());
    };
    assert!(me.rss > 0);
    assert!(me.threads >= 1);
    assert!(!me.cmdline.is_empty());
    assert_eq!(me.uid, rustix::process::getuid().as_raw());
    // Our own I/O counters are always readable.
    assert!(me.io.is_some());
    assert!(snap.memory.total > 0 && snap.memory.available <= snap.memory.total);
    assert!(snap.core_count >= 1);
    assert!(snap.uptime > Duration::ZERO);
    assert!(snap.interval.is_some());
    assert!(snap.processes.windows(2).all(|w| w[0].pid < w[1].pid));
    let rows = view::tree(
        &snap.processes,
        &view::Filter::default(),
        view::SortSpec::default(),
        &OwnerCache::new(),
    );
    assert_eq!(rows.len(), snap.processes.len());
    let only_cpu = s.sample_sections(Sections {
        cpu: true,
        ..Sections::NONE
    });
    assert!(only_cpu.cpu.total >= 0.0 && only_cpu.cpu.total <= 100.0);
}
