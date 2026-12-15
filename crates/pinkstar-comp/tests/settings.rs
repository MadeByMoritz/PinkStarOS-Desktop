// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The compositor follows input.toml live: a saved file changes the keymap
//! and the key repeat of connected clients without a restart.

mod common;

use std::time::Duration;

use common::*;

const INPUT_DE: &str =
    "version = 1\n[keyboard]\nlayouts = [\"de\"]\nrepeat_delay = 600\nrepeat_rate = 25\n";
const INPUT_US: &str = "version = 1\n[keyboard]\nlayouts = [\"us\", \"de\"]\nvariants = [\"intl\"]\nrepeat_delay = 250\nrepeat_rate = 40\n";

fn write_atomically(comp: &Compositor, name: &str, text: &str) {
    let dir = comp.dir.join("config/pinkstaros");
    let tmp = dir.join(format!(".{name}.tmp"));
    std::fs::write(&tmp, text).unwrap_or_else(|e| panic!("{e}"));
    std::fs::rename(&tmp, dir.join(name)).unwrap_or_else(|e| panic!("{e}"));
}

/// The group names of a keymap (one per layout), e.g. `German`.
fn symbols(keymap: &str) -> String {
    keymap
        .lines()
        .filter(|l| l.contains("name[Group") || l.contains("name[group"))
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn keyboard_settings_apply_live() {
    let comp = start_with("input", &[], &[("config/pinkstaros/input.toml", INPUT_DE)]);
    let mut w = open_window(&comp, "kbd");
    w.draw([10, 10, 10, 255]);
    w.wait_for("keyboard focus", |a| a.keyboard_focus && a.repeat.is_some());
    assert_eq!(w.app.repeat, Some((25, 600)));
    let first = w.app.keymaps.len();
    assert!(first >= 1);
    let start_symbols = symbols(&w.app.keymaps[first - 1]);
    assert!(start_symbols.contains("=\"German\""), "{start_symbols}");
    assert!(!start_symbols.contains("Group2"), "{start_symbols}");

    write_atomically(&comp, "input.toml", INPUT_US);
    w.wait_for("new repeat info", |a| a.repeat == Some((40, 250)));
    w.wait_for("new keymap", |a| a.keymaps.len() > first);
    let keymap = w.app.keymaps.last().cloned().unwrap_or_default();
    let new_symbols = symbols(&keymap);
    assert!(new_symbols.contains("English (US, intl"), "{new_symbols}");
    assert!(new_symbols.contains("Group2]=\"German\""), "{new_symbols}");

    // Bindings still work with the new keymap.
    key(&comp, "Super+2");
    assert_eq!(state(&comp).outputs[0].active_desktop, 2);
}

#[test]
fn broken_input_file_keeps_working_keymap() {
    let comp = start_with(
        "input-broken",
        &[],
        &[("config/pinkstaros/input.toml", INPUT_DE)],
    );
    let mut w = open_window(&comp, "kbd");
    w.draw([10, 10, 10, 255]);
    w.wait_for("keyboard focus", |a| a.keyboard_focus && a.repeat.is_some());
    // Unparsable text: defaults (de, 600/25) apply, nothing crashes.
    write_atomically(&comp, "input.toml", "[keyboard\nlayouts = ");
    std::thread::sleep(Duration::from_millis(400));
    w.sync();
    assert_eq!(w.app.repeat, Some((25, 600)));
    assert_eq!(state(&comp).outputs.len(), 1);
}
