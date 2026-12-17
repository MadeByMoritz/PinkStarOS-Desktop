// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `orbit-usb-links`: a service that keeps `/usb1`, `/usb2` ... pointing
//! to the USB drives that are mounted. It has no interface; it only reads
//! what UDisks2 reports.

use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use orbit_automount::links::Links;
use orbit_files::drives::{Drives, DrivesError};
use tracing_subscriber::EnvFilter;

/// One change brings several signals; look once they are through.
const SETTLE: Duration = Duration::from_millis(150);

fn run() -> Result<(), DrivesError> {
    let drives = Drives::connect()?;
    let events = drives.watch()?;
    let mut links = Links::new(Path::new("/"));
    loop {
        if let Err(e) = links.update(&drives.volumes()?) {
            tracing::warn!(error = %e, "links not updated");
        }
        if events.recv().is_err() {
            return Err(DrivesError::Unavailable("UDisks2 is gone".into()));
        }
        while events.recv_timeout(SETTLE).is_ok() {}
    }
}

fn main() -> ExitCode {
    orbit_cli::standard!();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_env("ORBIT_LOG").unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();
    // Ends only when the bus or UDisks2 does; systemd starts it again.
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!(error = %e, "ended");
            ExitCode::FAILURE
        }
    }
}
