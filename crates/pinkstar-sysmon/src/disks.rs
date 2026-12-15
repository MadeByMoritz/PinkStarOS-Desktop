// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Mounted file systems (`/proc/self/mountinfo` plus `statvfs`) and block
//! device throughput (`/proc/diskstats`).

use std::{collections::HashSet, path::PathBuf};

use crate::parse::{fields, lines, u64_of};

/// Space on one mounted file system, in bytes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Disk {
    /// Mount source, usually a device node such as `/dev/nvme0n1p2`.
    pub device: String,
    /// Where it is mounted.
    pub mount_point: PathBuf,
    /// File system type (`ext4`, `btrfs`, `vfat`, ...).
    pub fs_type: String,
    /// Size.
    pub total: u64,
    /// Free for unprivileged users.
    pub available: u64,
    /// In use (`total - free`, where free includes the root reserve).
    pub used: u64,
    /// Mounted read-only.
    pub read_only: bool,
}

impl Disk {
    /// Share in use, 0 to 100. The root reserve counts as unavailable, as in
    /// `df`.
    pub fn used_percent(&self) -> f32 {
        let usable = self.used + self.available;
        if usable == 0 {
            0.0
        } else {
            (self.used as f64 * 100.0 / usable as f64) as f32
        }
    }
}

/// File system types that never hold user data. Checked before anything
/// else so their mounts are dropped even with a `/dev` source.
const PSEUDO: &[&str] = &[
    "autofs",
    "binfmt_misc",
    "bpf",
    "cgroup",
    "cgroup2",
    "configfs",
    "debugfs",
    "devpts",
    "devtmpfs",
    "efivarfs",
    "fusectl",
    "hugetlbfs",
    "mqueue",
    "nsfs",
    "overlay",
    "proc",
    "pstore",
    "ramfs",
    "rpc_pipefs",
    "securityfs",
    "selinuxfs",
    "squashfs",
    "sysfs",
    "tmpfs",
    "tracefs",
];

/// File systems without a device node that still hold real data.
const DEVICELESS_REAL: &[&str] = &["btrfs", "zfs", "bcachefs"];

/// One line of mountinfo that survived the filter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Mount {
    pub(crate) dev: (u32, u32),
    pub(crate) mount_point: PathBuf,
    pub(crate) fs_type: String,
    pub(crate) source: String,
    pub(crate) read_only: bool,
}

/// Decodes the octal escapes (`\040` for space) mountinfo uses.
fn unescape(field: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(field.len());
    let mut i = 0;
    while i < field.len() {
        if field[i] == b'\\' && i + 4 <= field.len() {
            let oct = &field[i + 1..i + 4];
            if oct.iter().all(|b| (b'0'..=b'7').contains(b)) {
                let v = (u32::from(oct[0] - b'0') << 6)
                    | (u32::from(oct[1] - b'0') << 3)
                    | u32::from(oct[2] - b'0');
                if let Ok(byte) = u8::try_from(v) {
                    out.push(byte);
                    i += 4;
                    continue;
                }
            }
        }
        out.push(field[i]);
        i += 1;
    }
    out
}

/// Parses mountinfo and keeps the mounts that hold user data, one per
/// device (bind mounts and btrfs subvolumes of the same device share their
/// space, so the shortest mount point represents them).
pub(crate) fn parse_mountinfo(buf: &[u8]) -> Vec<Mount> {
    use std::os::unix::ffi::OsStringExt;
    let mut mounts: Vec<Mount> = Vec::new();
    for line in lines(buf) {
        // Format: id parent major:minor root mount-point options [tags...] - fstype source super-options
        let cols: Vec<&[u8]> = fields(line).collect();
        let Some(sep) = cols.iter().position(|c| *c == b"-") else {
            continue;
        };
        if cols.len() < sep + 3 || sep < 6 {
            continue;
        }
        let fs_type = String::from_utf8_lossy(cols[sep + 1]).into_owned();
        let source = String::from_utf8_lossy(&unescape(cols[sep + 2])).into_owned();
        let base_type = fs_type.split('.').next().unwrap_or("");
        if PSEUDO.contains(&base_type) {
            continue;
        }
        let real = source.starts_with("/dev/") || DEVICELESS_REAL.contains(&base_type);
        if !real {
            continue;
        }
        let mut dev = cols[2].split(|&b| b == b':');
        let (Some(major), Some(minor)) = (
            dev.next()
                .and_then(u64_of)
                .and_then(|v| u32::try_from(v).ok()),
            dev.next()
                .and_then(u64_of)
                .and_then(|v| u32::try_from(v).ok()),
        ) else {
            continue;
        };
        let mount_point = PathBuf::from(std::ffi::OsString::from_vec(unescape(cols[4])));
        let read_only = cols[5].split(|&b| b == b',').any(|o| o == b"ro");
        let mount = Mount {
            dev: (major, minor),
            mount_point,
            fs_type,
            source,
            read_only,
        };
        match mounts.iter_mut().find(|m| m.dev == mount.dev) {
            Some(existing) => {
                if mount.mount_point.as_os_str().len() < existing.mount_point.as_os_str().len() {
                    *existing = mount;
                }
            }
            None => mounts.push(mount),
        }
    }
    mounts
}

