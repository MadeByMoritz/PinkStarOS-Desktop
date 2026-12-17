// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `orbit-comp`: the Wayland compositor of the PinkStarOS desktop.

fn main() -> std::process::ExitCode {
    orbit_cli::version!();
    orbit_comp::app::main()
}
