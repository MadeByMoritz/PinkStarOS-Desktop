// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! System interfaces of the daemon: the VT, the greeter socket with peer
//! credential checks, logind (power) and systemd (text login fallback).

use std::ffi::CString;
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;

use zbus::{Connection, OwnedObjectPath, Proxy};

/// `VT_ACTIVATE` from `linux/vt.h` (not exported by `libc`).
const VT_ACTIVATE: libc::c_ulong = 0x5606;
/// `VT_WAITACTIVE` from `linux/vt.h`.
const VT_WAITACTIVE: libc::c_ulong = 0x5607;

/// Switches the console to VT `vt` and waits until it is shown.
pub fn activate_vt(vt: u32) -> io::Result<()> {
    let tty = File::options()
        .read(true)
        .write(true)
        .open(format!("/dev/tty{vt}"))?;
    let fd = tty.as_raw_fd();
    let n = libc::c_int::try_from(vt)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "VT number"))?;
    // SAFETY: both ioctls take the VT number as an integer argument and
    // act on a descriptor we own for the duration of the calls.
    unsafe {
        if libc::ioctl(fd, VT_ACTIVATE as _, n) < 0 {
            return Err(io::Error::last_os_error());
        }
        if libc::ioctl(fd, VT_WAITACTIVE as _, n) < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// UID of the connected peer (`SO_PEERCRED`), taken at connect time by the
/// kernel, so it cannot be spoofed by the client.
pub fn peer_uid(stream: &UnixStream) -> io::Result<u32> {
    let mut cred = libc::ucred {
        pid: 0,
        uid: u32::MAX,
        gid: u32::MAX,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: `cred` and `len` are valid for writes of the sizes given;
    // the descriptor belongs to `stream`.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast::<libc::c_void>(),
            &mut len,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(cred.uid)
}

fn chown(path: &Path, uid: u32, gid: u32) -> io::Result<()> {
    let c = CString::new(path.as_os_str().as_encoded_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains NUL"))?;
    // SAFETY: valid C string; chown has no memory side effects.
    if unsafe { libc::chown(c.as_ptr(), uid, gid) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Creates the listening socket. With `group` set (system mode) the
/// directory becomes `root:group 0750` and the socket `root:group 0660`;
/// without it (test mode) the socket is `0600` for the current user.
pub fn bind_socket(path: &Path, group: Option<u32>) -> io::Result<UnixListener> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
        if let Some(gid) = group {
            chown(dir, 0, gid)?;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o750))?;
        }
    }
    // The socket gets its name only once it listens and has its owner and
    // mode, so whoever waits for the file can connect right away.
    let mut unfinished = path.as_os_str().to_owned();
    unfinished.push(".new");
    let unfinished = Path::new(&unfinished);
    match std::fs::remove_file(unfinished) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let listener = UnixListener::bind(unfinished)?;
    match group {
        Some(gid) => {
            chown(unfinished, 0, gid)?;
            std::fs::set_permissions(unfinished, std::fs::Permissions::from_mode(0o660))?;
        }
        None => std::fs::set_permissions(unfinished, std::fs::Permissions::from_mode(0o600))?,
    }
    std::fs::rename(unfinished, path)?;
    Ok(listener)
}

/// What to ask logind for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Power {
    /// `PowerOff`.
    Off,
    /// `Reboot`.
    Reboot,
}

/// Calls `org.freedesktop.login1.Manager.PowerOff/Reboot` (non-interactive;
/// the daemon runs as root, logind applies its inhibitor rules).
pub fn request_power(what: Power) -> Result<(), String> {
    let method = match what {
        Power::Off => "PowerOff",
        Power::Reboot => "Reboot",
    };
    zbus::block_on(async {
        let conn = Connection::system().await.map_err(|e| e.to_string())?;
        let proxy = Proxy::new(
            &conn,
            "org.freedesktop.login1",
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
        )
        .await
        .map_err(|e| e.to_string())?;
        let () = proxy
            .call(method, &(false,))
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    })
}

/// Starts `getty@ttyN.service` through systemd. The daemon's unit
/// conflicts with it, so systemd stops the daemon and hands the VT to the
/// text login.
pub fn start_text_login(vt: u32) -> Result<(), String> {
    let unit = format!("getty@tty{vt}.service");
    zbus::block_on(async {
        let conn = Connection::system().await.map_err(|e| e.to_string())?;
        let proxy = Proxy::new(
            &conn,
            "org.freedesktop.systemd1",
            "/org/freedesktop/systemd1",
            "org.freedesktop.systemd1.Manager",
        )
        .await
        .map_err(|e| e.to_string())?;
        let _job: OwnedObjectPath = proxy
            .call("StartUnit", &(unit.as_str(), "replace"))
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn socket_permissions_and_peer_uid() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/greeter.sock");
        let listener = bind_socket(&path, None).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let client = UnixStream::connect(&path).unwrap();
        let (server, _) = listener.accept().unwrap();
        // SAFETY: getuid cannot fail.
        let me = unsafe { libc::getuid() };
        assert_eq!(peer_uid(&server).unwrap(), me);
        assert_eq!(peer_uid(&client).unwrap(), me);
        // Rebinding replaces a stale socket.
        drop(listener);
        assert!(bind_socket(&path, None).is_ok());
    }
}
