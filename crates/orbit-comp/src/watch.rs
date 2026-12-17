// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Live reload of `compositor.toml` via inotify on its directory.
//!
//! The directory is watched instead of the file because editors usually
//! replace files by renaming a new one over them.

use std::ffi::OsStr;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{Interest, LoopHandle, Mode, PostAction};
use tracing::{debug, info, warn};

use crate::state::Comp;

pub fn watch_config(lh: &LoopHandle<'static, Comp>, file: &Path) {
    let (Some(dir), Some(name)) = (file.parent(), file.file_name()) else {
        return;
    };
    if let Err(e) = std::fs::create_dir_all(dir) {
        warn!("cannot create {}: {e}", dir.display());
        return;
    }
    let fd: OwnedFd = match inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK) {
        Ok(fd) => fd,
        Err(e) => {
            warn!("config live reload disabled: {e}");
            return;
        }
    };
    let flags =
        WatchFlags::CLOSE_WRITE | WatchFlags::MOVED_TO | WatchFlags::CREATE | WatchFlags::DELETE;
    if let Err(e) = inotify::add_watch(&fd, dir, flags) {
        warn!("config live reload disabled: {e}");
        return;
    }
    let name = name.to_owned();
    let inserted = lh.insert_source(
        Generic::new(fd, Interest::READ, Mode::Level),
        move |_, fd, comp| {
            let mut buf = [std::mem::MaybeUninit::<u8>::uninit(); 4096];
            let mut relevant = false;
            let mut reader = inotify::Reader::new(&*fd, &mut buf);
            loop {
                match reader.next() {
                    Ok(event) => {
                        let matches = event
                            .file_name()
                            .is_some_and(|n| OsStr::from_bytes(n.to_bytes()) == name.as_os_str());
                        relevant |= matches;
                    }
                    Err(rustix::io::Errno::AGAIN) => break,
                    Err(rustix::io::Errno::INTR) => continue,
                    Err(e) => {
                        debug!("inotify read: {e}");
                        break;
                    }
                }
            }
            if relevant {
                info!("compositor.toml changed");
                comp.reload_config();
            }
            Ok(PostAction::Continue)
        },
    );
    if let Err(e) = inserted {
        warn!("config live reload disabled: {e}");
    }
}
