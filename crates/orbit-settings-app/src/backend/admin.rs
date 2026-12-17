// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Changes that need an administrator, made by `orbit-admin` after pkexec
//! asked for the password.

use std::process::{Command, Stdio};

use orbit_i18n::tr;

const HELPER: &str = "/usr/libexec/orbit-admin";

/// Runs the helper; blocks while the password is asked for.
pub fn run(args: &[&str]) -> Result<(), String> {
    let status = Command::new("pkexec")
        .arg(HELPER)
        .args(args)
        .stdin(Stdio::null())
        .status()
        .map_err(|e| e.to_string())?;
    match status.code() {
        Some(0) => Ok(()),
        Some(126 | 127) => Err(tr("Die Berechtigung fehlt.").to_owned()),
        _ => Err(tr("Das System hat die Änderung abgelehnt.").to_owned()),
    }
}
