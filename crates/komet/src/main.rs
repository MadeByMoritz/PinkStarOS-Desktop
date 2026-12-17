// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Komet, the terminal of the PinkStarOS desktop.

use std::process::ExitCode;

use komet::args::{parse, Parsed};
use komet::config::{default_path, Config};
use komet::strings::texts;
use komet::window::{report, Komet};
use orbit_kit::wayland;
use orbit_settings::{language, Store};
use orbit_xdg::BaseDirs;

fn main() -> ExitCode {
    orbit_cli::version!();
    orbit_i18n::add_catalog(komet::CATALOG_EN);
    language::apply(&Store::from_base(&BaseDirs::from_process()));
    let args = match parse(std::env::args_os().skip(1)) {
        Parsed::Run(args) => args,
        Parsed::Help => {
            orbit_cli::say(texts().usage);
            return ExitCode::SUCCESS;
        }
        Parsed::Version => {
            orbit_cli::say(concat!("komet ", env!("CARGO_PKG_VERSION")));
            return ExitCode::SUCCESS;
        }
        Parsed::Error(message) => {
            eprintln!("komet: {message}\n\n{}", texts().usage);
            return ExitCode::from(2);
        }
    };
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_writer(std::io::stderr)
        .init();
    let path = default_path();
    let config = match &path {
        Some(path) => {
            let (config, warnings) = Config::load(path);
            report(path, &warnings);
            config
        }
        None => Config::default(),
    };
    // The window lives as long as the loop; the handle keeps it alive.
    let mut keep = None;
    let result = wayland::run(|rt| {
        orbit_look::follow(rt, |t| t)?;
        let komet = Komet::open(rt, args, config, path)?;
        komet.borrow_mut().preload_fonts(rt);
        keep = Some(komet);
        Ok(())
    });
    drop(keep);
    // Programs that outlive their window are ended before this one is gone.
    orbit_term::hangup::finish();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("komet: {e}");
            ExitCode::FAILURE
        }
    }
}
