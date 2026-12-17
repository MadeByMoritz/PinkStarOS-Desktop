// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Display brightness: read from sysfs, set through logind.
//!
//! Changes are observed without polling: inotify reports writes to the
//! `brightness` files (logind, other tools), and the kernel uevent socket
//! reports hotkey changes made by firmware as well as devices that come and
//! go.

use std::{
    os::fd::OwnedFd,
    path::{Path, PathBuf},
    sync::Arc,
};

use rustix::fs::inotify;
use zruntime::AsyncIo;

use crate::{
    dbus,
    runtime::{Ctx, StateCell},
    ActionId, Availability, Error, Event,
};

/// Where the kernel lists backlight devices.
pub const SYSFS_DIR: &str = "/sys/class/backlight";

/// The kernel's classification of a backlight interface. Firmware and
/// platform interfaces are preferred over raw ones, as the kernel docs say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum BacklightKind {
    /// Type not readable.
    #[default]
    Unknown,
    /// Direct hardware register.
    Raw,
    /// Platform specific interface.
    Platform,
    /// ACPI or other firmware interface.
    Firmware,
}

impl BacklightKind {
    fn parse(s: &str) -> Self {
        match s.trim() {
            "firmware" => Self::Firmware,
            "platform" => Self::Platform,
            "raw" => Self::Raw,
            _ => Self::Unknown,
        }
    }
}

/// One backlight device.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BacklightDevice {
    /// Directory name under the sysfs class.
    pub name: String,
    /// Interface type.
    pub kind: BacklightKind,
    /// Current value.
    pub brightness: u32,
    /// Largest value.
    pub max_brightness: u32,
}

impl BacklightDevice {
    /// Brightness as a fraction from 0.0 to 1.0.
    pub fn fraction(&self) -> f64 {
        if self.max_brightness == 0 {
            0.0
        } else {
            f64::from(self.brightness) / f64::from(self.max_brightness)
        }
    }

    /// The raw value for a fraction, clamped. Never returns 0 for a
    /// positive fraction so the screen does not go dark by rounding.
    pub fn value_for(&self, fraction: f64) -> u32 {
        let f = fraction.clamp(0.0, 1.0);
        let v = (f * f64::from(self.max_brightness)).round() as u32;
        if f > 0.0 && v == 0 && self.max_brightness > 0 {
            1
        } else {
            v.min(self.max_brightness)
        }
    }
}

/// Snapshot of the backlight module.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BacklightState {
    /// Available when at least one device exists.
    pub available: Availability,
    /// All devices, sorted by name.
    pub devices: Vec<BacklightDevice>,
}

impl BacklightState {
    /// The device a brightness slider should control: the best interface
    /// type, ties broken by name.
    pub fn primary(&self) -> Option<&BacklightDevice> {
        self.devices
            .iter()
            .max_by(|a, b| a.kind.cmp(&b.kind).then_with(|| b.name.cmp(&a.name)))
    }
}

pub(crate) struct Setup {
    pub(crate) dir: PathBuf,
    pub(crate) uevents: bool,
}

/// Handle of the backlight module.
#[derive(Clone)]
pub struct Backlight {
    ctx: Ctx,
    state: Arc<StateCell<BacklightState>>,
    dir: PathBuf,
}

fn read_u32(path: &Path) -> Option<u32> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// Reads all devices below `dir`.
pub(crate) fn scan(dir: &Path) -> BacklightState {
    let mut devices: Vec<BacklightDevice> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let max = read_u32(&path.join("max_brightness"))?;
            Some(BacklightDevice {
                name: entry.file_name().to_string_lossy().into_owned(),
                kind: std::fs::read_to_string(path.join("type"))
                    .map(|t| BacklightKind::parse(&t))
                    .unwrap_or_default(),
                brightness: read_u32(&path.join("brightness")).unwrap_or(0),
                max_brightness: max,
            })
        })
        .collect();
    devices.sort_by(|a, b| a.name.cmp(&b.name));
    BacklightState {
        available: if devices.is_empty() {
            Availability::Unavailable
        } else {
            Availability::Available
        },
        devices,
    }
}

