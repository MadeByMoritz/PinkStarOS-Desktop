// SPDX-License-Identifier: LicenseRef-MOL-1.0
use orbit_i18n::tr;
use std::path::PathBuf;

pub fn folder(title: &str) -> Result<Option<PathBuf>, String> {
    orbit_picker::folder(title).map_err(|_| tr("Der Dateidialog ließ sich nicht öffnen.").into())
}

pub fn file(title: &str, filter: &str, patterns: &[&str]) -> Result<Option<PathBuf>, String> {
    orbit_picker::file(title, filter, patterns)
        .map_err(|_| tr("Der Dateidialog ließ sich nicht öffnen.").into())
}
