// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Shared widget kit of the PinkStarOS desktop.
//!
//! The kit renders on the CPU: a retained tree of widgets measures, lays out
//! and paints itself into a pixel buffer with tiny-skia, text comes from
//! cosmic-text with the embedded Moritz fonts and icons from resvg. Input
//! arrives as backend independent [`event::Event`]s, output is the frame
//! buffer plus the damaged rectangles, so everything runs headless in tests
//! and the gallery. An idle window does no work at all: there are no timers,
//! only animations that stop when they are finished.

pub mod anim;
pub mod app;
pub mod event;
pub mod geom;
pub mod icons;
pub mod layout;
pub mod painter;
pub mod speech;
pub mod text;
pub mod theme;
#[cfg(feature = "wayland")]
pub mod wayland;
pub mod widget;
pub mod widgets;

pub use app::{App, Cx, Placement, Props};
pub use tiny_skia;
pub use widget::{Action, ActionKind, Widget, WidgetEvent, WidgetId};

/// English texts; German is the source language.
pub const CATALOG_EN: &str = include_str!("../i18n/en.toml");

#[cfg(test)]
mod catalog_tests {
    #[test]
    fn english_catalog_is_complete() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        orbit_i18n::check::assert_complete(&src, super::CATALOG_EN);
    }
}
