// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Mice, touchpads and pointing sticks get what the settings say. Each option
//! exists only on some devices; libinput refuses the others.

use pinkstar_settings::{
    ClickMethod, InputSettings, Pointer, Touchpad, TouchpadScroll, TouchpadUse,
};
use smithay::reexports::input::{
    AccelProfile, ClickMethod as Click, Device, DeviceConfigResult, DragLockState, ScrollMethod,
    SendEventsMode,
};
use tracing::debug;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Mouse,
    Touchpad,
    /// The little stick between the keys.
    Stick,
}

fn kind(device: &Device) -> Kind {
    // Only touchpads know taps of fingers, and only sticks scroll while a
    // button is held without being told to.
    if device.config_tap_finger_count() > 0 {
        Kind::Touchpad
    } else if device.config_scroll_default_method() == Some(ScrollMethod::OnButtonDown) {
        Kind::Stick
    } else {
        Kind::Mouse
    }
}

struct Applied {
    names: Vec<&'static str>,
}

impl Applied {
    fn note(&mut self, name: &'static str, result: DeviceConfigResult) {
        if result.is_ok() {
            self.names.push(name);
        }
    }
}

pub fn configure(device: &mut Device, settings: &InputSettings) {
    let kind = kind(device);
    let mut done = Applied { names: Vec::new() };
    common(device, kind, &settings.pointer, &mut done);
    if kind == Kind::Touchpad {
        touchpad(device, &settings.pointer, &settings.touchpad, &mut done);
    }
    if !done.names.is_empty() {
        debug!(device = %device.name(), ?kind, applied = ?done.names, "pointer settings");
    }
}

fn common(device: &mut Device, kind: Kind, p: &Pointer, done: &mut Applied) {
    let natural = if kind == Kind::Mouse {
        p.natural_scroll
    } else {
        p.touchpad_scroll == TouchpadScroll::PinkStarOS
    };
    if device.config_scroll_has_natural_scroll() {
        done.note(
            "natural-scroll",
            device.config_scroll_set_natural_scroll_enabled(natural),
        );
    }
    if device.config_accel_is_available() {
        let profile = if p.acceleration {
            AccelProfile::Adaptive
        } else {
            AccelProfile::Flat
        };
        if device.config_accel_profiles().contains(&profile) {
            done.note("acceleration", device.config_accel_set_profile(profile));
        }
        if kind != Kind::Touchpad {
            done.note("speed", device.config_accel_set_speed(p.speed));
        }
    }
    if device.config_left_handed_is_available() {
        done.note("left-handed", device.config_left_handed_set(p.left_handed));
    }
    if device.config_middle_emulation_is_available() {
        // Some devices need it to have a middle button at all.
        let on = p.middle_emulation || device.config_middle_emulation_default_enabled();
        done.note("middle", device.config_middle_emulation_set_enabled(on));
    }
}

fn touchpad(device: &mut Device, p: &Pointer, t: &Touchpad, done: &mut Applied) {
    let modes = device.config_send_events_modes();
    let mode = match t.enabled {
        TouchpadUse::Always => SendEventsMode::ENABLED,
        TouchpadUse::WithoutMouse if modes.contains(SendEventsMode::DISABLED_ON_EXTERNAL_MOUSE) => {
            SendEventsMode::DISABLED_ON_EXTERNAL_MOUSE
        }
        TouchpadUse::WithoutMouse => SendEventsMode::ENABLED,
        TouchpadUse::Never => SendEventsMode::DISABLED,
    };
    done.note("use", device.config_send_events_set_mode(mode));
    if device.config_accel_is_available() {
        done.note("speed", device.config_accel_set_speed(t.speed));
    }
    done.note("tap", device.config_tap_set_enabled(p.tap_to_click));
    done.note("tap-drag", device.config_tap_set_drag_enabled(t.tap_drag));
    let lock = if t.drag_lock {
        DragLockState::EnabledTimeout
    } else {
        DragLockState::Disabled
    };
    done.note("drag-lock", device.config_tap_set_drag_lock_enabled(lock));
    if device.config_dwt_is_available() {
        done.note(
            "typing",
            device.config_dwt_set_enabled(t.disable_while_typing),
        );
    }
    let click = match t.click {
        ClickMethod::Automatic => device.config_click_default_method(),
        ClickMethod::Areas => Some(Click::ButtonAreas),
        ClickMethod::Fingers => Some(Click::Clickfinger),
    };
    if let Some(click) = click.filter(|c| device.config_click_methods().contains(c)) {
        done.note("click", device.config_click_set_method(click));
    }
    let wanted = if t.edge_scroll {
        ScrollMethod::Edge
    } else {
        ScrollMethod::TwoFinger
    };
    let methods = device.config_scroll_methods();
    // Old touchpads that feel only one finger scroll at the edge.
    let method = Some(wanted)
        .filter(|m| methods.contains(m))
        .or_else(|| device.config_scroll_default_method());
    if let Some(method) = method {
        done.note("scroll", device.config_scroll_set_method(method));
    }
}
