// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `orbit-obex receive` is a part of the session, `orbit-obex send` is
//! started by the file manager.

use std::path::PathBuf;
use std::process::ExitCode;

use orbit_settings::{language, Store};
use orbit_xdg::BaseDirs;
use tracing_subscriber::EnvFilter;

fn main() -> ExitCode {
    orbit_cli::standard!("receive", "send ADDRESS FILE...");
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_env("ORBIT_LOG").unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();
    orbit_i18n::add_catalog(orbit_obex::CATALOG_EN);
    let base = BaseDirs::from_process();
    let store = Store::from_base(&base);
    language::apply(&store);
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let command = args.first().and_then(|a| a.to_str()).unwrap_or_default();
    let result = match (command, args.get(1).and_then(|a| a.to_str())) {
        ("receive", None) => orbit_obex::receive::run(store, base).map(|()| true),
        ("send", Some(address)) if args.len() > 2 => {
            // The service has another working directory.
            let files: Result<Vec<PathBuf>, _> = args[2..]
                .iter()
                .map(|f| PathBuf::from(f).canonicalize())
                .collect();
            files
                .map_err(Into::into)
                .and_then(|files| Ok(orbit_obex::send::send(address, &files)?))
        }
        _ => {
            eprintln!("orbit-obex: receive | send ADDRESS FILE...");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            tracing::error!(error = %e, "ended");
            ExitCode::FAILURE
        }
    }
}
