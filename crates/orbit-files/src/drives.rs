// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Drives and volumes through UDisks2 on the system D-Bus.
//!
//! The API is blocking: every call runs zbus' own executor on the calling
//! thread (`zbus::block_on`), so callers use it from a worker thread like
//! the rest of this crate. Without a system bus or without UDisks2 every
//! call returns [`DrivesError::Unavailable`] once, cleanly, instead of
//! retrying or logging.

use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};

use zbus::export::futures_core::Stream;
use zbus::fdo::ManagedObjects;
use zbus::{Connection, DBusError, MatchRule, MessageStream, OwnedVariant, Variant};

use crate::phones;

const SERVICE: &str = "org.freedesktop.UDisks2";
const ROOT: &str = "/org/freedesktop/UDisks2";
const IFACE_BLOCK: &str = "org.freedesktop.UDisks2.Block";
const IFACE_FS: &str = "org.freedesktop.UDisks2.Filesystem";
const IFACE_DRIVE: &str = "org.freedesktop.UDisks2.Drive";
const IFACE_LOOP: &str = "org.freedesktop.UDisks2.Loop";

/// Error of a drive operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DrivesError {
    /// No system bus or no UDisks2 service.
    Unavailable(String),
    /// The user is not allowed to do this (polkit said no or was dismissed).
    NotAuthorized(String),
    /// The device is in use (for example a shell has it as working dir).
    Busy(String),
    /// Any other failure, with UDisks' message.
    Failed(String),
}

impl fmt::Display for DrivesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DrivesError::Unavailable(m) => write!(f, "drive management is not available: {m}"),
            DrivesError::NotAuthorized(m) => write!(f, "not authorized: {m}"),
            DrivesError::Busy(m) => write!(f, "device is busy: {m}"),
            DrivesError::Failed(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for DrivesError {}

fn map_err(e: zbus::Error) -> DrivesError {
    let (name, msg) = match &e {
        zbus::Error::MethodError(name, msg, _) => {
            (name.as_str().to_owned(), msg.clone().unwrap_or_default())
        }
        zbus::Error::FDO(f) => (f.name().as_str().to_owned(), f.to_string()),
        zbus::Error::InputOutput(_) | zbus::Error::Address(_) | zbus::Error::Handshake(_) => {
            return DrivesError::Unavailable(e.to_string());
        }
        _ => (String::new(), e.to_string()),
    };
    let msg = if msg.is_empty() { name.clone() } else { msg };
    if name.ends_with("ServiceUnknown")
        || name.ends_with("NameHasNoOwner")
        || name.ends_with("Spawn.ServiceNotFound")
    {
        DrivesError::Unavailable(msg)
    } else if name.contains("NotAuthorized") || name.ends_with("AccessDenied") {
        DrivesError::NotAuthorized(msg)
    } else if name.ends_with("DeviceBusy") {
        DrivesError::Busy(msg)
    } else {
        DrivesError::Failed(msg)
    }
}

/// What a volume is stored on, as far as it matters to people.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Medium {
    /// Hard disks and USB sticks.
    Disk,
    /// Memory cards, in a slot of their own or a reader on USB.
    Card,
    /// CD, DVD and Blu-ray.
    Disc,
    /// A phone or camera with its files.
    Phone,
}

/// A mountable file system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Volume {
    /// D-Bus object path of the block device (stable while plugged in).
    pub object_path: String,
    /// Device node, e.g. `/dev/sdb1`.
    pub device: PathBuf,
    /// Name to show: the label, else the drive model, else size and type.
    pub name: String,
    /// File system label (may be empty).
    pub label: String,
    /// File system UUID (may be empty).
    pub uuid: String,
    /// File system type, e.g. `ext4`, `vfat`.
    pub fs_type: String,
    /// Size in bytes.
    pub size: u64,
    /// Used bytes, known while mounted.
    pub used: Option<u64>,
    /// Bytes available to the user, known while mounted.
    pub available: Option<u64>,
    /// Current mount points.
    pub mount_points: Vec<PathBuf>,
    /// On a removable drive or medium (USB stick, SD card, optical disc).
    pub removable: bool,
    /// The drive can be ejected (or powered off) safely.
    pub ejectable: bool,
    /// Part of the system (UDisks' HintSystem): root, boot, internal disks.
    pub system: bool,
    /// UDisks finds it fit for mounting without being asked (HintAuto):
    /// drives that come and go.
    pub auto: bool,
    /// Connected through USB.
    pub usb: bool,
    /// Read-only device.
    pub read_only: bool,
    pub medium: Medium,
    /// Icon name from the Icon Naming Specification.
    pub icon_name: String,
    /// D-Bus object path of the drive, if any.
    pub drive: Option<String>,
}

