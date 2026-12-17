// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Phones whose files `orbit-mtp` shows in folders. They are listed and
//! ejected like drives, though UDisks2 knows nothing of them.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::drives::{DrivesError, Medium, Volume};

const FS_TYPE: &str = "fuse.orbit-mtp";
/// In front of the path in [`Volume::object_path`].
const PREFIX: &str = "phone:";

/// The phones of this user.
pub fn list() -> Vec<Volume> {
    let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR").filter(|p| !p.is_empty()) else {
        return Vec::new();
    };
    let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    from_mounts(&mounts, Path::new(&runtime))
}

fn from_mounts(mounts: &str, runtime: &Path) -> Vec<Volume> {
    mounts
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(' ');
            let (_, path, kind) = (fields.next()?, fields.next()?, fields.next()?);
            let path = PathBuf::from(unescape(path));
            (kind == FS_TYPE && path.starts_with(runtime)).then(|| volume(path))
        })
        .collect()
}

/// Blanks and the like stand as octal numbers in the list of mounts.
fn unescape(path: &str) -> String {
    let mut out = Vec::new();
    let mut rest = path.as_bytes();
    while let [first, tail @ ..] = rest {
        let code = tail
            .get(..3)
            .filter(|_| *first == b'\\')
            .and_then(|d| std::str::from_utf8(d).ok())
            .and_then(|d| u8::from_str_radix(d, 8).ok());
        match code {
            Some(byte) => {
                out.push(byte);
                rest = &tail[3..];
            }
            None => {
                out.push(*first);
                rest = tail;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn volume(path: PathBuf) -> Volume {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    Volume {
        object_path: format!("{PREFIX}{}", path.display()),
        device: PathBuf::new(),
        label: name.clone(),
        name,
        uuid: String::new(),
        fs_type: "mtp".into(),
        size: 0,
        used: None,
        available: None,
        mount_points: vec![path],
        removable: true,
        ejectable: true,
        system: false,
        auto: true,
        usb: true,
        read_only: false,
        medium: Medium::Phone,
        icon_name: "phone".into(),
        drive: None,
    }
}

/// Whether a volume is a phone.
pub fn is_phone(volume: &Volume) -> bool {
    volume.object_path.starts_with(PREFIX)
}

/// Ends the connection to a phone; the program behind it ends, too.
pub fn eject(volume: &Volume) -> Result<(), DrivesError> {
    let Some(path) = volume.mount_points.first() else {
        return Ok(());
    };
    let out = Command::new("fusermount3")
        .arg("-u")
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| DrivesError::Failed(e.to_string()))?;
    if out.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    Err(if text.contains("busy") {
        DrivesError::Busy(text)
    } else {
        DrivesError::Failed(text)
    })
}

/// Waits until something was mounted or unmounted. `table` is
/// `/proc/self/mounts`, opened before.
pub fn wait(table: &std::fs::File) -> std::io::Result<()> {
    use rustix::event::{poll, PollFd, PollFlags};
    let mut fds = [PollFd::new(table, PollFlags::PRI | PollFlags::ERR)];
    poll(&mut fds, None)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_phones_of_this_user_are_listed() {
        let mounts =
            "orbit-mtp:Pixel\\0407 /run/user/1000/orbit-phones/Pixel\\0407 fuse.orbit-mtp rw 0 0\n\
                      orbit-mtp:X /run/user/1001/orbit-phones/X fuse.orbit-mtp rw 0 0\n\
                      /dev/sda1 / ext4 rw 0 0\n";
        let list = from_mounts(mounts, Path::new("/run/user/1000"));
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "Pixel 7");
        assert!(is_phone(&list[0]) && list[0].is_mounted());
        assert_eq!(unescape("a\\134b"), "a\\b");
    }
}
