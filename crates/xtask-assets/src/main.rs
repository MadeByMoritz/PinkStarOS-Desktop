// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Asset build tool for the PinkStarOS desktop.
//!
//! Turns the hand-written sources below `assets/` into installable files
//! below `dist/`. Run `xtask-assets help` for the list of commands.

mod cursors;
mod error;
mod raster;
mod svg;
mod xcursor;

use std::path::PathBuf;

pub use error::{Context, Error, Result};

const USAGE: &str = "\
usage: xtask-assets <command> [options]

commands:
  cursors [--preview]   build the Xcursor theme into dist/cursors/
                        --preview also writes contact sheets as PNG
  help                  show this text";

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let command = args.next();
    let rest: Vec<String> = args.collect();
    match command.as_deref() {
        Some("cursors") => {
            let mut preview = false;
            for arg in &rest {
                match arg.as_str() {
                    "--preview" => preview = true,
                    other => {
                        return Err(Error::new(format!("unknown option `{other}`\n\n{USAGE}")))
                    }
                }
            }
            cursors::run(&repo_root()?, preview)
        }
        Some("help" | "--help" | "-h") => {
            println!("{USAGE}");
            Ok(())
        }
        Some(other) => Err(Error::new(format!("unknown command `{other}`\n\n{USAGE}"))),
        None => Err(Error::new(USAGE)),
    }
}

/// The workspace root, two levels above this crate's manifest.
fn repo_root() -> Result<PathBuf> {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = manifest_dir.join("../..");
    root.canonicalize()
        .context(|| format!("cannot resolve workspace root {}", root.display()))
}
