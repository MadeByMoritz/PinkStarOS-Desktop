// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `orbit-admin`: started by the settings through pkexec, which asks for
//! the password of an administrator first.

use std::path::PathBuf;
use std::process::{Command, ExitCode};

use orbit_admin::{parse, Order, Root};

fn main() -> ExitCode {
    orbit_cli::standard!("autologin off | user NAME", "logind KEY=VALUE...");
    if !rustix::process::geteuid().is_root() {
        eprintln!("orbit-admin: needs the rights of the administrator");
        return ExitCode::from(2);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let order = match parse(&args, &passwd) {
        Ok(order) => order,
        Err(e) => {
            eprintln!("orbit-admin: {e}");
            return ExitCode::from(2);
        }
    };
    if let Err(e) = Root(PathBuf::from("/")).store(&order) {
        eprintln!("orbit-admin: {e}");
        return ExitCode::FAILURE;
    }
    if matches!(order, Order::Logind(_)) {
        // It reads its files again and keeps all sessions.
        let reloaded = Command::new("/usr/bin/systemctl")
            .args(["reload", "systemd-logind.service"])
            .status()
            .is_ok_and(|s| s.success());
        if !reloaded {
            eprintln!("orbit-admin: logind takes it over at the next start");
        }
    }
    ExitCode::SUCCESS
}
