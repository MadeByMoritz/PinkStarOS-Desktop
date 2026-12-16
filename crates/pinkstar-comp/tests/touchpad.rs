// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Circles on the touchpad become scrolling. The service is played by the
//! test; the settings come from files as in real life.

mod common;

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::time::Duration;

use common::*;

#[test]
fn circles_are_asked_for_as_the_settings_say() {
    let path = std::env::temp_dir().join(format!("pinkstar-pad-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let door = UnixListener::bind(&path).unwrap_or_else(|e| panic!("{e}"));
    std::env::set_var("PINKSTAR_TOUCHPAD_SOCKET", &path);
    let comp = start_with(
        "touchpad",
        &[],
        &[(
            "config/pinkstaros/input.toml",
            "version = 1\n[touchpad]\ncircle_scroll = \"on\"\n",
        )],
    );
    let (mut link, _) = door.accept().unwrap_or_else(|e| panic!("{e}"));
    let mut line = String::new();
    let _ = BufReader::new(&link).read_line(&mut line);
    assert_eq!(line, "all\n");

    let mut a = open_window(&comp, "reader");
    a.draw([0, 200, 0, 255]);
    let w = state(&comp).windows[0].clone();
    let r = ipc(
        &comp,
        &pinkstar_ipc::Request::InjectPointer {
            x: f64::from(w.x + 20),
            y: f64::from(w.y + 20),
            button: None,
            scroll: 0,
        },
    );
    assert!(r.ok, "{:?}", r.error);
    let _ = link.write_all(b"begin\nturn 0.5\nturn 0.5\nnonsense\nend\n");
    std::thread::sleep(Duration::from_millis(100));
    a.wait_for("scrolling", |app| (app.scrolled - 80.0).abs() < 1.0);
    let _ = std::fs::remove_file(&path);
}
