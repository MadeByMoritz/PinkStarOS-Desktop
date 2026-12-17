// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Live reload of settings files.
//!
//! [`Watcher`] combines an inotify watch on the settings directory and a
//! debounce timer behind one epoll file descriptor. An event loop (calloop
//! with a `Generic` source, or plain `poll`) waits for that descriptor to
//! become readable and then calls [`Watcher::dispatch`].
//!
//! The directory is watched instead of the files because editors and
//! [`crate::atomic::write_atomic`] replace files by renaming a new one over
//! them, which ends a watch on the old inode. Saving often produces a burst
//! of events (create, write, rename); changes are reported once the burst
//! has been quiet for [`DEBOUNCE`]. Only sections whose content really
//! changed are reported, so a save that changes nothing stays silent.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rustix::event::epoll;
use rustix::fs::inotify::{self, WatchFlags};
use rustix::time::{
    timerfd_create, timerfd_settime, Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags,
    Timespec,
};

use crate::document::{parse, Schema};

/// Quiet time after the last file event before changes are reported.
pub const DEBOUNCE: Duration = Duration::from_millis(120);

/// A settings file changed on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// File name such as `background.toml`.
    pub file: String,
    /// Top level sections whose content changed, added or vanished, sorted.
    /// Keys outside of sections appear under their own name.
    pub sections: Vec<String>,
}

struct Watched {
    schema: Schema,
    /// Migrated content as last seen, for the section comparison.
    last: toml::Table,
}

/// Watches settings files in one directory. See the module documentation.
pub struct Watcher {
    dir: PathBuf,
    epoll: OwnedFd,
    inotify: OwnedFd,
    timer: OwnedFd,
    files: Vec<Watched>,
    dirty: BTreeSet<usize>,
}

const INOTIFY_TOKEN: u64 = 1;
const TIMER_TOKEN: u64 = 2;

fn read_table(path: &Path, schema: &Schema) -> toml::Table {
    // A missing or broken file means defaults, which an empty table stands for.
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| parse(&text, schema).ok())
        .map(|(table, _)| table)
        .unwrap_or_default()
}

/// Names of the top level keys that differ between two documents.
pub fn changed_sections(old: &toml::Table, new: &toml::Table) -> Vec<String> {
    let keys: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    keys.into_iter()
        .filter(|k| old.get(*k) != new.get(*k))
        .cloned()
        .collect()
}

