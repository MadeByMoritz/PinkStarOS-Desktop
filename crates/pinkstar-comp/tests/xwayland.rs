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

#[test]
fn override_redirect_window_keeps_its_position() {
    if !std::path::Path::new("/usr/bin/Xwayland").exists() {
        eprintln!("Xwayland not installed, skipped");
        return;
    }
    let comp = start("x11-menu");
    let display = x_display(&comp);
    let (conn, screen) = RustConnection::connect(Some(&format!(":{display}")))
        .unwrap_or_else(|e| panic!("cannot connect to :{display}: {e}"));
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
    let comp = start("x11-settings");
    let display = x_display(&comp);
    let (conn, _) = RustConnection::connect(Some(&format!(":{display}")))
        .unwrap_or_else(|e| panic!("cannot connect to :{display}: {e}"));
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
    assert!(text.contains("Moritz Beat 10"), "{text}");
}
