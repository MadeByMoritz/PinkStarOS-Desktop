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
