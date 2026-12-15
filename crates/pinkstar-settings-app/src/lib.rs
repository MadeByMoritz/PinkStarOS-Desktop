// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The settings application of the PinkStarOS desktop.
//!
//! Everything a user changes here ends up in the files of
//! `pinkstar-settings` (`desktop.toml`, `input.toml`, `background.toml`),
//! in `compositor.toml` (outputs, key bindings), in the system
//! services or in `mimeapps.list`.
//!
//! - [`catalog`]: the categories, their searchable settings and the search.
//! - [`files`]: reading and writing the settings files (disk or memory).
//! - [`model`]: pure logic (key bindings, TOML line editing, display
//!   arrangement, avatar cropping, keyboard layouts, `passwd` dialogue).

pub mod args;
pub mod catalog;
pub mod files;
pub mod model;
