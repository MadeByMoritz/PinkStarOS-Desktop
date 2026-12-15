// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Reading small kernel files into reused buffers.
//!
//! Every file under `/proc` and `/sys` is generated on `read`, so the cost
//! is dominated by the syscalls. These helpers keep it at `openat` + one or
//! two `read` + `close` per file and never allocate once the buffer has
//! grown to the largest file seen.

use std::{
    ffi::CStr,
    io,
    os::fd::{AsFd, OwnedFd},
    path::Path,
};

use rustix::{
    fs::{Mode, OFlags},
    io::Errno,
};

/// Opens a directory to be used as the base for `openat`.
pub(crate) fn open_dir(path: &Path) -> io::Result<OwnedFd> {
    Ok(rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )?)
}

/// Opens `name` (relative to `dir`) for reading.
pub(crate) fn open_at<P: rustix::path::Arg>(dir: impl AsFd, name: P) -> io::Result<OwnedFd> {
    Ok(rustix::fs::openat(
        dir,
        name,
        OFlags::RDONLY | OFlags::CLOEXEC,
        Mode::empty(),
    )?)
}

/// Reads all of `name` (relative to `dir`) into `buf`, replacing its
/// contents.
pub(crate) fn read_at<P: rustix::path::Arg>(
    dir: impl AsFd,
    name: P,
    buf: &mut Vec<u8>,
) -> io::Result<()> {
    let fd = open_at(dir, name)?;
    read_from(&fd, buf)
}

/// Reads a whole file at an absolute or relative path into `buf`.
pub(crate) fn read_path(path: &Path, buf: &mut Vec<u8>) -> io::Result<()> {
    let fd = rustix::fs::open(path, OFlags::RDONLY | OFlags::CLOEXEC, Mode::empty())?;
    read_from(&fd, buf)
}

/// Reads the whole file behind an open descriptor from offset 0 into `buf`.
///
/// Kernel files are regenerated on a read from offset 0, so a descriptor
/// kept open between samples yields fresh contents with a single `pread`.
/// Like procps, a short read counts as the end of the file: procfs and
/// sysfs hand out everything they have in one go, and this saves the extra
/// `read` that would only return 0.
pub(crate) fn read_from(fd: &OwnedFd, buf: &mut Vec<u8>) -> io::Result<()> {
    buf.clear();
    if buf.capacity() < 1024 {
        buf.reserve(1024);
    }
    loop {
        let offset = buf.len() as u64;
        let room = buf.capacity() - buf.len();
        match rustix::io::pread(fd, buf.spare_capacity_mut(), offset) {
            Ok(([], _)) => return Ok(()),
            Ok((filled, _)) => {
                let n = filled.len();
                // SAFETY: `pread` initialized exactly `n` bytes of the spare
                // capacity, directly after the current length.
                unsafe { buf.set_len(buf.len() + n) };
                if n < room {
                    return Ok(());
                }
                buf.reserve(buf.capacity());
            }
            Err(Errno::INTR) => {}
            Err(e) => return Err(e.into()),
        }
    }
}

/// Formats `<pid>/<file>` into a stack buffer as a C string, so opening a
/// per-process file needs no heap allocation.
pub(crate) struct PidPath {
    buf: [u8; 48],
}

impl PidPath {
    pub(crate) fn new() -> Self {
        Self { buf: [0; 48] }
    }

    /// Returns `"<pid>/<file>\0"`; `file` must be short and free of NULs.
    pub(crate) fn get(&mut self, pid: u32, file: &str) -> &CStr {
        let mut digits = [0u8; 10];
        let mut n = pid;
        let mut len = 0;
        loop {
            digits[len] = b'0' + (n % 10) as u8;
            len += 1;
            n /= 10;
            if n == 0 {
                break;
            }
        }
        let mut pos = 0;
        for i in (0..len).rev() {
            self.buf[pos] = digits[i];
            pos += 1;
        }
        self.buf[pos] = b'/';
        pos += 1;
        let file = file.as_bytes();
        let take = file.len().min(self.buf.len() - pos - 1);
        self.buf[pos..pos + take].copy_from_slice(&file[..take]);
        pos += take;
        self.buf[pos] = 0;
        CStr::from_bytes_with_nul(&self.buf[..=pos]).unwrap_or(c"")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pid_path_formats() {
        let mut p = PidPath::new();
        assert_eq!(p.get(0, "stat").to_bytes(), b"0/stat");
        assert_eq!(p.get(4194304, "cmdline").to_bytes(), b"4194304/cmdline");
        assert_eq!(p.get(u32::MAX, "io").to_bytes(), b"4294967295/io");
    }

    #[test]
    fn reads_whole_file() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let data: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(dir.path().join("f"), &data)?;
        let fd = open_dir(dir.path())?;
        let mut buf = Vec::new();
        read_at(&fd, "f", &mut buf)?;
        assert_eq!(buf, data);
        read_path(&dir.path().join("f"), &mut buf)?;
        assert_eq!(buf, data);
        let kept = open_at(&fd, "f")?;
        std::fs::write(dir.path().join("f"), b"short")?;
        read_from(&kept, &mut buf)?;
        assert_eq!(buf, b"short");
        Ok(())
    }

    #[test]
    fn kept_proc_descriptor_sees_new_values() -> io::Result<()> {
        // The whole sampler relies on procfs regenerating a file on every
        // read from offset 0.
        let proc_dir = open_dir(Path::new("/proc"))?;
        let fd = open_at(&proc_dir, "self/stat")?;
        let mut a = Vec::new();
        let mut b = Vec::new();
        read_from(&fd, &mut a)?;
        let start = std::time::Instant::now();
        let mut spin = 0u64;
        while start.elapsed() < std::time::Duration::from_millis(60) {
            spin = spin.wrapping_add(1);
        }
        read_from(&fd, &mut b)?;
        assert!(spin > 0);
        assert_ne!(a, b, "utime should have advanced");
        Ok(())
    }
}
