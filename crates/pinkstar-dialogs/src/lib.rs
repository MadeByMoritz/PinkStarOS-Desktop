// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The dialogs other programs ask for through the desktop portal: open a
//! file or folder, and save as.

pub mod chooser;
pub mod model;
pub mod share;
pub mod shell;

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
