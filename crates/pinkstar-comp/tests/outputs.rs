// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Two outputs and hotplug: windows follow an unplugged monitor to the one
//! that is left and go back to their desktop when it returns.

mod common;

use std::time::Duration;

use common::*;
use pinkstar_ipc::Request;

fn hotplug(comp: &Compositor, name: &str) {
    let r = ipc(comp, &Request::InjectHotplug { name: name.into() });
    assert!(r.ok, "{:?}", r.error);
    std::thread::sleep(Duration::from_millis(100));
}

fn window(comp: &Compositor, app_id: &str) -> pinkstar_ipc::WindowInfo {
    state(comp)
        .windows
        .into_iter()
        .find(|w| w.app_id == app_id)
        .unwrap_or_else(|| panic!("{app_id} missing"))
}

#[test]
fn windows_follow_unplugged_outputs_and_return() {
    let comp = start_with("hotplug", &["--outputs", "2"], &[]);
    assert_eq!(state(&comp).outputs.len(), 2);
    let mut a = open_window(&comp, "travels");
    a.draw([0, 200, 0, 255]);
    let mut b = open_window(&comp, "moved-by-user");
    b.draw([200, 0, 0, 255]);
    std::thread::sleep(Duration::from_millis(300));
    let ida = window(&comp, "travels").id;
    let idb = window(&comp, "moved-by-user").id;
    action(&comp, &format!("window {ida} activate"));
    action(&comp, "move-to-output right");
    action(&comp, &format!("window {ida} move-to-desktop 3"));
    action(&comp, &format!("window {idb} activate"));
    action(&comp, "move-to-output right");
    let before = window(&comp, "travels");
    assert_eq!((before.output.as_str(), before.desktop), ("HEADLESS-2", 3));
    assert_eq!(window(&comp, "moved-by-user").output, "HEADLESS-2");

    // Unplug: everything lands on the remaining output, on the same desktop.
    hotplug(&comp, "HEADLESS-2");
    let s = state(&comp);
    assert_eq!(s.outputs.len(), 1);
    let w = window(&comp, "travels");
    assert_eq!((w.output.as_str(), w.desktop), ("HEADLESS-1", 3));
    assert!(w.x >= 0 && w.x < 800, "window outside the output: {w:?}");
    // The user takes one window to a desktop of the remaining output.
    action(&comp, &format!("window {idb} move-to-desktop 2"));

    // Plug back in: the travelling window returns to its output and desktop.
    hotplug(&comp, "HEADLESS-2");
    let w = window(&comp, "travels");
    assert_eq!((w.output.as_str(), w.desktop), ("HEADLESS-2", 3));
    let user = window(&comp, "moved-by-user");
    assert_eq!(user.output, "HEADLESS-2", "{user:?}");
    assert_eq!(state(&comp).outputs.len(), 2);
}

#[test]
fn a_user_choice_of_output_wins_over_the_old_home() {
    let comp = start_with("hotplug-choice", &["--outputs", "2"], &[]);
    let mut a = open_window(&comp, "stays");
    a.draw([0, 0, 200, 255]);
    std::thread::sleep(Duration::from_millis(300));
    let id = window(&comp, "stays").id;
    action(&comp, &format!("window {id} activate"));
    action(&comp, "move-to-output right");
    hotplug(&comp, "HEADLESS-2");
    hotplug(&comp, "HEADLESS-3");
    // Moved by hand to the new monitor: it stays there.
    action(&comp, &format!("window {id} activate"));
    action(&comp, "move-to-output right");
    assert_eq!(window(&comp, "stays").output, "HEADLESS-3");
    hotplug(&comp, "HEADLESS-2");
    assert_eq!(window(&comp, "stays").output, "HEADLESS-3");
}
