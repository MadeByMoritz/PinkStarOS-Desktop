// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Phones on USB: finds them when they are plugged in and starts
//! `orbit-mtp` for each, which shows their files in a folder.

use std::collections::HashSet;
use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use rustix::net::{netlink, recv, AddressFamily, RecvFlags, SocketFlags, SocketType};

const DEVICES: &str = "/sys/bus/usb/devices";
/// Messages of udev, sent once the rights of a device are set.
const FROM_UDEV: u32 = 2;

/// Bus and address of a device.
pub type Place = (u8, u8);

/// What became of a phone.
#[derive(Debug)]
pub enum PhoneEvent {
    /// Something on USB changed.
    Look,
    /// Its files are in this folder.
    Ready {
        folder: PathBuf,
        /// It was there before the session.
        at_login: bool,
    },
}

/// Phones in the list of devices the kernel keeps.
pub fn plugged_in(devices: &Path) -> Vec<Place> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(devices).into_iter().flatten().flatten() {
        let path = entry.path();
        // Interfaces are named after their device: `1-4:1.0`.
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some((device, _)) = name.split_once(':') else {
            continue;
        };
        let read = |path: PathBuf| {
            let text = std::fs::read_to_string(path).ok()?;
            Some(text.trim().to_owned())
        };
        let class = |file: &str| read(path.join(file)).unwrap_or_default();
        let kind = (
            class("bInterfaceClass"),
            class("bInterfaceSubClass"),
            class("bInterfaceProtocol"),
        );
        let phone = match (kind.0.as_str(), kind.1.as_str(), kind.2.as_str()) {
            ("06", "01", "01") => true,
            ("ff", "ff", "00") => class("interface").contains("MTP"),
            _ => false,
        };
        if !phone {
            continue;
        }
        let number = |file: &str| read(devices.join(device).join(file))?.parse::<u8>().ok();
        if let (Some(bus), Some(address)) = (number("busnum"), number("devnum")) {
            out.push((bus, address));
        }
    }
    out
}

#[derive(Default)]
pub struct Phones {
    known: HashSet<Place>,
    looked: bool,
}

impl Phones {
    /// Starts the program for phones that are new, and forgets those that
    /// are gone.
    pub fn look(&mut self, tell: impl Fn(PhoneEvent) + Clone + Send + 'static) {
        let now = plugged_in(Path::new(DEVICES));
        let at_login = !std::mem::replace(&mut self.looked, true);
        // One that was ejected is left alone until it is plugged in again.
        self.known.retain(|place| now.contains(place));
        for place in now {
            if self.known.insert(place) {
                start(place, at_login, tell.clone());
            }
        }
    }
}

fn start(place: Place, at_login: bool, tell: impl Fn(PhoneEvent) + Send + 'static) {
    let mut command = Command::new("orbit-mtp");
    command
        .args([place.0.to_string(), place.1.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .process_group(0);
    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!("no access to phones: {e}");
            return;
        }
    };
    let Some(output) = child.stdout.take() else {
        return;
    };
    let spawned = std::thread::Builder::new()
        .name("phone".into())
        .spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                tell(PhoneEvent::Ready {
                    folder: PathBuf::from(line),
                    at_login,
                });
            }
            let _ = child.wait();
        });
    if let Err(e) = spawned {
        tracing::warn!("the phone is not followed: {e}");
    }
}

/// Calls `changed` whenever something on USB came or went.
pub fn watch(changed: impl Fn() -> bool + Send + 'static) -> std::io::Result<()> {
    let socket = rustix::net::socket_with(
        AddressFamily::NETLINK,
        SocketType::DGRAM,
        SocketFlags::CLOEXEC,
        Some(netlink::KOBJECT_UEVENT),
    )?;
    rustix::net::bind(&socket, &netlink::SocketAddrNetlink::new(0, FROM_UDEV))?;
    std::thread::Builder::new()
        .name("usb".into())
        .spawn(move || loop {
            let mut buffer = [0u8; 8192];
            match recv(&socket, &mut buffer, RecvFlags::empty()) {
                Ok((n, _)) => {
                    let text = &buffer[..n.min(buffer.len())];
                    let usb = text.windows(13).any(|w| w == b"SUBSYSTEM=usb");
                    if usb && !changed() {
                        return;
                    }
                }
                Err(rustix::io::Errno::INTR) => {}
                // Too many at once; the next look sees what is there.
                Err(rustix::io::Errno::NOBUFS) => {
                    if !changed() {
                        return;
                    }
                }
                Err(e) => {
                    tracing::warn!("USB is not watched: {e}");
                    std::thread::sleep(Duration::from_secs(5));
                }
            }
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phones_are_found_among_the_devices() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let put = |path: &str, text: &str| {
            let path = tmp.path().join(path);
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).unwrap_or_default();
            }
            std::fs::write(path, format!("{text}\n")).unwrap_or_default();
        };
        let interface = |name: &str, kind: [&str; 3]| {
            put(&format!("{name}/bInterfaceClass"), kind[0]);
            put(&format!("{name}/bInterfaceSubClass"), kind[1]);
            put(&format!("{name}/bInterfaceProtocol"), kind[2]);
        };
        for (device, bus, address) in [("1-4", "1", "7"), ("2-1", "2", "3"), ("1-2", "1", "5")] {
            put(&format!("{device}/busnum"), bus);
            put(&format!("{device}/devnum"), address);
        }
        interface("1-4:1.0", ["06", "01", "01"]);
        interface("2-1:1.0", ["ff", "ff", "00"]);
        put("2-1:1.0/interface", "MTP");
        interface("1-2:1.0", ["08", "06", "50"]);
        let mut found = plugged_in(tmp.path());
        found.sort_unstable();
        assert_eq!(found, [(1, 7), (2, 3)]);
    }
}
