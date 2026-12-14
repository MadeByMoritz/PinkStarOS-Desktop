// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Copying and moving.

use std::ffi::OsString;
use std::fs::{self, File, FileTimes, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rustix::fs::{AtFlags, FileType, Mode, RenameFlags, Timespec, Timestamps, CWD};
use rustix::io::Errno;

use super::delete::remove_tree;
use super::simple::unique_name;
use super::{is_within, scan, Conflict, Ctx, JobHandler, JobReport, Resolution, Step, Stop};
use crate::cancel::CancelToken;

/// Chunk size for `copy_file_range` and the read/write fallback. Large
/// enough for full disk speed, small enough to react to cancel quickly.
const CHUNK: usize = 8 << 20;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Removes a temporary file when dropped, unless disarmed. This is what
/// guarantees that a cancelled or failed copy never leaves a half-written
/// file behind: data is written under a hidden temporary name and only
/// renamed into place when complete.
struct TempGuard {
    path: PathBuf,
    armed: bool,
}

impl Drop for TempGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn temp_path(dir: &Path, name: &std::ffi::OsStr) -> PathBuf {
    let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut s = OsString::from(".");
    s.push(name);
    s.push(format!(".pinkstar-{}-{n}.part", std::process::id()));
    dir.join(s)
}

enum FileErr {
    Io(io::Error),
    Cancelled,
}

impl From<io::Error> for FileErr {
    fn from(e: io::Error) -> Self {
        FileErr::Io(e)
    }
}

fn to_timespec(t: SystemTime) -> Timespec {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => Timespec {
            tv_sec: i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
            tv_nsec: i64::from(d.subsec_nanos()),
        },
        Err(e) => {
            let d = e.duration();
            let mut sec = -i64::try_from(d.as_secs()).unwrap_or(i64::MAX);
            let mut nsec = i64::from(d.subsec_nanos());
            if nsec > 0 {
                sec -= 1;
                nsec = 1_000_000_000 - nsec;
            }
            Timespec {
                tv_sec: sec,
                tv_nsec: nsec,
            }
        }
    }
}

fn meta_times(meta: &Metadata) -> (SystemTime, SystemTime) {
    let conv = |s: i64, ns: i64| {
        let ns = u32::try_from(ns).unwrap_or(0);
        if s >= 0 {
            UNIX_EPOCH + Duration::new(s.unsigned_abs(), ns)
        } else {
            UNIX_EPOCH - Duration::from_secs(s.unsigned_abs()) + Duration::from_nanos(u64::from(ns))
        }
    };
    (
        conv(meta.atime(), meta.atime_nsec()),
        conv(meta.mtime(), meta.mtime_nsec()),
    )
}

/// Sets access and modification time without following a final symlink.
fn set_times_nofollow(path: &Path, meta: &Metadata) -> io::Result<()> {
    let (a, m) = meta_times(meta);
    let ts = Timestamps {
        last_access: to_timespec(a),
        last_modification: to_timespec(m),
    };
    rustix::fs::utimensat(CWD, path, &ts, AtFlags::SYMLINK_NOFOLLOW).map_err(io::Error::from)
}

/// Copies the bytes of `inp` into `out`: a reflink where the file system
/// supports it (instant, shares blocks), else `copy_file_range` (in-kernel,
/// no user-space buffer), else plain read/write.
fn copy_data(inp: &File, out: &File, len: u64, ctx: &mut Ctx<'_>) -> Result<(), FileErr> {
    if len > 0 && rustix::fs::ioctl_ficlone(out, inp).is_ok() {
        ctx.add_bytes(len);
        return Ok(());
    }
    let mut use_range = true;
    let mut copied: u64 = 0;
    loop {
        if ctx.cancel.is_cancelled() {
            return Err(FileErr::Cancelled);
        }
        if use_range {
            match rustix::fs::copy_file_range(inp, None, out, None, CHUNK) {
                Ok(0) => return Ok(()),
                Ok(n) => {
                    copied += n as u64;
                    ctx.add_bytes(n as u64);
                    continue;
                }
                // Not supported between these file systems, or by this
                // kernel: fall back for the rest. Offsets of both files
                // are still where the kernel left them.
                Err(e)
                    if copied == 0
                        && (e == Errno::XDEV
                            || e == Errno::NOSYS
                            || e == Errno::OPNOTSUPP
                            || e == Errno::INVAL) =>
                {
                    use_range = false;
                    continue;
                }
                Err(e) => return Err(FileErr::Io(e.into())),
            }
        }
        let mut buf = vec![0u8; 1 << 20];
        let mut r = inp;
        let mut w = out;
        loop {
            if ctx.cancel.is_cancelled() {
                return Err(FileErr::Cancelled);
            }
            let n = match r.read(&mut buf) {
                Ok(0) => return Ok(()),
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(FileErr::Io(e)),
            };
            w.write_all(&buf[..n])?;
            ctx.add_bytes(n as u64);
        }
    }
}

