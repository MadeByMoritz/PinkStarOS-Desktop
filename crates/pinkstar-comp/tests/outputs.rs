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

fn heads(comp: &Compositor) -> Vec<pinkstar_ipc::HeadInfo> {
    let r = ipc(comp, &Request::Outputs);
    serde_json::from_value(r.data.unwrap_or_default()).unwrap_or_else(|e| panic!("{e}"))
}

fn head(comp: &Compositor, name: &str) -> pinkstar_ipc::HeadInfo {
    heads(comp)
        .into_iter()
        .find(|h| h.name == name)
        .unwrap_or_else(|| panic!("{name} missing"))
}

/// What is on the screen of one output, as last presented.
fn shown(comp: &Compositor, output: &str, x: u32, y: u32) -> [u8; 4] {
    let path = comp.dir.join(format!("{output}.png"));
    let r = ipc(
        comp,
        &Request::Screenshot {
            path: path.to_string_lossy().into_owned(),
            output: Some(output.into()),
            presented: true,
        },
    );
    assert!(r.ok, "{:?}", r.error);
    read_pixel(&path, x, y)
}

fn settle() {
    std::thread::sleep(Duration::from_millis(500));
}

#[test]
fn a_mirror_shows_the_picture_of_its_source() {
    let comp = start_with("mirror", &["--outputs", "2"], &[]);
    action(&comp, "output HEADLESS-2 mode 1024x768@60");
    action(&comp, "output HEADLESS-2 mirror HEADLESS-1");
    action(&comp, "output HEADLESS-1 mode 1280x720@60");
    assert_eq!(state(&comp).outputs.len(), 1);
    let mirror = head(&comp, "HEADLESS-2");
    assert_eq!(mirror.mirror.as_deref(), Some("HEADLESS-1"));
    let mut w = open_window(&comp, "mirrored");
    w.draw([0, 200, 0, 255]);
    settle();
    let id = window(&comp, "mirrored").id;
    action(&comp, &format!("window {id} fullscreen"));
    w.draw([0, 200, 0, 255]);
    settle();
    let at = window(&comp, "mirrored");
    // 1280 x 720 becomes 1024 x 576 with 96 rows free above and below.
    let (x, y) = (at.x as f64 + 200.0, at.y as f64 + 150.0);
    let (mx, my) = ((x * 0.8) as u32, (y * 0.8) as u32 + 96);
    assert!(close_to(
        shown(&comp, "HEADLESS-1", x as u32, y as u32),
        [0, 200, 0],
        2
    ));
    let p = shown(&comp, "HEADLESS-2", mx, my);
    assert!(close_to(p, [0, 200, 0], 2), "{p:?} at {mx},{my}");
    // A change of the source alone reaches the mirror.
    w.draw([200, 0, 0, 255]);
    settle();
    let p = shown(&comp, "HEADLESS-2", mx, my);
    assert!(close_to(p, [0, 0, 200], 2), "{p:?}");

    action(&comp, "output HEADLESS-2 mirror off");
    assert_eq!(state(&comp).outputs.len(), 2);
    assert_eq!(head(&comp, "HEADLESS-2").mirror, None);
}

#[test]
fn screens_switch_modes_and_go_off() {
    let comp = start_with(
        "modes",
        &["--outputs", "2"],
        &[("PINKSTAR_HEADLESS_BROKEN_MODE", "640x480@60")],
    );
    let mut w = open_window(&comp, "moves");
    w.draw([0, 200, 0, 255]);
    settle();
    let id = window(&comp, "moves").id;
    action(&comp, &format!("window {id} activate"));
    action(&comp, "move-to-output right");
    assert_eq!(window(&comp, "moves").output, "HEADLESS-2");

    action(&comp, "output HEADLESS-2 mode 1280x720@60");
    let mode = head(&comp, "HEADLESS-2").mode.map(|m| (m.width, m.height));
    assert_eq!(mode, Some((1280, 720)));
    // A screen that refuses a mode keeps the one it had.
    let r = ipc(
        &comp,
        &Request::Action {
            action: "output HEADLESS-2 mode 640x480@60".into(),
        },
    );
    assert!(!r.ok);
    let mode = head(&comp, "HEADLESS-2").mode.map(|m| (m.width, m.height));
    assert_eq!(mode, Some((1280, 720)));

    action(&comp, "output HEADLESS-2 disable");
    assert_eq!(state(&comp).outputs.len(), 1);
    assert!(!head(&comp, "HEADLESS-2").enabled);
    assert_eq!(window(&comp, "moves").output, "HEADLESS-1");
    // The last screen stays on.
    let r = ipc(
        &comp,
        &Request::Action {
            action: "output HEADLESS-1 disable".into(),
        },
    );
    assert!(!r.ok);
    action(&comp, "output HEADLESS-2 enable");
    assert_eq!(window(&comp, "moves").output, "HEADLESS-2");
    // The setup is remembered.
    let text = std::fs::read_to_string(comp.dir.join("compositor.toml")).unwrap_or_default();
    assert!(text.contains("mode = \"1280x720@60\""), "{text}");
}

