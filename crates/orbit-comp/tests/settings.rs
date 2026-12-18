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

/// Wait until the state looks as expected.
fn wait_state(comp: &Compositor, what: &str, done: impl Fn(&orbit_ipc::StateData) -> bool) {
    for _ in 0..100 {
        if done(&state(comp)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("{what}: {:?}", state(comp));
}

#[test]
fn fewer_desktops_take_effect_at_once_and_keep_the_windows() {
    let comp = start_with(
        "desktops",
        &[],
        &[(
            "config/pinkstaros/desktop.toml",
            "version = 2\n[desktops]\ncount = 5\n",
        )],
    );
    let mut w = open_window(&comp, "far");
    w.draw([10, 10, 10, 255]);
    assert_eq!(state(&comp).outputs[0].desktops.len(), 5);
    let id = focused(&comp).id;
    key(&comp, "Super+Shift+5");
    key(&comp, "Super+5");
    assert_eq!(state(&comp).outputs[0].active_desktop, 5);
    // There is no sixth.
    key(&comp, "Super+6");
    action(&comp, "desktop next");
    assert_eq!(state(&comp).outputs[0].active_desktop, 5);

    let on = |n: u8| {
        move |s: &orbit_ipc::StateData| {
            let o = &s.outputs[0];
            o.desktops.len() == usize::from(n)
                && o.active_desktop == n
                && s.focused == Some(id)
                && s.windows.iter().any(|w| w.id == id && w.desktop == n)
        }
    };
    write_atomically(
        &comp,
        "desktop.toml",
        "version = 2\n[desktops]\ncount = 2\n",
    );
    wait_state(&comp, "two desktops", on(2));
    write_atomically(
        &comp,
        "desktop.toml",
        "version = 2\n[desktops]\ncount = 9\n",
    );
    wait_state(&comp, "nine desktops", |s| {
        s.outputs[0].desktops.len() == 9 && s.outputs[0].active_desktop == 2
    });
}

#[test]
fn a_corner_acts_once_until_the_pointer_has_left() {
    let comp = start_with(
        "corner",
        &[],
        &[(
            "config/pinkstaros/input.toml",
            "version = 1\n[corners]\ntop_right = \"desktop next\"\n",
        )],
    );
    let point = |x: f64, y: f64| {
        let r = ipc(
            &comp,
            &orbit_ipc::Request::InjectPointer {
                x,
                y,
                button: None,
                scroll: 0,
            },
        );
        assert!(r.ok, "{:?}", r.error);
    };
    let desktop = || state(&comp).outputs[0].active_desktop;
    let right = f64::from(state(&comp).outputs[0].width);
    point(0.0, 0.0);
    assert_eq!(desktop(), 1, "this corner is not set up");
    point(right, 0.0);
    assert_eq!(desktop(), 2);
    point(right - 10.0, 5.0);
    point(right, 0.0);
    assert_eq!(desktop(), 2, "the pointer never left");
    point(right - 200.0, 200.0);
    point(right, 0.0);
    assert_eq!(desktop(), 3);
}

#[test]
fn a_window_comes_back_to_a_screen_that_has_fewer_desktops_by_now() {
    let comp = start_with(
        "desktops-home",
        &["--outputs", "2"],
        &[(
            "config/pinkstaros/desktop.toml",
            "version = 2\n[desktops]\ncount = 5\n",
        )],
    );
    let plug = || {
        let name = "HEADLESS-2".to_owned();
        let r = ipc(&comp, &orbit_ipc::Request::InjectHotplug { name });
        assert!(r.ok, "{:?}", r.error);
    };
    let mut w = open_window(&comp, "traveller");
    w.draw([10, 10, 10, 255]);
    let id = focused(&comp).id;
    action(&comp, &format!("window {id} move-to-output right"));
    action(&comp, &format!("window {id} move-to-desktop 5"));
    let held = |s: &orbit_ipc::StateData, output: &str, desktop: u8| {
        s.windows
            .iter()
            .any(|w| w.id == id && w.output == output && w.desktop == desktop)
            && s.outputs
                .iter()
                .any(|o| o.name == output && o.desktops.iter().any(|d| d.windows.contains(&id)))
    };
    wait_state(&comp, "on the second screen", |s| held(s, "HEADLESS-2", 5));
    plug();
    wait_state(&comp, "on the first screen", |s| held(s, "HEADLESS-1", 5));
    write_atomically(
        &comp,
        "desktop.toml",
        "version = 2\n[desktops]\ncount = 2\n",
    );
    wait_state(&comp, "two desktops", |s| held(s, "HEADLESS-1", 2));
    plug();
    wait_state(&comp, "back", |s| held(s, "HEADLESS-2", 2));
}

#[test]
fn jis_custom_map_reaches_clients_and_can_be_removed() {
    let input="version = 1\n[keyboard]\nlayouts = [\"jp\",\"kr\",\"ru\"]\nremap = { \"92\" = \"ISO_Level3_Shift\", \"94\" = \"F13\" }\n";
    let comp = start_with("jis", &[], &[("config/pinkstaros/input.toml", input)]);
    let mut w = open_window(&comp, "jis");
    w.draw([10, 10, 10, 255]);
    w.wait_for("Japanese keymap", |a| !a.keymaps.is_empty());
    let map = w.app.keymaps.last().cloned().unwrap_or_default();
    assert!(symbols(&map).contains("Japanese"));
    assert!(map
        .lines()
        .any(|l| l.contains("<MUHE>") && l.contains("F13")));
    let n = w.app.keymaps.len();
    write_atomically(&comp, "input.toml", INPUT_DE);
    w.wait_for("removed mapping", |a| a.keymaps.len() > n);
    assert!(
        symbols(w.app.keymaps.last().map(String::as_str).unwrap_or_default()).contains("German")
    );
}

#[test]
fn disabled_keys_do_not_reach_bindings_or_clients() {
    let input = "version = 1\n[keyboard]\nlayouts = [\"jp\"]\nremap = { \"41\" = \"NoSymbol\", \"3\" = \"NoSymbol\" }\n";
    let comp = start_with(
        "disabled-jis",
        &[],
        &[("config/pinkstaros/input.toml", input)],
    );
    let mut w = open_window(&comp, "disabled");
    w.draw([10, 10, 10, 255]);
    w.wait_for("keyboard focus", |a| {
        a.keyboard_focus && !a.keymaps.is_empty()
    });
    let first = w.app.keymaps.len();
    key(&comp, "Zenkaku_Hankaku");
    key(&comp, "Super+2");
    key(&comp, "a");
    w.wait_for("ordinary key", |a| a.keys.contains(&(30, false)));
    assert!(!w.app.keys.iter().any(|(code, _)| matches!(code, 41 | 3)));
    assert_eq!(state(&comp).outputs[0].active_desktop, 1);
    write_atomically(
        &comp,
        "input.toml",
        "version = 1\n[keyboard]\nlayouts = [\"jp\"]\n",
    );
    w.wait_for("restored keymap", |a| a.keymaps.len() > first);
    key(&comp, "Zenkaku_Hankaku");
    w.wait_for("restored key", |a| a.keys.contains(&(41, false)));
}