impl Backlight {
    pub(crate) fn start(ctx: &Ctx, setup: Option<Setup>) -> Self {
        let dir = setup
            .as_ref()
            .map(|s| s.dir.clone())
            .unwrap_or_else(|| PathBuf::from(SYSFS_DIR));
        let this = Self {
            ctx: ctx.clone(),
            state: StateCell::new(
                BacklightState::default(),
                ctx.events().clone(),
                Event::Backlight,
            ),
            dir,
        };
        if let Some(setup) = setup {
            let state = this.state.clone();
            let rt = ctx.rt().clone();
            ctx.spawn("backlight", async move {
                if let Err(e) = watch(rt, setup, state.clone()).await {
                    tracing::info!(error = %e, "backlight watch ended");
                }
            });
        }
        this
    }

    /// Current snapshot.
    pub fn state(&self) -> BacklightState {
        self.state.get()
    }

    /// Sets a device to a raw value through logind (which needs no extra
    /// permissions for the active session); without logind it tries sysfs.
    pub fn set_brightness(&self, device: &str, value: u32) -> ActionId {
        let conn = self.ctx.system();
        let device = device.to_owned();
        let dir = self.dir.clone();
        let known = self
            .state
            .with(|s| s.devices.iter().any(|d| d.name == device));
        self.ctx.action("set-brightness", async move {
            if !known {
                return Err(Error::InvalidArgument(device));
            }
            if let Some(conn) = conn {
                if let Some(session) = crate::power::session_path(&conn).await {
                    let asked = dbus::call::<_, ()>(
                        &conn,
                        "org.freedesktop.login1",
                        &session,
                        "org.freedesktop.login1.Session",
                        "SetBrightness",
                        &("backlight", device.as_str(), value),
                    )
                    .await;
                    match asked {
                        Ok(()) => return Ok(()),
                        // logind refuses sessions without a seat (a remote
                        // login that started the desktop); the device file
                        // may still be writable for the user.
                        Err(e) => tracing::debug!(error = %e, "logind did not set the brightness"),
                    }
                }
            }
            std::fs::write(dir.join(&device).join("brightness"), value.to_string())?;
            Ok(())
        })
    }

    /// Sets the primary device to a fraction from 0.0 to 1.0.
    pub fn set_fraction(&self, fraction: f64) -> ActionId {
        match self
            .state
            .with(|s| s.primary().map(|d| (d.name.clone(), d.value_for(fraction))))
        {
            Some((name, value)) => self.set_brightness(&name, value),
            None => self
                .ctx
                .action("set-brightness", async { Err(Error::Unavailable) }),
        }
    }
}

async fn watch(
    rt: zruntime::SharedRuntime,
    setup: Setup,
    state: Arc<StateCell<BacklightState>>,
) -> std::io::Result<()> {
    let ino = inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK)?;
    // The directory watch only fires for fake test directories; on sysfs
    // hotplug is reported by uevents.
    let _ = inotify::add_watch(
        &ino,
        &setup.dir,
        inotify::WatchFlags::CREATE | inotify::WatchFlags::DELETE,
    );
    let ino = AsyncIo::new(&rt, ino)?;
    let uevents = if setup.uevents {
        match uevent_socket() {
            Ok(fd) => Some(AsyncIo::new(&rt, fd)?),
            Err(e) => {
                tracing::info!(error = %e, "no uevent socket, hotkey changes are seen only after writes");
                None
            }
        }
    } else {
        None
    };
    let mut watched: Vec<String> = Vec::new();
    let mut buf = vec![0u8; 8192];
    loop {
        // Each device directory is watched as a whole: that reports writes
        // to `brightness` and, in test directories, files of a device that
        // is still being created.
        let entries: Vec<String> = std::fs::read_dir(&setup.dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        for name in &entries {
            if !watched.contains(name) {
                let flags = inotify::WatchFlags::MODIFY
                    | inotify::WatchFlags::CLOSE_WRITE
                    | inotify::WatchFlags::CREATE;
                if inotify::add_watch(ino.get_ref(), setup.dir.join(name), flags).is_ok() {
                    // The file itself is watched as well: whether sysfs
                    // reports attribute writes to directory watchers has
                    // varied between kernels.
                    let file = setup.dir.join(name).join("brightness");
                    let _ = inotify::add_watch(ino.get_ref(), &file, inotify::WatchFlags::MODIFY);
                    watched.push(name.clone());
                }
            }
        }
        // Watches of removed devices vanish with their directories.
        watched.retain(|n| entries.contains(n));
        // Scanning after the watches are in place means a write is either
        // seen by this scan or reported by inotify, never lost in between.
        let snapshot = scan(&setup.dir);
        state.update(|s| *s = snapshot);

        let ino_ready = ino.read_with(|fd| read_all(fd, &mut buf));
        let uevent_ready = async {
            match &uevents {
                Some(sock) => loop {
                    let mut ubuf = vec![0u8; 8192];
                    let n = sock
                        .read_with(|fd| {
                            rustix::net::recv(fd, &mut ubuf[..], rustix::net::RecvFlags::empty())
                                .map(|(n, _)| n)
                                .map_err(Into::into)
                        })
                        .await?;
                    if is_backlight_uevent(&ubuf[..n]) {
                        return std::io::Result::Ok(());
                    }
                },
                None => std::future::pending().await,
            }
        };
        futures_util::pin_mut!(ino_ready, uevent_ready);
        match futures_util::future::select(ino_ready, uevent_ready).await {
            futures_util::future::Either::Left((r, _)) => {
                r?;
            }
            futures_util::future::Either::Right((r, _)) => r?,
        }
    }
}