impl Volume {
    /// True while mounted.
    pub fn is_mounted(&self) -> bool {
        !self.mount_points.is_empty()
    }
}

/// A change reported by UDisks2. The caller usually just lists the
/// volumes again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriveEvent {
    /// An object (device, drive, job) appeared.
    Added(String),
    /// An object disappeared.
    Removed(String),
    /// Properties changed, e.g. mount points after mounting.
    Changed(String),
}

type Props = HashMap<String, OwnedVariant>;

fn inner<'a>(v: &'a Variant<'static>) -> &'a Variant<'static> {
    match v {
        Variant::Variant(b) => inner(b),
        other => other,
    }
}

fn prop<'a>(props: Option<&'a Props>, key: &str) -> Option<&'a Variant<'static>> {
    props?.get(key).map(|v| inner(v))
}

fn p_bool(props: Option<&Props>, key: &str) -> bool {
    matches!(prop(props, key), Some(Variant::Bool(true)))
}

fn p_u64(props: Option<&Props>, key: &str) -> u64 {
    match prop(props, key) {
        Some(Variant::U64(v)) => *v,
        _ => 0,
    }
}

fn p_str(props: Option<&Props>, key: &str) -> String {
    match prop(props, key) {
        Some(Variant::Str(s)) => s.as_str().to_owned(),
        Some(Variant::ObjectPath(p)) => p.as_str().to_owned(),
        _ => String::new(),
    }
}

/// `ay` with a trailing NUL, as UDisks encodes paths.
fn bytes_of(v: &Variant<'_>) -> Option<Vec<u8>> {
    let Variant::Array(a) = v else {
        return None;
    };
    let mut out = Vec::with_capacity(a.len());
    for e in a.inner() {
        match e {
            Variant::U8(b) => out.push(*b),
            _ => return None,
        }
    }
    while out.last() == Some(&0) {
        out.pop();
    }
    Some(out)
}

fn path_of(bytes: Vec<u8>) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    PathBuf::from(std::ffi::OsString::from_vec(bytes))
}

fn p_path(props: Option<&Props>, key: &str) -> PathBuf {
    prop(props, key)
        .and_then(bytes_of)
        .map(path_of)
        .unwrap_or_default()
}

fn p_paths(props: Option<&Props>, key: &str) -> Vec<PathBuf> {
    let Some(Variant::Array(a)) = prop(props, key) else {
        return Vec::new();
    };
    a.inner()
        .iter()
        .filter_map(bytes_of)
        .map(path_of)
        .filter(|p| !p.as_os_str().is_empty())
        .collect()
}

/// Whether nothing can be written to the file system at `path`.
pub fn is_read_only(path: &std::path::Path) -> bool {
    rustix::fs::statvfs(path)
        .is_ok_and(|s| s.f_flag.contains(rustix::fs::StatVfsMountFlags::RDONLY))
}

/// Human readable size with decimal units, as disk vendors count.
pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "kB", "MB", "GB", "TB", "PB"];
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1000.0 && u < UNITS.len() - 1 {
        v /= 1000.0;
        u += 1;
    }
    if u == 0 {
        format!("{bytes} B")
    } else if v < 10.0 {
        format!("{v:.1} {}", UNITS[u])
    } else {
        format!("{v:.0} {}", UNITS[u])
    }
}

