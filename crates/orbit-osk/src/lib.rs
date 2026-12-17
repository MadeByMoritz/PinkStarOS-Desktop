// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The keyboard on the screen: for touch screens, and for who cannot use a
//! keyboard. `orbit-osk` shows it on the desktop, the lock screen uses the
//! widget itself.

pub mod keyboard;
pub mod legends;

pub use keyboard::{register_icons, Keyboard, Stroke};
pub use legends::Legends;

pub const CATALOG_EN: &str = include_str!("../i18n/en.toml");

#[cfg(test)]
mod tests {
    #[test]
    fn every_text_is_translated() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        orbit_i18n::check::assert_complete(&src, super::CATALOG_EN);
    }
}
