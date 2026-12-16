// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! End-to-end tests: the headless compositor with a small Wayland client,
//! without any input events. Every visible change must reach the screen by
//! itself.

mod common;

use std::time::Duration;

use common::*;
use pinkstar_ipc::client::Client as Ipc;
use pinkstar_ipc::Request;

#[test]
fn window_appears_without_input() {
    let comp = start("open");
    let mut w = open_window(&comp, "test-solid");
    w.draw([0, 200, 0, 255]);
    // Longer than the open animation; nothing moves the pointer meanwhile.
    std::thread::sleep(Duration::from_millis(600));
    let p = pixel(&comp, SIZE.0 as u32 / 2 + 100, SIZE.1 as u32 / 2 + 60);
    assert!(close_to(p, [0, 200, 0], 2), "window not on screen: {p:?}");
}

#[test]
fn content_updates_without_input() {
    let comp = start("update");
    let mut w = open_window(&comp, "test-update");
    w.draw([0, 0, 200, 255]);
    std::thread::sleep(Duration::from_millis(600));
    let before = pixel(&comp, SIZE.0 as u32 / 2 + 100, SIZE.1 as u32 / 2 + 60);
    assert!(close_to(before, [200, 0, 0], 2), "{before:?}");
    // A client that only updates its content, like a clock.
    w.draw([200, 200, 0, 255]);
    std::thread::sleep(Duration::from_millis(200));
    let after = pixel(&comp, SIZE.0 as u32 / 2 + 100, SIZE.1 as u32 / 2 + 60);
    assert!(close_to(after, [0, 200, 200], 2), "{after:?}");
}

/// Popups of the panel belong to no window; their content, changes to it and
/// their end have to show all the same.
#[test]
fn popups_of_the_panel_update_by_themselves() {
    let comp = start("panel-popup");
    let mut w = open_window(&comp, "test-popup");
    let popup = w.open_panel_popup();
    let wait = || std::thread::sleep(Duration::from_millis(300));
    w.draw([0, 0, 200, 255]);
    wait();
    let first = pixel(&comp, 20, 20);
    assert!(close_to(first, [200, 0, 0], 2), "{first:?}");
    w.draw([0, 200, 0, 255]);
    wait();
    let second = pixel(&comp, 20, 20);
    assert!(close_to(second, [0, 200, 0], 2), "{second:?}");
    popup.destroy();
    w.xdg.destroy();
    let _ = w.queue.roundtrip(&mut w.app);
    wait();
    let gone = pixel(&comp, 20, 20);
    assert!(close_to(gone, [90, 90, 90], 2), "{gone:?}");
}

#[test]
fn terminals_are_translucent_and_adjustable() {
    let comp = start("opacity");
    let mut w = open_window(&comp, "foot");
    w.draw([255, 255, 255, 255]);
    std::thread::sleep(Duration::from_millis(600));
    let p90 = pixel(&comp, SIZE.0 as u32 / 2 + 100, SIZE.1 as u32 / 2 + 60);
    // 90 % white over a dark background: bright, but not pure white.
    assert!(p90[0] > 200 && p90[0] < 250, "{p90:?}");
    for _ in 0..4 {
        let r = ipc(
            &comp,
            &Request::Action {
                action: "opacity down".into(),
            },
        );
        assert!(r.ok);
    }
    std::thread::sleep(Duration::from_millis(100));
    let p70 = pixel(&comp, SIZE.0 as u32 / 2 + 100, SIZE.1 as u32 / 2 + 60);
    assert!(p70[0] + 20 < p90[0], "{p70:?} vs {p90:?}");
    // The new value is stored as the default for terminals.
    let text = std::fs::read_to_string(comp.dir.join("compositor.toml")).unwrap_or_default();
    assert!(text.contains("opacity = 0.70"), "{text}");
}

