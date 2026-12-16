// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The dialog of the polkit agent: who wants what, and the password for it.

pub mod dialog;
pub mod model;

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
