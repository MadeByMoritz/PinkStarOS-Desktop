// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `orbit-session`: starts and supervises a PinkStarOS session.
//!
//! - [`env`]: the session environment and what goes to systemd and D-Bus.
//! - [`config`]: `session.toml` with the compositor and the shell parts.
//! - [`supervise`]: restart decisions as a pure state machine.
//! - [`files`]: XDG autostart and the GTK 4 user style sheet.
//! - [`leftovers`]: helpers that outlive the session.
//! - [`bus`]: the session bus calls.

pub mod bus;
pub mod config;
pub mod env;
pub mod files;
pub mod leftovers;
pub mod supervise;
