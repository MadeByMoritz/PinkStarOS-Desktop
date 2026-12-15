// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Asset build tool for the PinkStarOS desktop.
//!
//! Turns the hand-written sources below `assets/` into installable files
//! below `dist/`. Run `xtask-assets help` for the list of commands.

mod compose;
mod cursors;
mod error;
mod icons;
mod raster;
mod sheet;
mod svg;
mod theme;
mod themes;
mod xcursor;

use std::path::PathBuf;

pub use error::{Context, Error, Result};

const USAGE: &str = "\
usage: xtask-assets <command> [--preview]

commands:
  cursors   build the Xcursor theme into dist/cursors/
  icons     build the icon theme and avatars into dist/icons/
  theme     build both and merge them into dist/theme/
  themes    build the GTK 3, GTK 4 and Kvantum themes into dist/themes/
  help      show this text

--preview also writes contact sheets as PNG next to the output";

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let command = args.next();
    let mut preview = false;
    for arg in args {
        match arg.as_str() {
            "--preview" => preview = true,
            other => return Err(Error::new(format!("unknown option `{other}`\n\n{USAGE}"))),
        }
    }
    let root = repo_root()?;
    match command.as_deref() {
        Some("cursors") => cursors::build(&root, preview).map(drop),
        Some("icons") => icons::build(&root, preview).map(drop),
        Some("theme") => theme::build(&root, preview),
        Some("themes") => themes::build(&root).map(drop),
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
