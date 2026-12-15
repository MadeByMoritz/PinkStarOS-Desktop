// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The settings application of the PinkStarOS desktop.
//!
//! Everything a user changes here ends up in the files of
//! `pinkstar-settings` (`desktop.toml`, `input.toml`, `background.toml`),
//! in `compositor.toml` (outputs, key bindings), in the system
//! services (NetworkManager, BlueZ, the sound server, timedated, power
//! profiles, AccountsService) or in `mimeapps.list`. The [`backend`] hides
//! where a value really goes, so `--demo` runs the same pages against a fake
//! system that keeps all writes in memory.
//!
//! - [`catalog`]: the categories, their searchable settings and the search.
//! - [`files`]: reading and writing the settings files (disk or memory).
//! - [`backend`]: system state snapshots and the commands that change them.
//! - [`model`]: pure logic (key bindings, TOML line editing, display
//!   arrangement, avatar cropping, keyboard layouts, password checks).
//! - [`ui`]: the window: sidebar, search and the pages.

pub mod args;
pub mod backend;
pub mod catalog;
pub mod files;
pub mod model;
pub mod ui;

/// The English texts; the German ones are the source.
pub const CATALOG_EN: &str = include_str!("../i18n/en.toml");

#[cfg(test)]
mod tests {
    #[test]
    fn english_catalog_is_complete() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        pinkstar_i18n::check::assert_complete(&src, super::CATALOG_EN);
    }
}
