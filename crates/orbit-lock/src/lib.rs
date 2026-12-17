// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The login view of PinkStarOS, shared by the lock screen
//! (`orbit-lock`) and the graphical greeter (`orbit-auth`):
//! background, big clock, a plastic card with user tiles and a password
//! field, and the bar with session, keyboard, battery and power.
//!
//! - [`flow`]: the conversation as the card shows it, no drawing,
//! - [`screen`]: builds the view and keeps it in step with the flow,
//! - [`password`]: a password field on a wiped buffer,
//! - [`view`]: the widgets, [`avatar`], [`clock`],
//! - [`messages`]: every visible text,
//! - [`status`]: battery and network symbols from `orbit-system`.

pub mod avatar;
pub mod clock;
pub mod finger;
pub mod flow;
pub mod greeter;
pub mod lockauth;
pub mod messages;
pub mod password;
pub mod screen;
pub mod status;
pub mod ui;
pub mod view;

pub use flow::{Command, Flow, Mode, User};
pub use screen::{Effect, Screen, Spec};

/// Logs to the journal under systemd, otherwise to stderr; the level comes
/// from `ORBIT_LOG` (default `info`).
pub fn init_logging() {
    use tracing_subscriber::{fmt, prelude::*, EnvFilter};
    let filter = EnvFilter::try_from_env("ORBIT_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    let registry = tracing_subscriber::registry().with(filter);
    if std::env::var_os("JOURNAL_STREAM").is_some() {
        if let Ok(journald) = tracing_journald::layer() {
            registry.with(journald).init();
            return;
        }
    }
    registry
        .with(fmt::layer().with_writer(std::io::stderr))
        .init();
}

/// Resident memory of this process in KiB, for the `--stats` output.
pub fn rss_kib() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmRSS:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

/// English texts; German is the source language.
pub const CATALOG_EN: &str = include_str!("../i18n/en.toml");