/// Cumulative counters of one block device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct DiskCounters {
    pub(crate) read_bytes: u64,
    pub(crate) written_bytes: u64,
    /// Milliseconds the device had I/O in flight.
    pub(crate) io_ms: u64,
}

/// Throughput of one block device between two samples.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiskIo {
    /// Kernel name (`sda`, `nvme0n1`).
    pub name: String,
    /// Bytes read per second.
    pub read_per_sec: f64,
    /// Bytes written per second.
    pub write_per_sec: f64,
    /// Bytes read since boot.
    pub read_total: u64,
    /// Bytes written since boot.
    pub written_total: u64,
    /// Share of time with I/O in flight, 0 to 100.
    pub busy_percent: f32,
    pub(crate) busy_ms: u64,
}

/// Parses `/proc/diskstats`, keeping devices in `whole` (the entries of
/// `/sys/block`, so partitions are skipped) except loop and RAM disks.
pub(crate) fn parse_diskstats<'a>(
    buf: &'a [u8],
    whole: &'a HashSet<String>,
) -> impl Iterator<Item = (&'a str, DiskCounters)> + 'a {
    lines(buf).filter_map(move |line| {
        let mut cols = fields(line);
        let _major = cols.next()?;
        let _minor = cols.next()?;
        let name = std::str::from_utf8(cols.next()?).ok()?;
        if name.starts_with("loop") || name.starts_with("ram") {
            return None;
        }
        // /sys/block spells a slash in device names as '!'.
        let sys_name_matches = if name.contains('/') {
            whole.contains(&name.replace('/', "!"))
        } else {
            whole.contains(name)
        };
        if !sys_name_matches {
            return None;
        }
        let v: Vec<u64> = cols.take(10).filter_map(u64_of).collect();
        if v.len() < 10 {
            return None;
        }
        // Sectors are always 512 bytes in this file, whatever the device.
        Some((
            name,
            DiskCounters {
                read_bytes: v[2].saturating_mul(512),
                written_bytes: v[6].saturating_mul(512),
                io_ms: v[9],
            },
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOUNTINFO: &[u8] = b"\
22 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw\n\
23 22 0:5 / /dev rw,nosuid shared:2 - devtmpfs udev rw\n\
24 22 259:1 / /boot/efi rw,relatime shared:3 - vfat /dev/nvme0n1p1 rw\n\
25 22 0:30 / /run rw shared:4 - tmpfs tmpfs rw\n\
26 22 7:0 / /snap/core/1 ro shared:5 - squashfs /dev/loop0 ro\n\
27 22 259:2 /home /srv/bind rw shared:1 - ext4 /dev/nvme0n1p2 rw\n\
28 22 0:40 / /mnt/data rw shared:6 - btrfs /dev/sda1 rw\n\
29 28 0:40 /@home /mnt/data/home rw shared:7 - btrfs /dev/sda1 rw\n\
30 22 8:17 / /media/USB\\040Stick ro,nosuid shared:8 master:1 - vfat /dev/sdb1 ro\n\
31 22 0:50 / /net rw - nfs4 server:/export rw\n\
32 22 0:51 / /run/user/1000/doc rw - fuse.portal portal rw\n";

    #[test]
    fn filters_and_dedupes_mounts() {
        let m = parse_mountinfo(MOUNTINFO);
        let points: Vec<_> = m
            .iter()
            .map(|m| m.mount_point.to_string_lossy().into_owned())
            .collect();
        assert_eq!(points, ["/", "/boot/efi", "/mnt/data", "/media/USB Stick"]);
        assert!(m[3].read_only);
        assert_eq!(m[2].fs_type, "btrfs");
        assert_eq!(m[0].source, "/dev/nvme0n1p2");
    }

    #[test]
    fn unescapes_octal() {
        assert_eq!(unescape(b"a\\040b\\134c"), b"a b\\c");
        assert_eq!(unescape(b"end\\04"), b"end\\04");
        assert_eq!(unescape(b"\\999"), b"\\999");
    }

    #[test]
    fn diskstats_whole_devices_only() {
        let buf = b"\
 259 0 nvme0n1 100 0 2000 50 200 0 4000 80 0 120 130 0 0 0 0\n\
 259 1 nvme0n1p1 10 0 200 5 20 0 400 8 0 12 13\n\
   7 0 loop0 1 0 2 0 0 0 0 0 0 0 0\n\
 104 0 cciss/c0d0 1 0 8 0 1 0 8 0 0 3 3\n";
        let whole: HashSet<String> = ["nvme0n1", "nvme0n1p1x", "loop0", "cciss!c0d0"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let got: Vec<_> = parse_diskstats(buf, &whole).collect();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].0, "nvme0n1");
        assert_eq!(got[0].1.read_bytes, 2000 * 512);
        assert_eq!(got[0].1.written_bytes, 4000 * 512);
        assert_eq!(got[0].1.io_ms, 120);
        assert_eq!(got[1].0, "cciss/c0d0");
    }

    #[test]
    fn used_percent() {
        let d = Disk {
            total: 100,
            used: 45,
            available: 45,
            ..Default::default()
        };
        assert!((d.used_percent() - 50.0).abs() < 0.01);
        assert_eq!(Disk::default().used_percent(), 0.0);
    }
}
