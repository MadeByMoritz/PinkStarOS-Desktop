// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The greeter owns its compositor's lifetime and has no desktop IPC.

use std::{
    fs,
    os::unix::fs::symlink,
    process::Command,
    time::{Duration, Instant},
};

#[test]
fn greeter_exit_stops_compositor_without_binding_ipc() -> std::io::Result<()> {
    let dir = std::env::temp_dir().join(format!("ps-greeter-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let socket = dir.join("comp.sock");
    // A normal compositor would replace this file on bind.
    fs::write(&socket, b"sentinel")?;
    symlink("/bin/true", dir.join("pinkstar-auth"))?;
    let mut child = Command::new(env!("CARGO_BIN_EXE_pinkstar-comp"))
        .args(["--headless", "--software", "--size", "320x200", "--greeter"])
        .env("XDG_RUNTIME_DIR", &dir)
        .env("XDG_CONFIG_HOME", &dir)
        .env("XDG_CACHE_HOME", &dir)
        .env("XDG_STATE_HOME", &dir)
        .env("XDG_DATA_HOME", &dir)
        .env("HOME", &dir)
        .env("PINKSTAR_SOCKET", &socket)
        .env("PATH", &dir)
        .spawn()?;
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(status) = child.try_wait()? {
            assert!(status.success());
            break;
        }
        if Instant::now() > end {
            child.kill()?;
            child.wait()?;
            panic!("compositor outlived greeter");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(fs::read(socket)?, b"sentinel");
    fs::remove_dir_all(dir)
}
