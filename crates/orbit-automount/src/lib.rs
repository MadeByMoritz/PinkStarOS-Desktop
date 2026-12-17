// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Plug and play for drives.
//!
//! - [`plug`]: which volumes to mount, decided from one list after another.
//! - [`links`]: the links `/usb1`, `/usb2` ... to what is mounted.
//! - [`notify`]: the notifications with their buttons.
//!
//! Two programs use this: `orbit-automount` runs in the session and
//! mounts through UDisks2 as the user; `orbit-usb-links` runs as root,
//! takes orders from nobody and only keeps the links in step with what
//! UDisks2 reports.

pub mod links;
pub mod notify;
pub mod phones;
pub mod plug;

/// English texts; German is the source language.
pub const CATALOG_EN: &str = include_str!("../i18n/en.toml");
