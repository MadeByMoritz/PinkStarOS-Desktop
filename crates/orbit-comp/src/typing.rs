// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The keyboard layouts in use: which one is active, on request one for
//! each window, num lock at the start, the lights of the keyboards, and
//! keys that the keyboard on the screen types.

use std::collections::HashMap;

use orbit_ipc::{Event, LayoutStep};
use smithay::backend::input::{InputTime, KeyState};
use smithay::input::keyboard::{Keycode, Layout, LedState};
use tracing::debug;

use crate::state::{Comp, WinId};

/// Codes of xkb lie this far above those of the kernel.
const XKB_OFFSET: u32 = 8;
/// Codes of keys a keyboard can have; buttons of mice come after them.
const KEYS: std::ops::RangeInclusive<u32> = 1..=255;

#[derive(Default)]
pub struct Typing {
    /// The layout last told to the programs of the shell.
    active: u32,
    /// Layouts of windows, while each has its own.
    windows: HashMap<WinId, u32>,
    /// Lights as last set, for keyboards plugged in later.
    pub leds: LedState,
}

/// The layout after a step from `now` among `count`.
fn step(now: u32, count: u32, step: LayoutStep) -> Result<u32, String> {
    let count = count.max(1);
    match step {
        LayoutStep::Next => Ok((now + 1) % count),
        LayoutStep::Previous => Ok((now + count - 1) % count),
        LayoutStep::To(n) if (1..=count).contains(&u32::from(n)) => Ok(u32::from(n) - 1),
        LayoutStep::To(n) => Err(format!("there is no layout {n}")),
    }
}

impl Comp {
    /// The active layout, counted from 0.
    pub fn layout(&mut self) -> u32 {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return 0;
        };
        keyboard.with_xkb_state(self, |cx| {
            cx.xkb().lock().map_or(0, |xkb| xkb.active_layout().0)
        })
    }

    pub fn layout_told(&self) -> u32 {
        self.typing.active
    }

    pub fn switch_layout(&mut self, to: LayoutStep) -> Result<(), String> {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return Ok(());
        };
        let (now, count) = keyboard.with_xkb_state(self, |cx| {
            cx.xkb().lock().map_or((0, 1), |xkb| {
                (xkb.active_layout().0, xkb.layouts().count() as u32)
            })
        });
        self.set_layout(step(now, count, to)?);
        Ok(())
    }

    fn set_layout(&mut self, layout: u32) {
        if let Some(keyboard) = self.seat.get_keyboard() {
            keyboard.with_xkb_state(self, |mut cx| cx.set_layout(Layout(layout)));
        }
        self.tell_layout();
    }

    /// Tells the shell when the layout changed, also by a key of xkb.
    pub fn tell_layout(&mut self) {
        let active = self.layout();
        if active != self.typing.active {
            self.typing.active = active;
            self.ipc_broadcast(Event::KeyboardLayout { active });
        }
    }

    /// The keyboard goes from one window to another: with a layout for
    /// each window, put the old one aside and take up that of the new.
    pub fn layout_follows(&mut self, from: Option<WinId>, to: Option<WinId>) {
        if !self.keyboard_settings().layout_per_window {
            self.typing.windows.clear();
            return;
        }
        if from == to {
            return;
        }
        let now = self.layout();
        if let Some(from) = from {
            self.typing.windows.insert(from, now);
        }
        self.typing
            .windows
            .retain(|id, _| self.windows.contains_key(id));
        let Some(to) = to else { return };
        let wanted = self.typing.windows.get(&to).copied().unwrap_or(0);
        if wanted != now {
            self.set_layout(wanted);
        }
    }

    /// Switches num lock on if the settings say so.
    pub fn start_num_lock(&mut self) {
        if !self.keyboard_settings().num_lock {
            return;
        }
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let mut state = keyboard.modifier_state();
        if !state.num_lock {
            state.num_lock = true;
            keyboard.set_modifier_state(state);
            keyboard.advertise_modifier_state(self);
            let leds = keyboard.led_state();
            self.show_leds(leds);
        }
    }

    /// Lights on the keyboards for caps, num and scroll lock.
    pub fn show_leds(&mut self, leds: LedState) {
        if self.typing.leds == leds {
            return;
        }
        self.typing.leds = leds;
        crate::backend::show_leds(self, leds);
    }

    /// A key of the keyboard on the screen goes down or up. `code` is that
    /// of the kernel.
    pub fn type_key(&mut self, code: u32, pressed: bool) -> Result<(), String> {
        if !KEYS.contains(&code) {
            return Err(format!("{code} is no key"));
        }
        if self.lock.is_locked() || self.greeter {
            return Err("the session is locked".into());
        }
        debug!(code, pressed, "key of the keyboard on the screen");
        let state = if pressed {
            KeyState::Pressed
        } else {
            KeyState::Released
        };
        self.handle_key(Keycode::new(code + XKB_OFFSET), state, InputTime::now());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_go_round() {
        assert_eq!(step(0, 3, LayoutStep::Next), Ok(1));
        assert_eq!(step(2, 3, LayoutStep::Next), Ok(0));
        assert_eq!(step(0, 3, LayoutStep::Previous), Ok(2));
        assert_eq!(step(0, 3, LayoutStep::To(3)), Ok(2));
        assert!(step(0, 3, LayoutStep::To(4)).is_err());
        assert!(step(0, 3, LayoutStep::To(0)).is_err());
        assert_eq!(step(0, 0, LayoutStep::Next), Ok(0));
    }
}