fn copy_file_once(
    src: &Path,
    dst: &Path,
    meta: &Metadata,
    replace_dir: bool,
    ctx: &mut Ctx<'_>,
) -> Result<(), FileErr> {
    let parent = dst.parent().unwrap_or(Path::new("/"));
    let name = dst.file_name().unwrap_or_default();
    let inp = File::open(src)?;
    let tmp = temp_path(parent, name);
    let out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    let mut guard = TempGuard {
        path: tmp.clone(),
        armed: true,
    };
    copy_data(&inp, &out, meta.len(), ctx)?;
    out.set_permissions(fs::Permissions::from_mode(meta.mode() & 0o7777))?;
    let (a, m) = meta_times(meta);
    out.set_times(FileTimes::new().set_accessed(a).set_modified(m))?;
    drop(out);
    if replace_dir {
        fs::remove_dir_all(dst)?;
    }
    // rename() replaces an existing file atomically: readers see either the
    // old or the complete new content.
    fs::rename(&tmp, dst)?;
    guard.armed = false;
    Ok(())
}

fn copy_symlink_once(src: &Path, dst: &Path, meta: &Metadata, replace_dir: bool) -> io::Result<()> {
    let target = fs::read_link(src)?;
    let parent = dst.parent().unwrap_or(Path::new("/"));
    let tmp = temp_path(parent, dst.file_name().unwrap_or_default());
    std::os::unix::fs::symlink(&target, &tmp)?;
    let mut guard = TempGuard {
        path: tmp.clone(),
        armed: true,
    };
    // Link times are cosmetic; some file systems refuse them.
    let _ = set_times_nofollow(&tmp, meta);
    if replace_dir {
        fs::remove_dir_all(dst)?;
    }
    fs::rename(&tmp, dst)?;
    guard.armed = false;
    Ok(())
}

/// Decision about the destination after conflict handling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    /// Nothing exists there.
    Fresh,
    /// Merge a folder into the existing folder.
    Merge,
    /// Replace what exists.
    Replace,
}

/// Handles a possible conflict at `dst`. Returns the final destination and
/// what to do with an existing file there.
pub(crate) fn resolve_target(
    src: &Path,
    meta: &Metadata,
    dst: &Path,
    ctx: &mut Ctx<'_>,
) -> Step<(PathBuf, Target)> {
    let Ok(tmeta) = fs::symlink_metadata(dst) else {
        return Ok((dst.to_path_buf(), Target::Fresh));
    };
    let parent = dst.parent().unwrap_or(Path::new("/"));
    let name = dst.file_name().unwrap_or_default();
    // The same file reached under another path (hard link, bind mount):
    // overwriting would destroy the source, so only "keep both" is safe.
    if tmeta.dev() == meta.dev() && tmeta.ino() == meta.ino() {
        return Ok((unique_name(parent, name, meta.is_dir()), Target::Fresh));
    }
    let conflict = Conflict {
        source: src.to_path_buf(),
        target: dst.to_path_buf(),
        source_is_dir: meta.is_dir(),
        target_is_dir: tmeta.is_dir(),
    };
    match ctx.resolve(&conflict)? {
        Resolution::Overwrite if meta.is_dir() && tmeta.is_dir() => {
            Ok((dst.to_path_buf(), Target::Merge))
        }
        Resolution::Overwrite => Ok((dst.to_path_buf(), Target::Replace)),
        Resolution::KeepBoth => Ok((unique_name(parent, name, meta.is_dir()), Target::Fresh)),
        Resolution::Skip | Resolution::Cancel => {
            ctx.report.skipped.push(src.to_path_buf());
            let (files, bytes) = if meta.is_dir() {
                scan(src, ctx)?
            } else {
                (1, meta.len())
            };
            ctx.skip_counts(files, bytes);
            Err(Stop::Skipped)
        }
    }
}

