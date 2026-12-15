// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Shell of the PinkStarOS desktop: the panel with start menu, the
//! notification popups and the on-screen display.
//!
//! Everything is split in three layers: [`model`] holds the pure logic
//! (window list, status icons, start menu, search, calendar, notification
//! stack, OSD), [`ui`] the widgets that draw it with `pinkstar-kit`, and
//! the controllers that connect both to the compositor and the system
//! services.

pub mod backend;
pub mod bridge;
pub mod headless;
pub mod icons;
pub mod live;
pub mod model;
pub mod notifyd;
pub mod panel;
pub mod run;
pub mod setup;
pub mod surface;
pub mod ui;
pub mod user;
pub mod wayland;
