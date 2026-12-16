// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `pinkstar-settings [KATEGORIE]`: the system settings of PinkStarOS.

use std::process::ExitCode;

use pinkstar_kit::wayland;
use pinkstar_settings::{background, language, Store};
use pinkstar_settings_app::args;
use pinkstar_settings_app::backend::Backend;
use pinkstar_settings_app::ui::window;
use pinkstar_xdg::BaseDirs;
use tracing_subscriber::EnvFilter;

/// The moment the demo clock stands at: 14:32:05 on 17 June 2026, summer
/// time in Berlin.
const DEMO_CLOCK: (i64, i32) = (1_781_706_725, 7200);

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_env("PINKSTAR_LOG").unwrap_or_else(|_| EnvFilter::new("warn")),
        )
        .with_writer(std::io::stderr)
        .init();
    pinkstar_i18n::add_catalog(pinkstar_settings_app::CATALOG_EN);
    language::apply(&Store::from_env());
    let options = match args::parse(std::env::args().skip(1)) {
        Ok(o) => o,
        Err(e) if e == args::usage() => {
            println!("{e}");
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("pinkstar-settings: {e}");
            return ExitCode::from(2);
        }
    };
    let (backend, events) = if options.demo {
        let dirs = background::default_dirs(&BaseDirs::from_process());
        let mut backend = Backend::demo(dirs);
        backend.freeze_clock(DEMO_CLOCK.0, DEMO_CLOCK.1);
        (backend, None)
    } else {
        Backend::real()
    };
    match wayland::run(|rt| window::open(rt, &options, backend, events)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("pinkstar-settings: {e}");
            ExitCode::FAILURE
        }
    }
}
