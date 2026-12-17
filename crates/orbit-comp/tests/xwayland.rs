// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! X11 programs through XWayland: unmanaged windows (menus, tooltips) appear
//! where the program put them.

mod common;

use std::time::{Duration, Instant};

use common::*;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt, CreateWindowAux, WindowClass};
use x11rb::rust_connection::RustConnection;

/// Wait until XWayland runs and return its display number.
fn x_display(comp: &Compositor) -> u32 {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(n) = state(comp).xwayland_display {
            return n;
        }
        assert!(Instant::now() < deadline, "XWayland did not start");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// One X server at a time: servers that start at the same moment can pick
/// the same display number.
static ONE_SERVER: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn x_connect(display: u32) -> (RustConnection, usize) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match RustConnection::connect(Some(&format!(":{display}"))) {
            Ok(connection) => return connection,
            Err(e) => assert!(
                Instant::now() < deadline,
                "cannot connect to :{display}: {e}"
            ),
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn override_redirect_window_keeps_its_position() {
    if !std::path::Path::new("/usr/bin/Xwayland").exists() {
        eprintln!("Xwayland not installed, skipped");
        return;
    }
    let _one = ONE_SERVER.lock().unwrap_or_else(|e| e.into_inner());
    let comp = start("x11-menu");
    let display = x_display(&comp);
    let (conn, screen) = x_connect(display);
    let root = conn.setup().roots[screen].root;
    let id = conn.generate_id().unwrap_or_else(|e| panic!("{e}"));
    // A red "menu" at 300,200 in root coordinates.
    conn.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        id,
        root,
        300,
        200,
        120,
        80,
        0,
        WindowClass::INPUT_OUTPUT,
        x11rb::COPY_FROM_PARENT,
        &CreateWindowAux::new()
            .override_redirect(1)
            .background_pixel(0x00ff_0000),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    conn.map_window(id).unwrap_or_else(|e| panic!("{e}"));
    conn.flush().unwrap_or_else(|e| panic!("{e}"));

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let inside = pixel(&comp, 360, 240);
        if close_to(inside, [255, 0, 0], 8) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "menu not at its position: {inside:?}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    // Not drawn at the top left corner as well.
    let corner = pixel(&comp, 20, 20);
    assert!(!close_to(corner, [255, 0, 0], 40), "{corner:?}");
}

#[test]
fn xsettings_are_published() {
    use x11rb::protocol::xproto::AtomEnum;
    if !std::path::Path::new("/usr/bin/Xwayland").exists() {
        eprintln!("Xwayland not installed, skipped");
        return;
    }
    let _one = ONE_SERVER.lock().unwrap_or_else(|e| e.into_inner());
    let comp = start("x11-settings");
    let display = x_display(&comp);
    let (conn, _) = x_connect(display);
    let atom = |name: &str| {
        conn.intern_atom(false, name.as_bytes())
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.atom)
            .unwrap_or_else(|| panic!("atom {name}"))
    };
    let selection = atom("_XSETTINGS_S0");
    let property = atom("_XSETTINGS_SETTINGS");
    let deadline = Instant::now() + Duration::from_secs(5);
    let owner = loop {
        let owner = conn
            .get_selection_owner(selection)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.owner)
            .unwrap_or(0);
        if owner != 0 {
            break owner;
        }
        assert!(Instant::now() < deadline, "no XSETTINGS manager");
        std::thread::sleep(Duration::from_millis(50));
    };
    let reply = conn
        .get_property(false, owner, property, AtomEnum::ANY, 0, 4096)
        .ok()
        .and_then(|c| c.reply().ok())
        .unwrap_or_else(|| panic!("no _XSETTINGS_SETTINGS"));
    let text = String::from_utf8_lossy(&reply.value).into_owned();
    assert!(text.contains("Net/ThemeName"), "{text}");
    assert!(text.contains("PinkStarOS"), "{text}");
    assert!(text.contains("Moritz Beat 10.5"), "{text}");
}

