// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `pinkstar-files [path|uri]...`: the file manager of PinkStarOS.

use std::process::ExitCode;

use pinkstar_files_app::ui::files::Files;
use pinkstar_files_app::{args, text};
use pinkstar_kit::wayland;
use pinkstar_settings::{language, Store};
use pinkstar_xdg::BaseDirs;
use tracing_subscriber::EnvFilter;

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_env("PINKSTAR_LOG").unwrap_or_else(|_| EnvFilter::new("warn")),
        )
        .with_writer(std::io::stderr)
        .init();
    pinkstar_i18n::add_catalog(pinkstar_files_app::CATALOG_EN);
    language::apply(&Store::from_base(&BaseDirs::from_process()));
    let cwd = std::env::current_dir().unwrap_or_else(|_| "/".into());
    let home = std::env::var_os("HOME").map_or_else(|| cwd.clone(), Into::into);
    let opts = match args::parse(std::env::args().skip(1), &cwd, &home) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("pinkstar-files: {e}");
            eprintln!("{}", text::cli_usage());
            return ExitCode::from(2);
        }
    };
    if opts.help {
        print!("{}", text::cli_usage());
        return ExitCode::SUCCESS;
    }
    let files = Files::new(opts);
    let result = wayland::run(|rt| files.borrow_mut().install(rt));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("pinkstar-files: {e}");
            ExitCode::FAILURE
        }
    }
}
