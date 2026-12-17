// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Scrolling with one finger in circles along the rim of a touchpad, as the
//! round touchpads of some laptops are made for. libinput does not know it,
//! so a small system service watches the touchpads next to libinput and
//! tells the compositor about circles, see [`message`].
//!
//! It never changes what others read from the device: when it is gone, the
//! touchpad works as before.

pub mod circle;
pub mod message;