#[test]
fn x11_clipboard_reaches_wayland_clients() {
    use x11rb::protocol::xproto::{
        Atom, AtomEnum, PropMode, SelectionNotifyEvent, SELECTION_NOTIFY_EVENT,
    };
    use x11rb::protocol::Event as XEvent;
    use x11rb::wrapper::ConnectionExt as _;
    if !std::path::Path::new("/usr/bin/Xwayland").exists() {
        eprintln!("Xwayland not installed, skipped");
        return;
    }
    let _one = ONE_SERVER.lock().unwrap_or_else(|e| e.into_inner());
    let comp = start("x11-clipboard");
    let display = x_display(&comp);
    let mut w = open_window(&comp, "reader");
    w.draw([30, 30, 30, 255]);
    w.watch_clipboard();
    w.wait_for("focus", |a| a.keyboard_focus);

    let (conn, screen) = x_connect(display);
    let root = conn.setup().roots[screen].root;
    let atom = |name: &str| -> Atom {
        conn.intern_atom(false, name.as_bytes())
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| r.atom)
            .unwrap_or_else(|| panic!("atom {name}"))
    };
    let clipboard = atom("CLIPBOARD");
    let utf8 = atom("UTF8_STRING");
    let targets = atom("TARGETS");
    let owner = conn.generate_id().unwrap_or_else(|e| panic!("{e}"));
    conn.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        owner,
        root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_ONLY,
        x11rb::COPY_FROM_PARENT,
        &CreateWindowAux::new(),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    conn.set_selection_owner(owner, clipboard, x11rb::CURRENT_TIME)
        .unwrap_or_else(|e| panic!("{e}"));
    conn.flush().unwrap_or_else(|e| panic!("{e}"));

    // Answer selection requests like an X11 program would.
    let text = "Grüße aus X11";
    std::thread::spawn(move || {
        while let Ok(event) = conn.wait_for_event() {
            let XEvent::SelectionRequest(req) = event else {
                continue;
            };
            let property = if req.target == targets {
                let list = [targets, utf8];
                let _ = conn.change_property32(
                    PropMode::REPLACE,
                    req.requestor,
                    req.property,
                    AtomEnum::ATOM,
                    &list,
                );
                req.property
            } else if req.target == utf8 {
                let _ = conn.change_property8(
                    PropMode::REPLACE,
                    req.requestor,
                    req.property,
                    utf8,
                    text.as_bytes(),
                );
                req.property
            } else {
                x11rb::NONE
            };
            let notify = SelectionNotifyEvent {
                response_type: SELECTION_NOTIFY_EVENT,
                sequence: 0,
                time: req.time,
                requestor: req.requestor,
                selection: req.selection,
                target: req.target,
                property,
            };
            let _ = conn.send_event(
                false,
                req.requestor,
                x11rb::protocol::xproto::EventMask::NO_EVENT,
                notify,
            );
            let _ = conn.flush();
        }
    });

    w.wait_for("offer from X11", |a| {
        a.clipboard
            .as_ref()
            .is_some_and(|(_, t)| t.iter().any(|m| m.starts_with("text/plain")))
    });
    let mime = w
        .app
        .clipboard
        .as_ref()
        .and_then(|(_, t)| t.iter().find(|m| m.starts_with("text/plain")).cloned())
        .unwrap_or_default();
    let data = w.read_clipboard(&mime);
    assert_eq!(String::from_utf8_lossy(&data), text);
}