/// Copies `src` to `dst` (full destination path), recursively.
pub(crate) fn copy_entry(src: &Path, dst: &Path, ctx: &mut Ctx<'_>) -> Step<PathBuf> {
    ctx.check_cancel()?;
    let meta = ctx.attempt(src, "read", || fs::symlink_metadata(src))?;
    let (dst, target) = resolve_target(src, &meta, dst, ctx)?;
    copy_resolved(src, &meta, &dst, target, ctx)?;
    Ok(dst)
}

pub(crate) fn copy_resolved(
    src: &Path,
    meta: &Metadata,
    dst: &Path,
    target: Target,
    ctx: &mut Ctx<'_>,
) -> Step<()> {
    ctx.set_current(src);
    let target_is_dir =
        target != Target::Fresh && fs::symlink_metadata(dst).is_ok_and(|m| m.is_dir());
    let ft = meta.file_type();
    if ft.is_file() {
        loop {
            let before = ctx.progress.done_bytes;
            match copy_file_once(
                src,
                dst,
                meta,
                target == Target::Replace && target_is_dir,
                ctx,
            ) {
                Ok(()) => break,
                Err(FileErr::Cancelled) => {
                    ctx.report.cancelled = true;
                    return Err(Stop::Cancelled);
                }
                Err(FileErr::Io(e)) => {
                    // Undo the partial byte count before retry or skip.
                    let partial = ctx.progress.done_bytes - before;
                    ctx.progress.done_bytes = before;
                    ctx.report.done_bytes -= partial;
                    match ctx.ask_error(src, "copy", e) {
                        Ok(()) => continue,
                        Err(stop) => {
                            if stop == Stop::Skipped {
                                ctx.skip_counts(1, meta.len());
                            }
                            return Err(stop);
                        }
                    }
                }
            }
        }
        ctx.file_done();
        return Ok(());
    }
    if ft.is_symlink() {
        let replace_dir = target == Target::Replace && target_is_dir;
        ctx.attempt(src, "copy link", || {
            copy_symlink_once(src, dst, meta, replace_dir)
        })?;
        ctx.file_done();
        return Ok(());
    }
    if ft.is_dir() {
        return copy_dir(src, meta, dst, target, ctx);
    }
    // FIFOs can be recreated; devices and sockets are not file content.
    if std::os::unix::fs::FileTypeExt::is_fifo(&ft) {
        ctx.attempt(src, "copy", || {
            if target == Target::Replace {
                remove_existing(dst)?;
            }
            rustix::fs::mknodat(
                CWD,
                dst,
                FileType::Fifo,
                Mode::from_raw_mode(meta.mode() & 0o7777),
                0,
            )
            .map_err(io::Error::from)
        })?;
        ctx.file_done();
        return Ok(());
    }
    ctx.ask_error(
        src,
        "copy",
        io::Error::new(io::ErrorKind::Unsupported, "special files cannot be copied"),
    )?;
    Err(Stop::Skipped)
}

