// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Shared user settings of the PinkStarOS desktop.
//!
//! All parts of the desktop (compositor, panel, notifications, lock screen,
//! settings app) read their user settings through this crate, so there is one
//! place that knows where the files live and how they are migrated.
//!
//! - [`document`]: version handling, migration chains and section parsing that
//!   never fail: a broken file yields defaults plus a [`Warning`].
//! - [`atomic`]: crash safe writing (temporary file, `fsync`, `rename`).
//! - [`watch`]: live reload through a single pollable file descriptor with
//!   debounced change reports per file and section.
//! - [`sections`]: the typed settings and the files they are stored in.
//! - [`language`]: the language of the desktop for its programs and those of
//!   others.
//! - [`background`]: the background rotation and the rendering of a
//!   background source for an output.
//!
//! The files are `$XDG_CONFIG_HOME/pinkstaros/*.toml`; the [`Store`] reads and
//! writes them.

pub mod access;
pub mod atomic;
pub mod background;
pub mod color;
pub mod corners;
pub mod document;
mod keymap;
pub mod language;
pub mod night;
pub mod notify;
pub mod proxy;
pub mod search;
pub use keymap::{key_targets, symbol_name, valid_target};
pub mod sections;
mod store;
pub mod touchpad;
pub mod watch;

pub use color::Rgb;
pub use corners::{Corner, Corners};
pub use document::{Schema, Warning, WarningKind};
pub use night::{Night, NightMode};
pub use notify::{Notifications, Sounds};
pub use proxy::{Proxy, ProxyMode};
pub use search::Search;
pub use sections::{
    Appearance, BackgroundSettings, Bluetooth, DefaultApps, DesktopSettings, Desktops, Drives,
    Idle, InputSettings, Keyboard, Language, Locale, Panel, PanelPosition, PlugAction, Pointer,
    SettingsFile, ThemeChoice, Time, TouchpadScroll, WeekStart,
};
pub use store::{Loaded, Store};
pub use touchpad::{CircleScroll, ClickMethod, Gestures, Side, Touchpad, TouchpadUse};
pub use watch::{Change, Watcher};

/// English texts; German is the source language. [`language::apply`]
/// registers them.
pub const CATALOG_EN: &str = include_str!("../i18n/en.toml");

/// DRM connector families used for built-in displays.
pub fn internal_panel(name: &str) -> bool {
    ["eDP", "LVDS", "DSI"].iter().any(|p| name.starts_with(p))
}

#[cfg(test)]
mod panel_tests {
    #[test]
    fn only_internal_panels_follow_the_sensor() {
        for name in ["eDP-1", "LVDS-1", "DSI-2"] {
            assert!(super::internal_panel(name));
        }
        for name in ["DP-1", "HDMI-A-1", "Virtual-1"] {
            assert!(!super::internal_panel(name));
        }
    }
}
