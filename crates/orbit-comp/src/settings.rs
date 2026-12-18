// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The shared desktop settings the compositor follows: `input.toml`,
//! `desktop.toml` and `background.toml` of `orbit-settings`.
//!
//! One [`Watcher`] covers all three files. A change is applied at once:
//! a new keymap and repeat rate for the keyboard, new libinput options for
//! every pointer device, animations on or off, a new background.

use orbit_settings::{
    Change, DesktopSettings, InputSettings, Keyboard, Pointer, SettingsFile, Store, Watcher,
};
use smithay::input::keyboard::XkbConfig;
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{Interest, LoopHandle, Mode, PostAction};
use tracing::{info, warn};

use crate::deco::theme::Look;
use crate::state::Comp;

pub struct Settings {
    pub store: Store,
    pub input: InputSettings,
    pub desktop: DesktopSettings,
    pub(crate) rotation: Option<crate::rotation::Rotation>,
    watcher: Option<Watcher>,
}

fn load<F: SettingsFile>(store: &Store) -> F {
    let loaded = store.load::<F>();
    for w in &loaded.warnings {
        warn!("settings: {w}");
    }
    loaded.value
}

impl Settings {
    pub fn load(store: Store) -> Self {
        Self {
            input: load(&store),
            desktop: load(&store),
            store,
            watcher: None,
            rotation: None,
        }
    }

    /// Start following changes of the settings files.
    pub fn watch(lh: &LoopHandle<'static, Comp>, comp: &mut Comp) {
        let watcher = match comp.settings.store.watch() {
            Ok(w) => w,
            Err(e) => {
                warn!("settings live reload disabled: {e}");
                return;
            }
        };
        let fd = match std::os::fd::AsFd::as_fd(&watcher).try_clone_to_owned() {
            Ok(fd) => fd,
            Err(e) => {
                warn!("settings live reload disabled: {e}");
                return;
            }
        };
        let inserted = lh.insert_source(
            Generic::new(fd, Interest::READ, Mode::Level),
            |_, _, comp| {
                let changes = comp
                    .settings
                    .watcher
                    .as_mut()
                    .map(Watcher::dispatch)
                    .unwrap_or_default();
                if !changes.is_empty() {
                    comp.settings_changed(&changes);
                }
                Ok(PostAction::Continue)
            },
        );
        match inserted {
            Ok(_) => comp.settings.watcher = Some(watcher),
            Err(e) => warn!("settings live reload disabled: {e}"),
        }
    }
}

/// The XKB names of a keyboard setting.
pub fn xkb_names(keyboard: &Keyboard) -> (String, String, Option<String>) {
    let options = (!keyboard.options.is_empty()).then(|| keyboard.options.clone());
    (keyboard.xkb_layout(), keyboard.xkb_variant(), options)
}

impl Comp {
    /// Keyboard settings in effect: those of a not yet migrated
    /// `compositor.toml` given with `--config`, otherwise `input.toml`.
    pub fn keyboard_settings(&self) -> &Keyboard {
        self.config
            .legacy
            .input
            .as_ref()
            .map(|i| &i.keyboard)
            .unwrap_or(&self.settings.input.keyboard)
    }

    pub fn pointer_settings(&self) -> &Pointer {
        self.config
            .legacy
            .input
            .as_ref()
            .map(|i| &i.pointer)
            .unwrap_or(&self.settings.input.pointer)
    }

    /// Everything about mice and touchpads.
    pub fn input_settings(&self) -> InputSettings {
        InputSettings {
            pointer: self.pointer_settings().clone(),
            ..self.settings.input.clone()
        }
    }

    pub fn animations_enabled(&self) -> bool {
        self.config
            .legacy
            .animations
            .unwrap_or(self.settings.desktop.appearance.animations)
    }

    /// Give the keyboard the current keymap and repeat rate.
    pub fn apply_keyboard_settings(&mut self) {
        let keyboard = self.keyboard_settings().clone();
        let Some(handle) = self.seat.get_keyboard() else {
            return;
        };
        let (layout, variant, options) = xkb_names(&keyboard);
        let xkb = XkbConfig {
            rules: "",
            model: &keyboard.model,
            layout: &layout,
            variant: &variant,
            options,
        };
        let result = if let Some(map) = keyboard.custom_map() {
            handle.set_keymap_from_string(self, map)
        } else {
            handle.set_xkb_config(self, xkb)
        };
        if let Err(e) = result {
            warn!(%layout, %variant, "keyboard layout rejected, keeping the old one: {e:?}");
        }
        self.start_num_lock();
        self.tell_layout();
        handle.change_repeat_info(keyboard.repeat_rate as i32, keyboard.repeat_delay as i32);
        info!(%layout, %variant, rate = keyboard.repeat_rate, delay = keyboard.repeat_delay, "keyboard settings applied");
    }

    /// Apply changed settings files.
    pub fn settings_changed(&mut self, changes: &[Change]) {
        for change in changes {
            info!(file = %change.file, sections = ?change.sections, "settings changed");
            match change.file.as_str() {
                f if f == InputSettings::SCHEMA.file_name => {
                    let old = self.settings.input.clone();
                    self.settings.input = load(&self.settings.store);
                    if self.config.legacy.input.is_some() {
                        warn!("input.toml ignored while --config holds an [input] section");
                        continue;
                    }
                    if old.keyboard != self.settings.input.keyboard {
                        let mut before = old.keyboard.clone();
                        let after = &self.settings.input.keyboard;
                        before.repeat_rate = after.repeat_rate;
                        before.repeat_delay = after.repeat_delay;
                        if before == *after {
                            if let Some(handle) = self.seat.get_keyboard() {
                                handle.change_repeat_info(
                                    after.repeat_rate as i32,
                                    after.repeat_delay as i32,
                                );
                            }
                        } else {
                            self.apply_keyboard_settings();
                        }
                    }
                    let new = &self.settings.input;
                    if old.pointer != new.pointer || old.touchpad != new.touchpad {
                        crate::backend::apply_input_config(self);
                    }
                    let now = self.settings.input.pointer.double_click_ms;
                    if old.pointer.double_click_ms != now {
                        self.refresh_xsettings();
                    }
                }
                f if f == DesktopSettings::SCHEMA.file_name => {
                    // Running animations end within 200 ms by themselves;
                    // the flag only decides about new ones.
                    let old_idle = self.settings.desktop.idle.clone();
                    let old_look = Look::of(&self.settings.desktop);
                    let old_access = self.settings.desktop.accessibility.clone();
                    self.settings.desktop = load(&self.settings.store);
                    self.refresh_xsettings();
                    self.follow_night();
                    self.follow_rotation();
                    self.follow_access(&old_access);
                    if old_look != Look::of(&self.settings.desktop) {
                        self.relayout_all();
                    }
                    self.desktop_count_changed();
                    if old_idle != self.settings.desktop.idle {
                        self.idle_settings_changed();
                    }
                }
                f if f == orbit_settings::BackgroundSettings::SCHEMA.file_name => {
                    self.background.reload();
                    crate::backend::queue_redraw_all(self);
                }
                _ => {}
            }
        }
    }
}