/// Every default key binding, typed through the keyboard path.
#[test]
fn default_key_bindings_work() {
    let comp = start("keys");
    let mut windows: Vec<Window> = ["a", "b", "foot"]
        .iter()
        .map(|id| open_window(&comp, id))
        .collect();
    for w in &mut windows {
        w.draw([90, 90, 90, 255]);
    }
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(state(&comp).windows.len(), 3);

    // Tiling on and off.
    key(&comp, "Super+t");
    assert!(tiling(&comp));
    // Focus in all directions moves between tiles.
    let start_focus = focused(&comp).id;
    key(&comp, "Super+Left");
    let left = focused(&comp).id;
    assert_ne!(left, start_focus);
    key(&comp, "Super+Right");
    key(&comp, "Super+Up");
    key(&comp, "Super+Down");
    // Move and resize tiles.
    let before = focused(&comp);
    key(&comp, "Super+Shift+Left");
    let after = focused(&comp);
    assert_eq!(before.id, after.id);
    assert_ne!((before.x, before.y), (after.x, after.y), "move left");
    let w0 = focused(&comp).width;
    key(&comp, "Super+Ctrl+Right");
    let w1 = focused(&comp).width;
    key(&comp, "Super+Ctrl+Left");
    assert_ne!(w0, w1, "resize a tile");
    key(&comp, "Super+Ctrl+Up");
    key(&comp, "Super+Ctrl+Down");
    key(&comp, "Super+Shift+Right");
    key(&comp, "Super+Shift+Up");
    key(&comp, "Super+Shift+Down");
    key(&comp, "Super+t");
    assert!(!tiling(&comp));

    // Free layout: keyboard resize in 5 % steps of the work area.
    let w0 = focused(&comp).width;
    key(&comp, "Super+Ctrl+Right");
    assert_eq!(focused(&comp).width, w0 + 40);
    key(&comp, "Super+Ctrl+Left");
    assert_eq!(focused(&comp).width, w0);

    // Window states.
    key(&comp, "Super+f");
    assert!(focused(&comp).fullscreen);
    key(&comp, "Super+f");
    assert!(!focused(&comp).fullscreen);
    key(&comp, "Super+m");
    assert!(focused(&comp).maximized);
    key(&comp, "Super+m");
    assert!(!focused(&comp).maximized);
    // Floating on/off is a tiling mode function.
    key(&comp, "Super+t");
    assert!(!focused(&comp).floating);
    key(&comp, "Super+Shift+space");
    assert!(focused(&comp).floating);
    key(&comp, "Super+Shift+space");
    assert!(!focused(&comp).floating);
    key(&comp, "Super+t");
    let id = focused(&comp).id;
    key(&comp, "Super+n");
    assert!(state(&comp)
        .windows
        .iter()
        .any(|w| w.id == id && w.minimized));
    key(&comp, "Super+Shift+m");
    assert!(state(&comp)
        .windows
        .iter()
        .any(|w| w.id == id && !w.minimized));

    // Desktops.
    key(&comp, "Super+2");
    assert_eq!(state(&comp).outputs[0].active_desktop, 2);
    for n in 3..=9 {
        key(&comp, &format!("Super+{n}"));
        assert_eq!(state(&comp).outputs[0].active_desktop, n);
    }
    key(&comp, "Super+1");
    let id = focused(&comp).id;
    key(&comp, "Super+Shift+3");
    assert!(state(&comp)
        .windows
        .iter()
        .any(|w| w.id == id && w.desktop == 3));
    for n in [2, 4, 5, 6, 7, 8, 9, 1] {
        action(&comp, &format!("window {id} move-to-desktop {n}"));
    }
    for n in 2..=9 {
        let id = focused(&comp).id;
        key(&comp, &format!("Super+Shift+{n}"));
        assert!(
            state(&comp)
                .windows
                .iter()
                .any(|w| w.id == id && w.desktop == n),
            "Super+Shift+{n}"
        );
        action(&comp, &format!("window {id} activate"));
    }

    // Terminal opacity only reacts on terminals.
    let foot = state(&comp)
        .windows
        .iter()
        .find(|w| w.app_id == "foot")
        .map(|w| w.id)
        .unwrap_or_default();
    action(&comp, &format!("window {foot} activate"));
    key(&comp, "Super+Next");
    key(&comp, "Super+KP_Next");
    assert!((focused(&comp).opacity - 0.8).abs() < 0.01);
    key(&comp, "Super+Prior");
    key(&comp, "Super+KP_Prior");
    assert!((focused(&comp).opacity - 0.9).abs() < 0.01);

    // Actions without a default key.
    action(&comp, "keep-above");
    assert!(focused(&comp).keep_above);
    key(&comp, "Super+t");
    action(&comp, "swap left");
    action(&comp, "focus-output right");
    key(&comp, "Super+t");

    // Screenshot key: saved by a worker thread, announced over IPC.
    let shots_events = subscribe(&comp);
    key(&comp, "Print");
    expect_event(&shots_events, "screenshot saved", |e| {
        matches!(e, pinkstar_ipc::Event::ScreenshotSaved { .. })
    });
    let shots = comp.dir.join("Bilder/Bildschirmfotos");
    assert!(
        std::fs::read_dir(&shots).map(|d| d.count()).unwrap_or(0) > 0,
        "Print"
    );

    // Super alone asks the shell for the start menu.
    let socket = comp.dir.join("comp.sock");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let Ok(mut c) = Ipc::connect(&socket) else {
            return;
        };
        if c.request(&Request::Subscribe).is_err() {
            return;
        }
        while let Ok(event) = c.next_event() {
            if matches!(event, pinkstar_ipc::Event::Custom { ref name } if name == "start-menu-toggle")
                && tx.send(()).is_err()
            {
                return;
            }
        }
    });
    std::thread::sleep(Duration::from_millis(100));
    // Super held for the wheel or a click is no tap.
    for (button, scroll) in [(None, 1), (Some("left"), 0)] {
        key(&comp, "Super-down");
        let r = ipc(
            &comp,
            &Request::InjectPointer {
                x: 5.0,
                y: 5.0,
                button: button.map(str::to_owned),
                scroll,
            },
        );
        assert!(r.ok, "{:?}", r.error);
        key(&comp, "Super-up");
        assert!(
            rx.recv_timeout(Duration::from_millis(300)).is_err(),
            "Super with the pointer opened the start menu"
        );
    }
    key(&comp, "Super");
    assert!(
        rx.recv_timeout(Duration::from_secs(2)).is_ok(),
        "Super alone"
    );

    // Both close keys ask the focused window to close.
    let focused_id = focused(&comp).id;
    key(&comp, "Super+q");
    key(&comp, "Super+Shift+q");
    let mut asked = 0;
    for w in &mut windows {
        let _ = w.queue.roundtrip(&mut w.app);
        if w.app.close_requested {
            asked += 1;
        }
    }
    assert!(asked >= 1, "close of window {focused_id}");
}