#[test]
fn a_virtual_screen_lasts_as_long_as_its_owner() {
    let comp = start("virtual");
    let mut a = open_window(&comp, "presented");
    a.draw([0, 200, 0, 255]);
    let mut owner = pinkstar_ipc::client::Client::connect(&comp.dir.join("comp.sock"))
        .unwrap_or_else(|e| panic!("{e}"));
    let mut ask = |r: &Request| owner.request(r).unwrap_or_else(|e| panic!("{e}"));
    let wanted = |width| Request::VirtualOutput {
        label: "Beamer".into(),
        width,
        height: 1080,
    };
    assert!(!ask(&wanted(10)).ok);
    let answer = ask(&wanted(1920));
    assert_eq!(answer.data, Some("CAST-1".into()), "{:?}", answer.error);
    let new = head(&comp, "CAST-1");
    assert!(new.x > 0, "next to the other screen: {new:?}");

    // Windows there get frames: a new picture is taken over.
    let id = window(&comp, "presented").id;
    action(&comp, &format!("window {id} activate"));
    action(&comp, "move-to-output right");
    let w = window(&comp, "presented");
    assert_eq!(w.output, "CAST-1");
    a.sync();
    a.draw([0, 0, 200, 255]);
    std::thread::sleep(Duration::from_millis(400));
    let path = comp.dir.join("virtual.png");
    let r = ipc(
        &comp,
        &Request::Screenshot {
            path: path.to_string_lossy().into_owned(),
            output: Some("CAST-1".into()),
            presented: false,
        },
    );
    assert!(r.ok, "{:?}", r.error);
    let at = ((w.x - new.x + 40) as u32, (w.y + 60) as u32);
    let seen = read_pixel(&path, at.0, at.1);
    assert!(
        close_to(seen, [200, 0, 0], 8),
        "{seen:?} at {at:?}, {w:?}, {new:?}"
    );

    drop(owner);
    std::thread::sleep(Duration::from_millis(300));
    assert!(heads(&comp).iter().all(|h| h.name != "CAST-1"));
    assert_eq!(window(&comp, "presented").output, "HEADLESS-1");
}

#[test]
fn a_turned_screen_stands_upright() {
    let comp = start("rotate");
    action(&comp, "output HEADLESS-1 rotate 90");
    let s = state(&comp);
    assert_eq!((s.outputs[0].width, s.outputs[0].height), (600, 800));
    assert_eq!(head(&comp, "HEADLESS-1").rotation, 90);
    let mut a = open_window(&comp, "tall");
    a.draw([0, 0, 200, 255]);
    std::thread::sleep(Duration::from_millis(300));
    let w = window(&comp, "tall");
    assert!(w.x + w.width <= 600 && w.y + w.height <= 800, "{w:?}");
    let seen = shown(&comp, "HEADLESS-1", (w.x + 10) as u32, (w.y + 10) as u32);
    assert!(close_to(seen, [200, 0, 0], 8), "{seen:?}");
    let file = std::fs::read_to_string(comp.dir.join("compositor.toml")).unwrap_or_default();
    assert!(file.contains("rotation = 90"), "{file}");
    action(&comp, "output HEADLESS-1 rotate 0");
    assert_eq!(state(&comp).outputs[0].width, 800);
}

#[test]
fn one_screen_is_the_main_one() {
    let comp = start_with("primary", &["--outputs", "2"], &[]);
    let main = |comp: &Compositor| -> Vec<String> {
        heads(comp)
            .into_iter()
            .filter(|h| h.primary)
            .map(|h| h.name)
            .collect()
    };
    assert_eq!(main(&comp), ["HEADLESS-1"]);
    action(&comp, "output HEADLESS-2 primary");
    assert_eq!(main(&comp), ["HEADLESS-2"]);
    // Gone, the other one takes its place, and gives it back.
    hotplug(&comp, "HEADLESS-2");
    assert_eq!(main(&comp), ["HEADLESS-1"]);
    hotplug(&comp, "HEADLESS-2");
    assert_eq!(main(&comp), ["HEADLESS-2"]);
}
