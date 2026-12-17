// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Entry point of `orbit-greeterd`.
//!
//! ```text
//! orbit-greeterd [--config PATH]                  system daemon (root)
//! orbit-greeterd --test-mode --socket PATH [--config PATH]
//!                                                    mock login, no root
//! orbit-greeterd --worker [--test-mode]           internal
//! ```

use std::path::PathBuf;

use orbit_auth::protocol::DEFAULT_SOCKET;
use orbit_greeterd::config::{self, Config};
use orbit_greeterd::{daemon, worker};
use tracing_subscriber::EnvFilter;

struct Args {
    config: PathBuf,
    socket: Option<PathBuf>,
    test_mode: bool,
    worker: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        config: PathBuf::from(config::DEFAULT_PATH),
        socket: None,
        test_mode: false,
        worker: false,
    };
    let mut it = std::env::args_os().skip(1);
    while let Some(a) = it.next() {
        match a.to_str() {
            Some("--config") => args.config = it.next().ok_or("--config wants a path")?.into(),
            Some("--socket") => {
                args.socket = Some(it.next().ok_or("--socket wants a path")?.into())
            }
            Some("--test-mode") => args.test_mode = true,
            Some("--worker") => args.worker = true,
            Some("--help" | "-h") => return Err(
                "usage: orbit-greeterd [--config PATH] | --test-mode --socket PATH [--config PATH]"
                    .into(),
            ),
            _ => return Err(format!("unknown argument {}", a.to_string_lossy())),
        }
    }
    Ok(args)
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_env("ORBIT_LOG").unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .init();
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    // SAFETY: geteuid cannot fail.
    let root = unsafe { libc::geteuid() } == 0;
    // Mock authentication must never guard a real system: test mode refuses
    // root, and the system mode requires it.
    if args.test_mode && root {
        eprintln!("--test-mode refuses to run as root");
        std::process::exit(2);
    }
    if args.worker {
        std::process::exit(worker::run(args.test_mode));
    }
    if !args.test_mode && !root {
        eprintln!("orbit-greeterd must run as root (or use --test-mode)");
        std::process::exit(2);
    }
    let socket = match (&args.socket, args.test_mode) {
        (Some(s), true) => s.clone(),
        (None, true) => {
            eprintln!("--test-mode needs --socket PATH");
            std::process::exit(2);
        }
        (Some(_), false) => {
            eprintln!("--socket is only allowed in test mode");
            std::process::exit(2);
        }
        (None, false) => PathBuf::from(DEFAULT_SOCKET),
    };
    let (config, warnings) = Config::load(&args.config);
    for w in warnings {
        tracing::warn!("{}: {w}", args.config.display());
    }
    std::process::exit(daemon::run(daemon::Options {
        config,
        socket,
        test_mode: args.test_mode,
    }));
}
