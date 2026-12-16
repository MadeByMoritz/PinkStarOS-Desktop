// SPDX-License-Identifier: LicenseRef-MOL-1.0
mod ui;

fn main() -> std::process::ExitCode {
    pinkstar_i18n::add_catalog(pinkstar_imageview::CATALOG_EN);
    if pinkstar_kit::wayland::run(ui::install).is_err() {
        eprintln!(
            "{}",
            pinkstar_i18n::tr("Bildbetrachter konnte nicht gestartet werden")
        );
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}
