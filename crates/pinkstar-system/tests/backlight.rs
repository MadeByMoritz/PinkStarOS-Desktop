// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Backlight module against a fake sysfs directory.

mod common;

use common::*;
use pinkstar_system::{Availability, System};

fn device(dir: &std::path::Path, name: &str, cur: u32, max: u32) {
    let d = dir.join(name);
    std::fs::create_dir_all(&d).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(d.join("type"), "raw\n").unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(d.join("max_brightness"), format!("{max}\n")).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(d.join("brightness"), format!("{cur}\n")).unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn backlight_follows_writes_and_hotplug() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let bus = TestBus::start();
    let (sys, rx) = System::start(pinkstar_system::Config {
        backlight: true,
        backlight_dir: dir.path().to_owned(),
        backlight_uevents: false,
        ..bus.config()
    })
    .unwrap_or_else(|e| panic!("{e}"));
    let bl = sys.backlight();
    wait_until(&rx, "scan", || {
        bl.state().available == Availability::Unavailable
    });

    device(dir.path(), "panel", 40, 100);
    wait_until(&rx, "device appears", || {
        bl.state().primary().is_some_and(|d| d.brightness == 40)
    });

    std::fs::write(dir.path().join("panel/brightness"), "70\n").unwrap_or_else(|e| panic!("{e}"));
    wait_until(&rx, "write seen", || {
        bl.state().primary().is_some_and(|d| d.brightness == 70)
    });

    // Without logind on the test bus the module writes sysfs itself.
    assert_eq!(action_result(&rx, bl.set_fraction(0.25)), Ok(()));
    wait_until(&rx, "set seen", || {
        bl.state().primary().is_some_and(|d| d.brightness == 25)
    });
    assert!(matches!(
        action_result(&rx, bl.set_brightness("nope", 1)),
        Err(pinkstar_system::Error::InvalidArgument(_))
    ));
}