/// Pixman too keeps a picture of a closing window and fades it out.
#[test]
fn closing_window_fades_out_with_pixman() {
    let comp = start("close-fade");
    let (x, y) = (SIZE.0 as u32 / 2 + 100, SIZE.1 as u32 / 2 + 60);
    let background = pixel(&comp, x, y);
    let mut w = open_window(&comp, "fading");
    w.draw([255, 255, 255, 255]);
    wait_pixel(&comp, x, y, [255, 255, 255], "window");
    let Window {
        conn,
        toplevel,
        xdg,
        surface,
        ..
    } = w;
    toplevel.destroy();
    xdg.destroy();
    surface.destroy();
    let _ = conn.flush();
    std::thread::sleep(Duration::from_millis(40));
    let fading = pixel(&comp, x, y);
    assert!(
        fading[0] > background[0] + 40,
        "no fade-out: {fading:?} vs background {background:?}"
    );
    std::thread::sleep(Duration::from_millis(500));
    let gone = pixel(&comp, x, y);
    assert!(
        close_to(gone, [background[0], background[1], background[2]], 3),
        "{gone:?}"
    );
}

/// What comes to lie under a resting pointer gets it without a movement.
#[test]
fn a_resting_pointer_follows_the_scene() {
    let comp = start("rest");
    let mut lower = open_window(&comp, "unten");
    lower.draw([200, 200, 200, 255]);
    let mut upper = open_window(&comp, "oben");
    upper.draw([100, 100, 100, 255]);
    let at = |id: &str| {
        let s = state(&comp);
        s.windows
            .iter()
            .find(|w| w.app_id == id)
            .map(|w| (w.x, w.y, w.width, w.height))
            .unwrap_or_else(|| panic!("no window {id}"))
    };
    let (a, b) = (at("unten"), at("oben"));
    let mid = |p: i32, pw: i32, q: i32, qw: i32| f64::from((p.max(q) + (p + pw).min(q + qw)) / 2);
    let r = ipc(
        &comp,
        &pinkstar_ipc::Request::InjectPointer {
            x: mid(a.0, a.2, b.0, b.2),
            y: mid(a.1, a.3, b.1, b.3),
            button: None,
            scroll: 0,
        },
    );
    assert!(r.ok, "{:?}", r.error);
    upper.wait_for("the pointer on the upper window", |app| app.pointer_focus);
    lower.sync();
    assert!(!lower.app.pointer_focus);

    upper.toplevel.destroy();
    upper.xdg.destroy();
    upper.surface.destroy();
    let _ = upper.conn.flush();
    lower.wait_for("the pointer on the lower window", |app| app.pointer_focus);

    action(&comp, "desktop 2");
    lower.wait_for("the pointer to leave", |app| !app.pointer_focus);
    action(&comp, "desktop 1");
    lower.wait_for("the pointer to come back", |app| app.pointer_focus);
}

