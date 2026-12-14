// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Shared widget kit of the PinkStarOS desktop.
//!
//! Everything that defines the look of the desktop lives here so that the
//! compositor (server side decorations), the shell and every app render the
//! same design language: colours, metrics, fonts, the plastic primitives and
//! a retained widget tree that paints into a CPU pixel buffer with damage
//! tracking. Input arrives as backend independent [`event::Event`]s.

pub mod event;
pub mod geom;
pub mod icons;
pub mod paint;
pub mod painter;
pub mod text;
pub mod theme;
pub mod titlebar;

pub use tiny_skia;
