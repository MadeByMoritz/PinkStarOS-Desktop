// SPDX-License-Identifier: LicenseRef-MOL-1.0
use pinkstar_i18n::tr;
use std::path::PathBuf;

pub fn file(title: &str, filter: &str, patterns: &[&str]) -> Result<Option<PathBuf>, String> {
    pinkstar_picker::file(title, filter, patterns)
        .map_err(|_| tr("Der Dateidialog ließ sich nicht öffnen.").into())
}