/// Everything the window menu offers works on a given window over IPC,
/// also when that window is not the focused one.
#[test]
fn window_menu_actions_over_ipc() {
    let comp = start("window-menu");
    let mut target = open_window(&comp, "target");
    target.draw([60, 60, 60, 255]);
    let mut other = open_window(&comp, "other");
    other.draw([90, 90, 90, 255]);
    std::thread::sleep(Duration::from_millis(300));
    let find = |comp: &Compositor| {
        state(comp)
            .windows
            .into_iter()
            .find(|w| w.app_id == "target")
            .unwrap_or_else(|| panic!("target window missing"))
    };
    let id = find(&comp).id;
    assert!(!find(&comp).focused);
    action(&comp, &format!("window {id} keep-above"));
    assert!(find(&comp).keep_above);
    action(&comp, "toggle-tiling");
    action(&comp, &format!("window {id} toggle-floating"));
    assert!(find(&comp).floating);
    action(&comp, &format!("window {id} toggle-floating"));
    assert!(!find(&comp).floating);
    action(&comp, "toggle-tiling");
    action(&comp, &format!("window {id} move-to-desktop 4"));
    assert_eq!(find(&comp).desktop, 4);
    action(&comp, &format!("window {id} close"));
    target.wait_for("close request", |a| a.close_requested);
}

/// `logout` asks every window to close and ends once they are gone.
#[test]
fn logout_closes_windows_politely_then_ends() {
    let mut comp = start("logout");
    let mut w = open_window(&comp, "editor");
    w.draw([50, 50, 50, 255]);
    std::thread::sleep(Duration::from_millis(200));
    action(&comp, "logout");
    w.wait_for("close request", |a| a.close_requested);
    // Still running: the window has not closed yet.
    assert!(matches!(comp.child.try_wait(), Ok(None)));
    let Window {
        conn,
        toplevel,
        xdg,
        surface,
        ..
    } = w;
    toplevel.destroy();
    xdg.destroy();
    surface.destroy();
    let _ = conn.flush();
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    loop {
        if let Ok(Some(status)) = comp.child.try_wait() {
            assert!(status.success(), "{status:?}");
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "compositor did not end"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}
