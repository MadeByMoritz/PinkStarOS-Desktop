// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `pinkstar-session`: starts and supervises a PinkStarOS session.
//!
//! - [`env`]: the session environment and what goes to systemd and D-Bus.
//! - [`config`]: `session.toml` with the compositor and the shell parts.
//! - [`supervise`]: restart decisions as a pure state machine.
//! - [`files`]: XDG autostart and the GTK 4 user style sheet.
//! - [`bus`]: the session bus calls.

pub mod bus;
pub mod config;
pub mod env;
pub mod files;
pub mod supervise;
