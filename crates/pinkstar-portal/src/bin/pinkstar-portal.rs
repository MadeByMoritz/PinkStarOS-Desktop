// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `pinkstar-portal`: the portal backend service, started by D-Bus
//! activation (or its systemd user unit) on request of xdg-desktop-portal.
//!
//! The dialog program does not exist yet, so this build runs without a
//! frontend: Settings and non-interactive screenshots work, every dialog
//! is answered with response code 2 and the application falls back to its
//! own dialog where it has one.

use std::sync::Arc;

use pinkstar_portal::{Bus, CompositorScreenshot, Service, ServiceConfig};

fn init_logging() {
    use tracing_subscriber::{fmt, prelude::*, EnvFilter};
    let filter = EnvFilter::try_from_env("PINKSTAR_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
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

fn main() -> std::process::ExitCode {
    init_logging();
    let config = ServiceConfig {
        bus: Bus::Session,
        request_name: true,
        frontend: None,
        settings_dir: None,
        screenshot: Arc::new(CompositorScreenshot::from_env()),
        accounts_bus: Some(Bus::System),
    };
    match Service::start(config) {
        Ok(service) => {
            tracing::info!("portal backend ready");
            service.wait();
            std::process::ExitCode::SUCCESS
        }
        Err(e) => {
            tracing::error!(error = %e, "cannot start the portal backend");
            std::process::ExitCode::FAILURE
        }
    }
}
