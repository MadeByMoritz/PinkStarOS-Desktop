// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `orbit-timezone`: a part of the session. Does nothing until the setting
//! is switched on.

use std::process::ExitCode;

use orbit_settings::{language, Store};
use orbit_xdg::BaseDirs;
use tracing_subscriber::EnvFilter;

fn main() -> ExitCode {
    orbit_cli::standard!();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_env("ORBIT_LOG").unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();
    orbit_i18n::add_catalog(orbit_timezone::CATALOG_EN);
    let store = Store::from_base(&BaseDirs::from_process());
    language::apply(&store);
    match orbit_timezone::follow::run(store) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!(error = %e, "ended");
            ExitCode::FAILURE
        }
    }
}