fn remove_existing(p: &Path) -> io::Result<()> {
    match fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(p),
        Ok(_) => fs::remove_file(p),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn copy_dir(
    src: &Path,
    meta: &Metadata,
    dst: &Path,
    target: Target,
    ctx: &mut Ctx<'_>,
) -> Step<()> {
    if target != Target::Merge {
        let created = ctx.attempt(src, "create folder", || {
            if target == Target::Replace {
                remove_existing(dst)?;
            }
            // Owner-only while filling it; the real mode comes at the end
            // so that read-only folders can still be filled.
            fs::DirBuilder::new().mode(0o700).create(dst)
        });
        if let Err(stop) = created {
            if stop == Stop::Skipped {
                let (f, b) = scan(src, ctx)?;
                ctx.skip_counts(f, b);
            }
            return Err(stop);
        }
    }
    ctx.file_done();
    let entries = match ctx.attempt(src, "read folder", || {
        fs::read_dir(src)?
            .map(|e| e.map(|e| e.file_name()))
            .collect::<io::Result<Vec<_>>>()
    }) {
        Ok(e) => e,
        Err(Stop::Cancelled) => return Err(Stop::Cancelled),
        Err(Stop::Skipped) => Vec::new(),
    };
    for name in entries {
        match copy_entry(&src.join(&name), &dst.join(&name), ctx) {
            Err(Stop::Cancelled) => return Err(Stop::Cancelled),
            Ok(_) | Err(Stop::Skipped) => {}
        }
    }
    if target != Target::Merge {
        // Metadata after the content, or writing the files would bump the
        // folder's modification time again.
        let _ = fs::set_permissions(dst, fs::Permissions::from_mode(meta.mode() & 0o7777));
        let _ = set_times_nofollow(dst, meta);
    }
    Ok(())
}

fn check_into_itself(src: &Path, meta: &Metadata, dest_dir: &Path, ctx: &mut Ctx<'_>) -> Step<()> {
    if meta.is_dir() && is_within(dest_dir, src) {
        ctx.ask_error(
            src,
            "copy",
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "a folder cannot be copied or moved into itself",
            ),
        )?;
        return Err(Stop::Skipped);
    }
    Ok(())
}

/// Copies files and folders into `dest_dir`.
///
/// Symlinks are copied as links, permissions and times are preserved.
/// Copying a file onto itself (same folder) keeps both automatically.
pub fn copy(
    sources: &[PathBuf],
    dest_dir: &Path,
    cancel: &CancelToken,
    handler: &mut dyn JobHandler,
) -> JobReport {
    let mut ctx = Ctx::new(cancel, handler);
    for s in sources {
        match scan(s, &mut ctx) {
            Ok((f, b)) => {
                ctx.progress.total_files += f;
                ctx.progress.total_bytes += b;
            }
            Err(_) => return ctx.finish(),
        }
    }
    ctx.start_working();
    for src in sources {
        if copy_top(src, dest_dir, &mut ctx) == Err(Stop::Cancelled) {
            break;
        }
    }
    ctx.finish()
}

fn copy_top(src: &Path, dest_dir: &Path, ctx: &mut Ctx<'_>) -> Step<()> {
    let Some(name) = src.file_name() else {
        ctx.ask_error(
            src,
            "copy",
            io::Error::new(io::ErrorKind::InvalidInput, "no file name"),
        )?;
        return Err(Stop::Skipped);
    };
    let meta = ctx.attempt(src, "read", || fs::symlink_metadata(src))?;
    check_into_itself(src, &meta, dest_dir, ctx)?;
    let dst = dest_dir.join(name);
    let dst = copy_entry(src, &dst, ctx)?;
    ctx.report.created.push(dst);
    Ok(())
}

/// Moves files and folders into `dest_dir`.
///
/// Within one file system this is a rename (instant, no data copied);
/// across file systems it copies and then deletes the source, but only the
/// parts that were copied completely.
pub fn move_to(
    sources: &[PathBuf],
    dest_dir: &Path,
    cancel: &CancelToken,
    handler: &mut dyn JobHandler,
) -> JobReport {
    let mut ctx = Ctx::new(cancel, handler);
    let dest_dev = fs::metadata(dest_dir).map(|m| m.dev()).ok();
    for s in sources {
        let same_fs = fs::symlink_metadata(s).is_ok_and(|m| Some(m.dev()) == dest_dev);
        if same_fs {
            ctx.progress.total_files += 1;
        } else {
            match scan(s, &mut ctx) {
                Ok((f, b)) => {
                    ctx.progress.total_files += f;
                    ctx.progress.total_bytes += b;
                }
                Err(_) => return ctx.finish(),
            }
        }
    }
    ctx.start_working();
    for src in sources {
        let Some(name) = src.file_name() else {
            continue;
        };
        let meta = match ctx.attempt(src, "read", || fs::symlink_metadata(src)) {
            Ok(m) => m,
            Err(Stop::Cancelled) => break,
            Err(Stop::Skipped) => continue,
        };
        let dst = dest_dir.join(name);
        if dst == *src {
            ctx.file_done();
            continue;
        }
        match check_into_itself(src, &meta, dest_dir, &mut ctx) {
            Ok(()) => {}
            Err(Stop::Cancelled) => break,
            Err(Stop::Skipped) => continue,
        }
        match move_entry(src, &meta, &dst, &mut ctx) {
            Ok(p) => ctx.report.created.push(p),
            Err(Stop::Cancelled) => break,
            Err(Stop::Skipped) => {}
        }
    }
    ctx.finish()
}

