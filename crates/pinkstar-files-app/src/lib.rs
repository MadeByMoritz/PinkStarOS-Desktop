// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The file manager of the PinkStarOS desktop.

pub mod args;
pub mod clipboard;
pub mod entry;
pub mod history;
pub mod launch;
pub mod loader;
pub mod location;
pub mod mimetext;
pub mod model;
pub mod ops;
pub mod rename;
pub mod state;
pub mod tabs;
pub mod text;
pub mod thumbs;
pub mod ui;
pub mod undo;
pub mod watch;

/// English texts; German is the source language.
pub const CATALOG_EN: &str = include_str!("../i18n/en.toml");

#[cfg(test)]
mod tests {
    #[test]
    fn english_catalog_is_complete() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        pinkstar_i18n::check::assert_complete(&src, super::CATALOG_EN);
    }
}
