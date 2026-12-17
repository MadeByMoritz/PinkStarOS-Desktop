// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The time zone of the place the computer is at.
//!
//! - [`place`]: asks GeoClue where that is.
//! - [`zones`]: which zone counts there, from the towns around.
//! - [`follow`]: the part of the session that puts both together, as long
//!   as the setting is on.

pub mod follow;
pub mod place;
pub mod zones;

/// English texts; German is the source language.
pub const CATALOG_EN: &str = include_str!("../i18n/en.toml");

/// Whether the location service is installed.
pub fn available() -> bool {
    let name = "dbus-1/system-services/org.freedesktop.GeoClue2.service";
    ["/usr/local/share", "/usr/share"]
        .iter()
        .any(|dir| std::path::Path::new(dir).join(name).exists())
}
