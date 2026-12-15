// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Screenshots of the window and the screen: file, clipboard and IPC event.

mod common;

use common::*;
use pinkstar_ipc::Event;

fn png_size(data: &[u8]) -> (u32, u32) {
    let reader = png::Decoder::new(std::io::Cursor::new(data))
        .read_info()
        .unwrap_or_else(|e| panic!("{e}"));
    (reader.info().width, reader.info().height)
}

#[test]
fn window_screenshot_goes_to_file_and_clipboard() {
    let comp = start("shot-window");
    let events = subscribe(&comp);
    let mut w = open_window(&comp, "shot");
    w.draw([0, 0, 200, 255]);
    w.watch_clipboard();
    w.wait_for("focus", |a| a.keyboard_focus);
    let info = focused(&comp);
    key(&comp, "Super+Print");
    let Event::ScreenshotSaved { path } = expect_event(&events, "saved", |e| {
        matches!(e, Event::ScreenshotSaved { .. })
    }) else {
        unreachable!()
    };
    assert!(
        path.contains("Bilder/Bildschirmfotos/Bildschirmfoto_"),
        "{path}"
    );
    let file = std::fs::read(&path).unwrap_or_else(|e| panic!("{e}"));
    // The frame with its decoration, at scale 1.
    assert_eq!(png_size(&file), (info.width as u32, info.height as u32));
    w.wait_for("clipboard offer", |a| {
        a.clipboard
            .as_ref()
            .is_some_and(|(_, t)| t.iter().any(|m| m == "image/png"))
    });
    let clip = w.read_clipboard("image/png");
    assert_eq!(clip, file, "clipboard holds the same PNG");
}

#[test]
fn screen_screenshot_has_the_output_size() {
    let comp = start("shot-screen");
    let events = subscribe(&comp);
    action(&comp, "screenshot");
    let Event::ScreenshotSaved { path } = expect_event(&events, "saved", |e| {
        matches!(e, Event::ScreenshotSaved { .. })
    }) else {
        unreachable!()
    };
    let file = std::fs::read(&path).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(png_size(&file), (SIZE.0 as u32, SIZE.1 as u32));
}