/// Reads until the fd is drained; the content does not matter because every
/// wakeup rescans the directory.
fn read_all(fd: &OwnedFd, buf: &mut [u8]) -> std::io::Result<()> {
    let mut any = false;
    loop {
        match rustix::io::read(fd, &mut *buf) {
            Ok(0) => return Ok(()),
            Ok(_) => any = true,
            Err(rustix::io::Errno::AGAIN) if any => return Ok(()),
            Err(e) => return Err(e.into()),
        }
    }
}

fn uevent_socket() -> std::io::Result<OwnedFd> {
    use rustix::net::{netlink, AddressFamily, SocketFlags, SocketType};
    let fd = rustix::net::socket_with(
        AddressFamily::NETLINK,
        SocketType::DGRAM,
        SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
        Some(netlink::KOBJECT_UEVENT),
    )?;
    // Group 1 carries the kernel's own uevents; any user may listen.
    rustix::net::bind(&fd, &netlink::SocketAddrNetlink::new(0, 1))?;
    Ok(fd)
}

/// Kernel uevents are NUL-separated `KEY=value` lines after an
/// `action@devpath` header.
pub(crate) fn is_backlight_uevent(msg: &[u8]) -> bool {
    msg.split(|b| *b == 0)
        .any(|field| field == b"SUBSYSTEM=backlight")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake(dir: &Path, name: &str, kind: &str, cur: u32, max: u32) -> std::io::Result<()> {
        let d = dir.join(name);
        std::fs::create_dir_all(&d)?;
        std::fs::write(d.join("type"), format!("{kind}\n"))?;
        std::fs::write(d.join("brightness"), format!("{cur}\n"))?;
        std::fs::write(d.join("max_brightness"), format!("{max}\n"))?;
        Ok(())
    }

    #[test]
    fn scan_and_primary() -> std::io::Result<()> {
        let tmp = tempfile::tempdir()?;
        assert_eq!(scan(tmp.path()).available, Availability::Unavailable);
        fake(tmp.path(), "intel_backlight", "raw", 50, 100)?;
        fake(tmp.path(), "acpi_video0", "firmware", 3, 10)?;
        let s = scan(tmp.path());
        assert_eq!(s.available, Availability::Available);
        assert_eq!(s.devices.len(), 2);
        assert_eq!(s.primary().map(|d| d.name.as_str()), Some("acpi_video0"));
        assert!((s.devices[1].fraction() - 0.5).abs() < 1e-9);
        Ok(())
    }

    #[test]
    fn value_for_clamps_and_keeps_light() {
        let d = BacklightDevice {
            name: "x".into(),
            kind: BacklightKind::Raw,
            brightness: 0,
            max_brightness: 1000,
        };
        assert_eq!(d.value_for(0.5), 500);
        assert_eq!(d.value_for(2.0), 1000);
        assert_eq!(d.value_for(-1.0), 0);
        assert_eq!(d.value_for(0.0001), 1);
    }

    #[test]
    fn uevent_filter() {
        assert!(is_backlight_uevent(
            b"change@/devices/x\0ACTION=change\0SUBSYSTEM=backlight\0"
        ));
        assert!(!is_backlight_uevent(
            b"add@/devices/y\0ACTION=add\0SUBSYSTEM=usb\0"
        ));
    }
}
