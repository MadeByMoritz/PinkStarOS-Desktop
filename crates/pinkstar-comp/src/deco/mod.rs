// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Drawing of the window frames in the design language.
//!
//! A small, self-contained copy of what the decorations need, built directly
//! on tiny-skia and cosmic-text. Colours and metrics live in [`theme`] only,
//! so they can later be switched to the theme source of `pinkstar-kit` in
//! one step.

pub mod paint;
pub mod text;
pub mod theme;
pub mod titlebar;
