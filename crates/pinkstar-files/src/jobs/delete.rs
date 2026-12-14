// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Permanent deletion.

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::{scan, Ctx, JobHandler, JobReport, Step, Stop};
use crate::cancel::CancelToken;

/// Removes a file or a whole tree without following symlinks and without
/// progress. Read-only folders owned by the user (as left behind by some
/// build tools) are made writable on the way.
pub(crate) fn remove_tree(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() {
        return fs::remove_file(path);
    }
    make_writable(path, &meta);
    for ent in fs::read_dir(path)? {
        remove_tree(&ent?.path())?;
    }
    fs::remove_dir(path)
}

fn make_writable(dir: &Path, meta: &fs::Metadata) {
    let mode = meta.permissions().mode();
    if mode & 0o700 != 0o700 {
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(mode | 0o700));
    }
}

fn delete_entry(path: &Path, ctx: &mut Ctx<'_>) -> Step<()> {
    ctx.check_cancel()?;
    let meta = ctx.attempt(path, "delete", || fs::symlink_metadata(path))?;
    ctx.set_current(path);
    if meta.is_dir() {
        make_writable(path, &meta);
        let children = ctx.attempt(path, "read folder", || {
            fs::read_dir(path)?
                .map(|e| e.map(|e| e.path()))
                .collect::<io::Result<Vec<PathBuf>>>()
        })?;
        for c in children {
            if delete_entry(&c, ctx) == Err(Stop::Cancelled) {
                return Err(Stop::Cancelled);
            }
        }
        ctx.attempt(path, "delete", || fs::remove_dir(path))?;
    } else {
        ctx.attempt(path, "delete", || fs::remove_file(path))?;
        ctx.add_bytes(meta.len());
    }
    ctx.file_done();
    Ok(())
}

/// Deletes files and folders permanently, recursively, without following
/// symlinks.
pub fn delete(paths: &[PathBuf], cancel: &CancelToken, handler: &mut dyn JobHandler) -> JobReport {
    let mut ctx = Ctx::new(cancel, handler);
    for p in paths {
        match scan(p, &mut ctx) {
            Ok((f, b)) => {
                ctx.progress.total_files += f;
                ctx.progress.total_bytes += b;
            }
            Err(_) => return ctx.finish(),
        }
    }
    ctx.start_working();
    for p in paths {
        if delete_entry(p, &mut ctx) == Err(Stop::Cancelled) {
            break;
        }
    }
    ctx.finish()
}
