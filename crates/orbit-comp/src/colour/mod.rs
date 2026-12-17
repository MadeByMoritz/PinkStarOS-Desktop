// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Colours that mean the same on every screen: profiles of screens, high
//! dynamic range, and windows that say which colours they use
//! (`wp_color_management_v1`).
//!
//! Without any of this nothing here runs: pictures go to the screen as
//! they are, which is right for sRGB windows on an ordinary screen.
//!
//! - On a screen with a profile or with HDR switched on, every window is
//!   converted while it is drawn ([`draw`]). With HDR the picture sent is
//!   BT.2020 with the PQ curve; with a profile it has the primaries of the
//!   screen, and a table in the graphics card does the rest.
//! - A window with HDR or wide colours on an ordinary screen is converted
//!   the same way, its brightness pressed into what the screen shows.

pub mod display;
pub mod draw;
pub mod icc;
pub mod math;
pub mod protocol;
pub mod screen;