/// Builds the volume list from a `GetManagedObjects` reply.
fn volumes_from(objects: &ManagedObjects) -> Vec<Volume> {
    let mut out = Vec::new();
    let by_name: HashMap<
        &str,
        &HashMap<zbus::names::OwnedInterfaceName, HashMap<String, OwnedVariant>>,
    > = objects.iter().map(|(k, v)| (k.as_str(), v)).collect();
    for (path, ifaces) in objects {
        let find = |name: &str| {
            ifaces
                .iter()
                .find(|(k, _)| k.as_str() == name)
                .map(|(_, v)| v)
        };
        let (Some(block), Some(fs)) = (find(IFACE_BLOCK), find(IFACE_FS)) else {
            continue;
        };
        let block = Some(block);
        let fs = Some(fs);
        if p_bool(block, "HintIgnore") {
            continue;
        }
        // Loop devices set up by the system (snap packages, live media) are
        // implementation details; only images the user attached are shown,
        // the same rule other desktops apply.
        if let Some(lp) = find(IFACE_LOOP) {
            let by = match prop(Some(lp), "SetupByUID") {
                Some(Variant::U32(u)) => Some(*u),
                _ => None,
            };
            if by != Some(crate::sys::uid()) {
                continue;
            }
        }
        let drive_path = p_str(block, "Drive");
        let drive = by_name
            .get(drive_path.as_str())
            .and_then(|d| d.iter().find(|(k, _)| k.as_str() == IFACE_DRIVE))
            .map(|(_, v)| v);
        let removable = p_bool(drive, "Removable") || p_bool(drive, "MediaRemovable");
        let ejectable = p_bool(drive, "Ejectable") || p_bool(drive, "CanPowerOff");
        let optical = p_bool(drive, "Optical");
        let bus = p_str(drive, "ConnectionBus");
        let medium = if optical {
            Medium::Disc
        } else if bus == "sdio" || p_str(drive, "Media").starts_with("flash") {
            Medium::Card
        } else {
            Medium::Disk
        };
        let label = p_str(block, "IdLabel");
        let fs_type = p_str(block, "IdType");
        let size = match p_u64(fs, "Size") {
            0 => p_u64(block, "Size"),
            s => s,
        };
        let hint_name = p_str(block, "HintName");
        let model = p_str(drive, "Model");
        let name = [label.clone(), hint_name, model]
            .into_iter()
            .find(|s| !s.trim().is_empty())
            .unwrap_or_else(|| {
                format!(
                    "{} {}",
                    format_size(size),
                    if fs_type.is_empty() {
                        "Volume".to_owned()
                    } else {
                        fs_type.clone()
                    }
                )
            });
        let hint_icon = p_str(block, "HintIconName");
        let icon_name = if !hint_icon.is_empty() {
            hint_icon
        } else if optical {
            "media-optical".to_owned()
        } else if removable && bus == "usb" {
            "drive-removable-media-usb".to_owned()
        } else if removable {
            "drive-removable-media".to_owned()
        } else {
            "drive-harddisk".to_owned()
        };
        let mount_points = p_paths(fs, "MountPoints");
        let (used, available) = match mount_points.first().map(rustix::fs::statvfs) {
            Some(Ok(st)) => {
                let total = st.f_blocks * st.f_frsize;
                let free = st.f_bfree * st.f_frsize;
                (
                    Some(total.saturating_sub(free)),
                    Some(st.f_bavail * st.f_frsize),
                )
            }
            _ => (None, None),
        };
        out.push(Volume {
            object_path: path.as_str().to_owned(),
            device: {
                let preferred = p_path(block, "PreferredDevice");
                if preferred.as_os_str().is_empty() {
                    p_path(block, "Device")
                } else {
                    preferred
                }
            },
            name,
            label,
            uuid: p_str(block, "IdUUID"),
            fs_type,
            size,
            used,
            available,
            mount_points,
            removable,
            ejectable,
            system: p_bool(block, "HintSystem"),
            auto: p_bool(block, "HintAuto"),
            usb: bus == "usb",
            read_only: p_bool(block, "ReadOnly"),
            medium,
            icon_name,
            drive: (!drive_path.is_empty() && drive_path != "/").then_some(drive_path),
        });
    }
    // Removable media first (that is what users plug in to use), then by name.
    out.sort_by(|a, b| {
        b.removable
            .cmp(&a.removable)
            .then_with(|| a.system.cmp(&b.system))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

/// Whether a Windows in hibernation (also its "fast startup") left its
/// memory on this drive. It would not notice changes made meanwhile and
/// destroy files when it wakes up.
fn windows_sleeps(root: &std::path::Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 4];
    std::fs::File::open(root.join("hiberfil.sys"))
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok_and(|()| head.eq_ignore_ascii_case(b"hibr"))
}

/// Connection to UDisks2.
#[derive(Debug, Clone)]
pub struct Drives {
    conn: Connection,
}

type Options = HashMap<&'static str, Variant<'static>>;

impl Drives {
    /// Connects to the system bus and checks that UDisks2 answers.
    pub fn connect() -> Result<Self, DrivesError> {
        let conn = zbus::block_on(Connection::system())
            .map_err(|e| DrivesError::Unavailable(e.to_string()))?;
        let me = Self { conn };
        me.managed_objects()?;
        Ok(me)
    }

    /// Connects to an explicit bus address (tests, containers).
    pub fn connect_address(address: &str) -> Result<Self, DrivesError> {
        let builder = zbus::connection::Builder::address(address);
        let conn =
            zbus::block_on(builder.build()).map_err(|e| DrivesError::Unavailable(e.to_string()))?;
        let me = Self { conn };
        me.managed_objects()?;
        Ok(me)
    }

    fn call<B, R>(&self, path: &str, iface: &str, method: &str, body: &B) -> Result<R, DrivesError>
    where
        B: zbus::export::serde::Serialize + zbus::DynamicType,
        R: for<'d> zbus::export::serde::Deserialize<'d> + zbus::Type,
    {
        zbus::block_on(async {
            let reply = self
                .conn
                .call_method(Some(SERVICE), path, Some(iface), method, body)
                .await
                .map_err(map_err)?;
            reply.body().deserialize::<R>().map_err(map_err)
        })
    }

    fn managed_objects(&self) -> Result<ManagedObjects, DrivesError> {
        self.call(
            ROOT,
            "org.freedesktop.DBus.ObjectManager",
            "GetManagedObjects",
            &(),
        )
    }

    /// All file systems, phones and removable ones first.
    pub fn volumes(&self) -> Result<Vec<Volume>, DrivesError> {
        let mut all = phones::list();
        all.extend(volumes_from(&self.managed_objects()?));
        Ok(all)
    }

    /// Mounts a volume (polkit may ask for a password) and returns the
    /// mount point.
    ///
    /// Drives are often pulled out without ejecting them. The kernel then
    /// refuses to write to NTFS, where Windows just cleans up; the same
    /// happens here, unless a sleeping Windows still counts on the drive.
    /// What cannot be repaired is opened for reading, so the files are
    /// within reach.
    pub fn mount(&self, volume: &Volume) -> Result<PathBuf, DrivesError> {
        let first = match self.mount_with(volume, HashMap::new()) {
            Err(e @ DrivesError::Failed(_)) => e,
            done => return done,
        };
        let read_only = || HashMap::from([("options", Variant::from("ro"))]);
        let at = self.mount_with(volume, read_only()).map_err(|_| first)?;
        let repairable = volume.fs_type == "ntfs" && volume.auto && !volume.system;
        if !repairable || windows_sleeps(&at) || self.unmount(volume).is_err() {
            return Ok(at);
        }
        let opts: Options = HashMap::new();
        // Whether it helped shows with the next try.
        let _ = self.call::<_, bool>(&volume.object_path, IFACE_FS, "Repair", &(opts,));
        self.mount_with(volume, HashMap::new())
            .or_else(|_| self.mount_with(volume, read_only()))
    }

    fn mount_with(&self, volume: &Volume, opts: Options) -> Result<PathBuf, DrivesError> {
        let path: String = self.call(&volume.object_path, IFACE_FS, "Mount", &(opts,))?;
        Ok(PathBuf::from(path))
    }

    /// Unmounts a volume.
    pub fn unmount(&self, volume: &Volume) -> Result<(), DrivesError> {
        if phones::is_phone(volume) {
            return phones::eject(volume);
        }
        let opts: Options = HashMap::new();
        self.call::<_, ()>(&volume.object_path, IFACE_FS, "Unmount", &(opts,))
    }

    /// Unmounts all file systems of the volume's drive, then ejects the
    /// medium or powers the drive off, whichever the drive supports. After
    /// this the device can be unplugged safely.
    pub fn eject(&self, volume: &Volume) -> Result<(), DrivesError> {
        if phones::is_phone(volume) {
            return phones::eject(volume);
        }
        let Some(drive) = volume.drive.clone() else {
            return Err(DrivesError::Failed("volume has no drive".into()));
        };
        let objects = self.managed_objects()?;
        for v in volumes_from(&objects) {
            if v.drive.as_deref() == Some(drive.as_str()) && v.is_mounted() {
                self.unmount(&v)?;
            }
        }
        let props = objects
            .iter()
            .find(|(p, _)| p.as_str() == drive)
            .and_then(|(_, i)| i.iter().find(|(k, _)| k.as_str() == IFACE_DRIVE))
            .map(|(_, v)| v);
        let opts: Options = HashMap::new();
        if p_bool(props, "Ejectable") {
            self.call::<_, ()>(&drive, IFACE_DRIVE, "Eject", &(opts,))?;
        } else if p_bool(props, "CanPowerOff") {
            self.call::<_, ()>(&drive, IFACE_DRIVE, "PowerOff", &(opts,))?;
        } else {
            return Err(DrivesError::Failed("drive cannot be ejected".into()));
        }
        Ok(())
    }

    /// Starts watching for changes. Events arrive on the returned channel
    /// from a background thread, which ends when the receiver is dropped
    /// (at the next event) or the bus connection closes.
    pub fn watch(&self) -> Result<Receiver<DriveEvent>, DrivesError> {
        let rule = MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(SERVICE)
            .path_namespace(ROOT)
            .build()
            .map_err(map_err)?;
        let mut stream = zbus::block_on(MessageStream::for_match_rule(rule, &self.conn, None))
            .map_err(map_err)?;
        let (tx, rx) = mpsc::channel();
        let phones = tx.clone();
        std::thread::Builder::new()
            .name("orbit-phones".into())
            .spawn(move || {
                let Ok(table) = std::fs::File::open("/proc/self/mounts") else {
                    return;
                };
                let mut known = phones::list();
                while phones::wait(&table).is_ok() {
                    let now = phones::list();
                    if now != known {
                        known = now;
                        if phones.send(DriveEvent::Changed("phones".into())).is_err() {
                            return;
                        }
                    }
                }
            })
            .map_err(|e| DrivesError::Failed(e.to_string()))?;
        std::thread::Builder::new()
            .name("orbit-udisks".into())
            .spawn(move || loop {
                let next = zbus::block_on(std::future::poll_fn(|cx| {
                    std::pin::Pin::new(&mut stream).poll_next(cx)
                }));
                let Some(Ok(msg)) = next else {
                    return;
                };
                if let Some(ev) = event_of(&msg) {
                    if tx.send(ev).is_err() {
                        return;
                    }
                }
            })
            .map_err(|e| DrivesError::Failed(e.to_string()))?;
        Ok(rx)
    }
}

fn event_of(msg: &zbus::Message) -> Option<DriveEvent> {
    let header = msg.header();
    let member = header.member()?.as_str().to_owned();
    match member.as_str() {
        "InterfacesAdded" | "InterfacesRemoved" => {
            let body = msg.body();
            let path: zbus::OwnedObjectPath = body
                .deserialize::<(zbus::OwnedObjectPath, OwnedVariantIgnore)>()
                .map(|(p, _)| p)
                .or_else(|_| {
                    body.deserialize::<(zbus::OwnedObjectPath, Vec<String>)>()
                        .map(|(p, _)| p)
                })
                .ok()?;
            let path = path.as_str().to_owned();
            Some(if member == "InterfacesAdded" {
                DriveEvent::Added(path)
            } else {
                DriveEvent::Removed(path)
            })
        }
        "PropertiesChanged" => Some(DriveEvent::Changed(header.path()?.as_str().to_owned())),
        _ => None,
    }
}

/// The dictionary of `InterfacesAdded`, decoded only to get past it.
type OwnedVariantIgnore = HashMap<String, HashMap<String, OwnedVariant>>;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn a_sleeping_windows_is_recognised() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let file = tmp.path().join("hiberfil.sys");
        assert!(!windows_sleeps(tmp.path()));
        std::fs::write(&file, b"\0\0\0\0rest").unwrap_or_default();
        assert!(!windows_sleeps(tmp.path()), "switched off properly");
        std::fs::write(&file, b"HIBRrest").unwrap_or_default();
        assert!(windows_sleeps(tmp.path()));
    }

    #[test]
    fn sizes_are_readable() {
        assert_eq!(format_size(999), "999 B");
        assert_eq!(format_size(1_500), "1.5 kB");
        assert_eq!(format_size(32_000_000_000), "32 GB");
    }

    fn v(x: Variant<'static>) -> OwnedVariant {
        OwnedVariant::try_from(x).unwrap()
    }

    fn path_bytes(p: &str) -> OwnedVariant {
        let mut b = p.as_bytes().to_vec();
        b.push(0);
        v(Variant::from(b))
    }

    fn iface(
        name: &str,
        props: Vec<(&str, OwnedVariant)>,
    ) -> (zbus::names::OwnedInterfaceName, Props) {
        (
            zbus::names::OwnedInterfaceName::try_from(name).unwrap(),
            props.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
        )
    }

    #[test]
    fn volumes_from_managed_objects() {
        let mut objects: ManagedObjects = HashMap::new();
        let drive = "/org/freedesktop/UDisks2/drives/Stick";
        let op = |p: &str| zbus::OwnedObjectPath::try_from(p).unwrap();
        objects.insert(
            op(drive),
            [iface(
                IFACE_DRIVE,
                vec![
                    ("Removable", v(Variant::from(true))),
                    ("Ejectable", v(Variant::from(false))),
                    ("CanPowerOff", v(Variant::from(true))),
                    ("ConnectionBus", v(Variant::from("usb"))),
                    ("Model", v(Variant::from("Flash Disk"))),
                ],
            )]
            .into_iter()
            .collect(),
        );
        let stick_mp = std::env::temp_dir();
        let mut mps = Vec::new();
        let mut b = stick_mp.to_string_lossy().as_bytes().to_vec();
        b.push(0);
        mps.push(b);
        objects.insert(
            op("/org/freedesktop/UDisks2/block_devices/sdb1"),
            [
                iface(
                    IFACE_BLOCK,
                    vec![
                        ("Device", path_bytes("/dev/sdb1")),
                        ("IdLabel", v(Variant::from(""))),
                        ("IdType", v(Variant::from("vfat"))),
                        ("Size", v(Variant::from(16_000_000_000u64))),
                        (
                            "Drive",
                            v(Variant::ObjectPath(
                                zbus::ObjectPath::try_from(drive).unwrap(),
                            )),
                        ),
                    ],
                ),
                iface(IFACE_FS, vec![("MountPoints", v(Variant::from(mps)))]),
            ]
            .into_iter()
            .collect(),
        );
        objects.insert(
            op("/org/freedesktop/UDisks2/block_devices/sda2"),
            [
                iface(
                    IFACE_BLOCK,
                    vec![
                        ("Device", path_bytes("/dev/sda2")),
                        ("IdLabel", v(Variant::from("Data"))),
                        ("HintSystem", v(Variant::from(true))),
                    ],
                ),
                iface(IFACE_FS, vec![]),
            ]
            .into_iter()
            .collect(),
        );
        objects.insert(
            op("/org/freedesktop/UDisks2/block_devices/loop0"),
            [
                iface(IFACE_BLOCK, vec![("IdLabel", v(Variant::from("snap")))]),
                iface(IFACE_FS, vec![]),
                iface(IFACE_LOOP, vec![("SetupByUID", v(Variant::from(0u32)))]),
            ]
            .into_iter()
            .collect(),
        );
        objects.insert(
            op("/org/freedesktop/UDisks2/block_devices/sda1"),
            [
                iface(IFACE_BLOCK, vec![("HintIgnore", v(Variant::from(true)))]),
                iface(IFACE_FS, vec![]),
            ]
            .into_iter()
            .collect(),
        );
        let vols = volumes_from(&objects);
        let names: Vec<&str> = vols.iter().map(|v| v.name.as_str()).collect();
        if crate::sys::uid() == 0 {
            // As root the loop device counts as attached by the user; its
            // place in the list follows the device order, so only the set
            // of names is checked here.
            let mut sorted = names.clone();
            sorted.sort_unstable();
            assert_eq!(sorted, vec!["Data", "Flash Disk", "snap"]);
        } else {
            assert_eq!(names, vec!["Flash Disk", "Data"]);
        }
        let stick = &vols[0];
        assert!(stick.removable && stick.ejectable && !stick.system);
        assert_eq!(stick.icon_name, "drive-removable-media-usb");
        assert_eq!(stick.medium, Medium::Disk);
        assert_eq!(stick.device, PathBuf::from("/dev/sdb1"));
        assert_eq!(stick.mount_points, vec![stick_mp]);
        assert!(stick.used.is_some() && stick.available.is_some());
        assert_eq!(stick.drive.as_deref(), Some(drive));
        let Some(data) = vols.iter().find(|v| v.name == "Data") else {
            panic!("no Data volume");
        };
        assert!(data.system && !data.is_mounted() && data.drive.is_none());
        assert_eq!(data.icon_name, "drive-harddisk");
    }

    #[test]
    fn cards_and_discs_are_told_from_disks() {
        let of = |props: Vec<(&str, OwnedVariant)>| {
            let drive = "/org/freedesktop/UDisks2/drives/X";
            let op = |p: &str| zbus::OwnedObjectPath::try_from(p).unwrap();
            let block = iface(
                IFACE_BLOCK,
                vec![(
                    "Drive",
                    v(Variant::ObjectPath(
                        zbus::ObjectPath::try_from(drive).unwrap(),
                    )),
                )],
            );
            let objects: ManagedObjects = [
                (op(drive), [iface(IFACE_DRIVE, props)].into_iter().collect()),
                (
                    op("/org/freedesktop/UDisks2/block_devices/x"),
                    [block, iface(IFACE_FS, vec![])].into_iter().collect(),
                ),
            ]
            .into_iter()
            .collect();
            volumes_from(&objects)[0].medium
        };
        let text = |s: &'static str| v(Variant::from(s));
        assert_eq!(of(vec![("Media", text("flash_sd"))]), Medium::Card);
        assert_eq!(of(vec![("ConnectionBus", text("sdio"))]), Medium::Card);
        assert_eq!(of(vec![("Media", text("thumb"))]), Medium::Disk);
        assert_eq!(of(vec![("Optical", v(Variant::from(true)))]), Medium::Disc);
        assert_eq!(of(vec![]), Medium::Disk);
    }

    #[test]
    fn missing_bus_is_unavailable() {
        let tmp = tempfile::tempdir().unwrap();
        let addr = format!("unix:path={}", tmp.path().join("no-bus").display());
        match Drives::connect_address(&addr) {
            Err(DrivesError::Unavailable(_)) => {}
            other => panic!("expected Unavailable, got {other:?}"),
        }
    }

    #[test]
    fn live_udisks_if_present() {
        // On a machine with UDisks2 this lists the real volumes read-only;
        // in a container without a system bus it must fail cleanly.
        match Drives::connect() {
            Ok(d) => {
                let vols = d.volumes().unwrap();
                for v in &vols {
                    assert!(!v.object_path.is_empty());
                    assert!(!v.name.is_empty());
                    assert!(!v.icon_name.is_empty());
                    if v.is_mounted() {
                        assert!(v.used.is_some());
                    }
                }
                let _rx = d.watch().unwrap();
            }
            Err(DrivesError::Unavailable(_)) => {}
            Err(e) => panic!("unexpected {e}"),
        }
    }
}