/// Only the X11 window with the input focus gets keys from the X server.
#[test]
fn keys_reach_the_focused_x11_window() {
    use x11rb::protocol::xproto::EventMask;
    use x11rb::protocol::Event;
    if !std::path::Path::new("/usr/bin/Xwayland").exists() {
        eprintln!("Xwayland not installed, skipped");
        return;
    }
    let _one = ONE_SERVER.lock().unwrap_or_else(|e| e.into_inner());
    let comp = start("x11-keys");
    let display = x_display(&comp);
    let (conn, screen) = x_connect(display);
    let root = conn.setup().roots[screen].root;
    let open = || {
        let id = conn.generate_id().unwrap_or_else(|e| panic!("{e}"));
        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            id,
            root,
            0,
            0,
            300,
            200,
            0,
            WindowClass::INPUT_OUTPUT,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new()
                .background_pixel(0x0000_ff00)
                .event_mask(EventMask::KEY_PRESS | EventMask::FOCUS_CHANGE),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        conn.map_window(id).unwrap_or_else(|e| panic!("{e}"));
        conn.flush().unwrap_or_else(|e| panic!("{e}"));
        id
    };
    let wait = |what: &str, done: &dyn Fn(&Event) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            while let Some(event) = conn.poll_for_event().unwrap_or_else(|e| panic!("{e}")) {
                if done(&event) {
                    return;
                }
            }
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let first = open();
    wait(
        "focus on the first window",
        &|e| matches!(e, Event::FocusIn(f) if f.event == first),
    );
    key(&comp, "a");
    wait(
        "key in the first window",
        &|e| matches!(e, Event::KeyPress(k) if k.event == first),
    );
    let second = open();
    wait(
        "focus on the second window",
        &|e| matches!(e, Event::FocusIn(f) if f.event == second),
    );
    key(&comp, "b");
    wait(
        "key in the second window",
        &|e| matches!(e, Event::KeyPress(k) if k.event == second),
    );

    // A Wayland window takes the keyboard away and gives it back.
    let mut wayland = open_window(&comp, "wayland");
    wayland.draw([10, 10, 10, 255]);
    wayland.wait_for("focus on the Wayland window", |a| a.keyboard_focus);
    wait(
        "X11 focus gone",
        &|e| matches!(e, Event::FocusOut(f) if f.event == second),
    );
    drop(wayland);
    wait(
        "focus back",
        &|e| matches!(e, Event::FocusIn(f) if f.event == second),
    );
    key(&comp, "c");
    wait(
        "key after coming back",
        &|e| matches!(e, Event::KeyPress(k) if k.event == second),
    );
}

/// Splash screens and installers resize their own window.
#[test]
fn an_x11_window_may_change_its_size() {
    use x11rb::protocol::xproto::ConfigureWindowAux;
    if !std::path::Path::new("/usr/bin/Xwayland").exists() {
        eprintln!("Xwayland not installed, skipped");
        return;
    }
    let _one = ONE_SERVER.lock().unwrap_or_else(|e| e.into_inner());
    let comp = start("x11-size");
    let display = x_display(&comp);
    let (conn, screen) = x_connect(display);
    let root = conn.setup().roots[screen].root;
    let id = conn.generate_id().unwrap_or_else(|e| panic!("{e}"));
    conn.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        id,
        root,
        0,
        0,
        300,
        200,
        0,
        WindowClass::INPUT_OUTPUT,
        x11rb::COPY_FROM_PARENT,
        &CreateWindowAux::new().background_pixel(0x0000_ff00),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    conn.map_window(id).unwrap_or_else(|e| panic!("{e}"));
    conn.flush().unwrap_or_else(|e| panic!("{e}"));
    let wait_size = |w: u16, h: u16| {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let geo = conn
                .get_geometry(id)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|g| (g.width, g.height));
            let shown = state(&comp).windows.first().map(|w| (w.width, w.height));
            if geo == Some((w, h)) && shown.is_some_and(|s| (0..40).contains(&(s.0 - i32::from(w))))
            {
                return shown.unwrap_or_default();
            }
            assert!(Instant::now() < deadline, "{geo:?} {shown:?}, not {w}x{h}");
            std::thread::sleep(Duration::from_millis(30));
        }
    };
    let before = wait_size(300, 200);
    // Once the window is on screen with its first picture.
    std::thread::sleep(Duration::from_millis(200));
    conn.configure_window(id, &ConfigureWindowAux::new().width(520).height(340))
        .unwrap_or_else(|e| panic!("{e}"));
    conn.flush().unwrap_or_else(|e| panic!("{e}"));
    let after = wait_size(520, 340);
    assert_eq!((after.0 - before.0, after.1 - before.1), (220, 140));
}
