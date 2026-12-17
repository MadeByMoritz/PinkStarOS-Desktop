// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Changes that need an administrator, made by `orbit-admin` after pkexec
//! asked for the password.

use std::io::Write;
use std::process::{Command, Stdio};

use orbit_i18n::tr;

const HELPER: &str = "/usr/libexec/orbit-admin";

/// Runs the helper; blocks while the password is asked for.
pub fn run(args: &[&str]) -> Result<(), String> {
    run_with(args, "")
}

/// Runs the helper and gives it `input` to read, for what must not stand
/// on a command line.
pub fn run_with(args: &[&str], input: &str) -> Result<(), String> {
    let mut child = Command::new("pkexec")
        .arg(HELPER)
        .args(args)
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    if let Some(mut pipe) = child.stdin.take() {
        // Nobody reads it if the password was refused.
        if let Err(e) = pipe.write_all(input.as_bytes()) {
            tracing::debug!("orbit-admin: {e}");
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    match status.code() {
        Some(0) => Ok(()),
        Some(126 | 127) => Err(tr("Die Berechtigung fehlt.").to_owned()),
        _ => Err(tr("Das System hat die Änderung abgelehnt.").to_owned()),
    }
}