impl Watcher {
    /// Watch the files of `schemas` in `dir`, which is created if missing.
    pub fn new(dir: &Path, schemas: &[Schema]) -> io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let inotify =
            inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK)?;
        inotify::add_watch(
            &inotify,
            dir,
            WatchFlags::CLOSE_WRITE
                | WatchFlags::MOVED_TO
                | WatchFlags::MOVED_FROM
                | WatchFlags::CREATE
                | WatchFlags::DELETE,
        )?;
        let timer = timerfd_create(
            TimerfdClockId::Monotonic,
            TimerfdFlags::CLOEXEC | TimerfdFlags::NONBLOCK,
        )?;
        let epoll = epoll::create(epoll::CreateFlags::CLOEXEC)?;
        epoll::add(
            &epoll,
            &inotify,
            epoll::EventData::new_u64(INOTIFY_TOKEN),
            epoll::EventFlags::IN,
        )?;
        epoll::add(
            &epoll,
            &timer,
            epoll::EventData::new_u64(TIMER_TOKEN),
            epoll::EventFlags::IN,
        )?;
        let files = schemas
            .iter()
            .map(|schema| Watched {
                schema: *schema,
                last: read_table(&dir.join(schema.file_name), schema),
            })
            .collect();
        Ok(Self {
            dir: dir.to_path_buf(),
            epoll,
            inotify,
            timer,
            files,
            dirty: BTreeSet::new(),
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn arm(&self, after: Duration) -> io::Result<()> {
        let value = Itimerspec {
            it_interval: Timespec {
                tv_sec: 0,
                tv_nsec: 0,
            },
            it_value: Timespec {
                tv_sec: after.as_secs() as _,
                tv_nsec: after.subsec_nanos() as _,
            },
        };
        timerfd_settime(&self.timer, TimerfdTimerFlags::empty(), &value)?;
        Ok(())
    }

    /// Mark files dirty from pending inotify events; returns whether any
    /// watched file was touched.
    fn read_events(&mut self) -> bool {
        let mut buf = [std::mem::MaybeUninit::<u8>::uninit(); 4096];
        let mut touched = false;
        let mut reader = inotify::Reader::new(&self.inotify, &mut buf);
        loop {
            match reader.next() {
                Ok(event) => {
                    let Some(name) = event.file_name() else {
                        continue;
                    };
                    let name = OsStr::from_bytes(name.to_bytes());
                    if let Some(i) = self
                        .files
                        .iter()
                        .position(|f| OsStr::new(f.schema.file_name) == name)
                    {
                        self.dirty.insert(i);
                        touched = true;
                    }
                }
                Err(rustix::io::Errno::INTR) => continue,
                Err(rustix::io::Errno::AGAIN) => break,
                Err(e) => {
                    tracing::debug!("settings watch: {e}");
                    break;
                }
            }
        }
        touched
    }

    fn timer_expired(&self) -> bool {
        let mut buf = [0u8; 8];
        matches!(rustix::io::read(&self.timer, &mut buf), Ok(8))
    }

    /// Handle readiness of [`Watcher::as_fd`]. Returns the changes whose
    /// debounce time is over; often empty while a burst is still going on.
    /// Never blocks.
    pub fn dispatch(&mut self) -> Vec<Change> {
        let expired = self.timer_expired();
        if self.read_events() {
            // Wait until the burst is over; every new event restarts the wait.
            if let Err(e) = self.arm(DEBOUNCE) {
                tracing::warn!("settings watch timer: {e}");
                return self.flush();
            }
            return Vec::new();
        }
        if expired {
            return self.flush();
        }
        Vec::new()
    }

    /// Report all pending changes now, without waiting for the debounce.
    pub fn flush(&mut self) -> Vec<Change> {
        let dirty = std::mem::take(&mut self.dirty);
        let mut changes = Vec::new();
        for i in dirty {
            let Some(file) = self.files.get_mut(i) else {
                continue;
            };
            let new = read_table(&self.dir.join(file.schema.file_name), &file.schema);
            let sections = changed_sections(&file.last, &new);
            file.last = new;
            if !sections.is_empty() {
                changes.push(Change {
                    file: file.schema.file_name.to_owned(),
                    sections,
                });
            }
        }
        changes
    }
}

impl AsFd for Watcher {
    /// Readable whenever [`Watcher::dispatch`] has work. Event loops that
    /// need an owned descriptor can duplicate it with `try_clone_to_owned`.
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.epoll.as_fd()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::atomic::write_atomic;
    use crate::sections::{BackgroundSettings, DesktopSettings, SettingsFile};
    use crate::store::Store;
    use rustix::event::{poll, PollFd, PollFlags};
    use std::time::Instant;

    /// Run the watcher like an event loop would until changes arrive or
    /// the time is up.
    fn wait(watcher: &mut Watcher, limit: Duration) -> Vec<Change> {
        let end = Instant::now() + limit;
        let mut all = Vec::new();
        while Instant::now() < end {
            let mut fds = [PollFd::new(watcher, PollFlags::IN)];
            let timeout = Timespec {
                tv_sec: 0,
                tv_nsec: 20_000_000,
            };
            let _ = poll(&mut fds, Some(&timeout));
            let changes = watcher.dispatch();
            if !changes.is_empty() {
                all.extend(changes);
                break;
            }
        }
        all
    }

    #[test]
    fn reports_changed_sections_once_after_a_burst() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let mut watcher = store.watch().unwrap();

        let mut d = DesktopSettings::default();
        d.panel.clock_seconds = true;
        // Several saves in a row are one change.
        for _ in 0..3 {
            store.save(&d).unwrap();
        }
        let changes = wait(&mut watcher, Duration::from_secs(3));
        assert_eq!(
            changes,
            vec![Change {
                file: "desktop.toml".into(),
                sections: vec![
                    "accessibility".into(),
                    "appearance".into(),
                    "bluetooth".into(),
                    "clipboard".into(),
                    "default-apps".into(),
                    "desktops".into(),
                    "display".into(),
                    "drives".into(),
                    "idle".into(),
                    "locale".into(),
                    "night".into(),
                    "notifications".into(),
                    "panel".into(),
                    "proxy".into(),
                    "search".into(),
                    "sounds".into(),
                    "time".into()
                ],
            }]
        );

        // Only the section that differs is reported.
        d.idle.lock_after_minutes = 1;
        store.save(&d).unwrap();
        let changes = wait(&mut watcher, Duration::from_secs(3));
        assert_eq!(changes[0].sections, vec!["idle".to_owned()]);
        d.display.auto_rotate = true;
        store.save(&d).unwrap();
        let changes = wait(&mut watcher, Duration::from_secs(3));
        assert_eq!(changes[0].sections, vec!["display".to_owned()]);

        // Saving the same content again is silent.
        store.save(&d).unwrap();
        assert!(wait(&mut watcher, Duration::from_millis(400)).is_empty());

        // Other files in the directory are ignored.
        std::fs::write(dir.path().join("notes.txt"), "x").unwrap();
        assert!(wait(&mut watcher, Duration::from_millis(400)).is_empty());

        // Removing a file means defaults for all its sections.
        std::fs::remove_file(store.path::<DesktopSettings>()).unwrap();
        let changes = wait(&mut watcher, Duration::from_secs(3));
        assert_eq!(changes[0].sections.len(), 17);
    }

    #[test]
    fn hand_edits_and_other_files() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        store.save(&BackgroundSettings::default()).unwrap();
        let mut watcher = store.watch().unwrap();
        let path = store.path::<BackgroundSettings>();
        let text = std::fs::read_to_string(&path).unwrap();
        // A comment edit changes nothing.
        write_atomic(&path, format!("# mine\n{text}").as_bytes()).unwrap();
        assert!(wait(&mut watcher, Duration::from_millis(400)).is_empty());
        // In-place write as by a simple editor.
        std::fs::write(&path, text.replace("fit = \"cover\"", "fit = \"tile\"")).unwrap();
        let changes = wait(&mut watcher, Duration::from_secs(3));
        assert_eq!(
            changes,
            vec![Change {
                file: BackgroundSettings::SCHEMA.file_name.into(),
                sections: vec!["background".into()]
            }]
        );
    }

    #[test]
    fn section_diff() {
        let a: toml::Table = toml::from_str("x = 1\n[a]\nk = 1\n[b]\nk = 2\n").unwrap();
        let b: toml::Table = toml::from_str("[a]\nk = 1\n[b]\nk = 3\n[c]\n").unwrap();
        assert_eq!(changed_sections(&a, &b), vec!["b", "c", "x"]);
        assert!(changed_sections(&a, &a).is_empty());
    }
}
