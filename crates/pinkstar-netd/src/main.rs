// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `pinkstar-netd`: started by the system bus when the desktop finds Wi-Fi
//! that nothing else takes care of. See the library for what it does.

use std::process::ExitCode;

use pinkstar_netd::{service, Paths};
use tracing_subscriber::EnvFilter;

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_env("PINKSTAR_LOG").unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .init();
    if std::env::args_os().len() > 1 {
        eprintln!("usage: pinkstar-netd");
        return ExitCode::from(2);
    }
    let served = zbus::block_on(async { zbus::conn::Builder::system().build().await })
        .and_then(|conn| service::run(conn, Paths::default(), true));
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!(error = %e, "ended");
            ExitCode::FAILURE
        }
    }
}