fn move_entry(src: &Path, meta: &Metadata, dst: &Path, ctx: &mut Ctx<'_>) -> Step<PathBuf> {
    ctx.check_cancel()?;
    ctx.set_current(src);
    let (dst, target) = resolve_target(src, meta, dst, ctx)?;
    if target == Target::Merge {
        let entries = ctx.attempt(src, "read folder", || {
            fs::read_dir(src)?
                .map(|e| e.map(|e| e.file_name()))
                .collect::<io::Result<Vec<_>>>()
        })?;
        ctx.progress.total_files += entries.len() as u64;
        for name in entries {
            let child = src.join(&name);
            let Ok(cmeta) = fs::symlink_metadata(&child) else {
                continue;
            };
            if move_entry(&child, &cmeta, &dst.join(&name), ctx) == Err(Stop::Cancelled) {
                return Err(Stop::Cancelled);
            }
        }
        // Only goes away if everything inside was moved.
        let _ = fs::remove_dir(src);
        ctx.file_done();
        return Ok(dst);
    }
    let renamed = ctx.attempt(src, "move", || {
        let r = if target == Target::Replace {
            let tmeta = fs::symlink_metadata(&dst)?;
            // rename() replaces files and empty folders only; a folder
            // replaced by a file (or the other way round) has to go first.
            if tmeta.is_dir() != meta.is_dir() || tmeta.is_dir() {
                remove_existing(&dst)?;
            }
            fs::rename(src, &dst)
        } else {
            rustix::fs::renameat_with(CWD, src, CWD, &dst, RenameFlags::NOREPLACE)
                .or_else(|e| {
                    if e == Errno::INVAL || e == Errno::NOSYS {
                        rustix::fs::renameat(CWD, src, CWD, &dst)
                    } else {
                        Err(e)
                    }
                })
                .map_err(io::Error::from)
        };
        match r {
            Ok(()) => Ok(true),
            Err(e) if e.raw_os_error() == Some(Errno::XDEV.raw_os_error()) => Ok(false),
            Err(e) => Err(e),
        }
    })?;
    if renamed {
        ctx.file_done();
        return Ok(dst);
    }
    // Across file systems: copy, then delete what was copied completely.
    let errors_before = ctx.report.errors.len();
    let skipped_before = ctx.report.skipped.len();
    copy_resolved(src, meta, &dst, target, ctx)?;
    if ctx.report.errors.len() == errors_before && ctx.report.skipped.len() == skipped_before {
        ctx.attempt(src, "delete", || remove_tree(src))?;
    }
    Ok(dst)
}

/// Moves one file or folder to an exact destination path (which may have a
/// different name), with the same conflict and cross-file-system handling
/// as [`move_to`]. Used for restoring from the trash.
pub fn move_as(
    src: &Path,
    dst: &Path,
    cancel: &CancelToken,
    handler: &mut dyn JobHandler,
) -> JobReport {
    let mut ctx = Ctx::new(cancel, handler);
    let meta = match ctx.attempt(src, "read", || fs::symlink_metadata(src)) {
        Ok(m) => m,
        Err(_) => return ctx.finish(),
    };
    let parent_dev = dst
        .parent()
        .and_then(|p| fs::metadata(p).ok())
        .map(|m| m.dev());
    if parent_dev == Some(meta.dev()) {
        ctx.progress.total_files = 1;
    } else {
        match scan(src, &mut ctx) {
            Ok((f, b)) => {
                ctx.progress.total_files = f;
                ctx.progress.total_bytes = b;
            }
            Err(_) => return ctx.finish(),
        }
    }
    ctx.start_working();
    if let Ok(p) = move_entry(src, &meta, dst, &mut ctx) {
        ctx.report.created.push(p);
    }
    ctx.finish()
}
