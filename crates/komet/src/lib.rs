// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Komet, the terminal of the PinkStarOS desktop.
//!
//! The emulation lives in `pinkstar-term`; this crate draws its cells with
//! the widget kit and adds the window around them: tabs, scroll bar,
//! search, menus, settings.

pub mod args;
pub mod boxdraw;
pub mod config;
pub mod font;
pub mod keymap;
pub mod open;
pub mod procinfo;
pub mod quote;
pub mod render;
pub mod settings_ui;
pub mod shell;
pub mod shellint;
pub mod strings;
pub mod tabbar;
pub mod view;
pub mod watch;
pub mod window;
pub mod zoom;

/// English texts; German is the source language.
pub const CATALOG_EN: &str = include_str!("../i18n/en.toml");

#[cfg(test)]
mod catalog_tests {
    #[test]
    fn english_catalog_is_complete() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        pinkstar_i18n::check::assert_complete(&src, super::CATALOG_EN);
    }
}
