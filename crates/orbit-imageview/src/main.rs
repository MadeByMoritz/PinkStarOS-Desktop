// SPDX-License-Identifier: LicenseRef-MOL-1.0
mod ui;

fn main() -> std::process::ExitCode {
    orbit_cli::standard!("[FILE | URI]");
    orbit_i18n::add_catalog(orbit_imageview::CATALOG_EN);
    if orbit_kit::wayland::run(|rt| {
        orbit_look::follow(rt, |t| t)?;
        ui::install(rt)
    })
    .is_err()
    {
        eprintln!(
            "{}",
            orbit_i18n::tr("Bildbetrachter konnte nicht gestartet werden")
        );
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}
