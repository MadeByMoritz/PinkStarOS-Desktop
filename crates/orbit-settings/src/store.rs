// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The settings directory and typed access to its files.

use std::io;
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};

use orbit_xdg::BaseDirs;
use rustix::event::{poll, PollFd, PollFlags};

use crate::atomic::write_atomic;
use crate::document::{invalid, load, FileStatus, LoadOptions, Schema, Warning};
use crate::sections::{BackgroundSettings, DesktopSettings, InputSettings, SettingsFile};
use crate::watch::Watcher;

/// Settings of one file together with what went wrong while reading it.
#[derive(Debug, Clone)]
pub struct Loaded<F> {
    pub value: F,
    /// Problems to log; [`crate::WarningKind::Broken`] deserves a visible hint.
    pub warnings: Vec<Warning>,
    pub status: FileStatus,
}

/// `$XDG_CONFIG_HOME/pinkstaros`, the home of all settings files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    /// Schemas of all files this crate knows, for watching.
    pub const SCHEMAS: [Schema; 3] = [
        DesktopSettings::SCHEMA,
        InputSettings::SCHEMA,
        BackgroundSettings::SCHEMA,
    ];

    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn from_base(base: &BaseDirs) -> Self {
        Self::new(base.config_home.join("pinkstaros"))
    }

    /// The store of the current user, from the process environment.
    pub fn from_env() -> Self {
        Self::from_base(&BaseDirs::from_process())
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn path<F: SettingsFile>(&self) -> PathBuf {
        self.dir.join(F::SCHEMA.file_name)
    }

    /// Read a settings file. Never fails; see [`Loaded::warnings`].
    pub fn load<F: SettingsFile>(&self) -> Loaded<F> {
        let options = LoadOptions {
            create_with: None,
            backup_broken: true,
        };
        let mut doc = load(&self.path::<F>(), &F::SCHEMA, &options);
        let mut notes = Vec::new();
        let value = F::from_table(&mut doc.table, &mut notes);
        doc.warnings.extend(invalid(F::SCHEMA.file_name, notes));
        Loaded {
            value,
            warnings: doc.warnings,
            status: doc.status,
        }
    }

    /// Write a settings file atomically, with comments.
    pub fn save<F: SettingsFile>(&self, value: &F) -> io::Result<()> {
        let text = value
            .to_text()
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        write_atomic(&self.path::<F>(), text.as_bytes())
    }

    /// Load, change and save a file in one go. Returns the saved value.
    pub fn update<F: SettingsFile>(&self, change: impl FnOnce(&mut F)) -> io::Result<F> {
        let mut value = self.load::<F>().value;
        change(&mut value);
        self.save(&value)?;
        Ok(value)
    }

    /// Watch all settings files of this store.
    pub fn watch(&self) -> io::Result<Watcher> {
        Watcher::new(&self.dir, &Self::SCHEMAS)
    }

    /// Calls `changed` after every change, on a thread of its own, until it
    /// returns false. For programs without an event loop.
    pub fn follow(&self, changed: impl Fn() -> bool + Send + 'static) -> io::Result<()> {
        let mut watcher = self.watch()?;
        std::thread::Builder::new()
            .name("settings".into())
            .spawn(move || loop {
                let fd = watcher.as_fd();
                let mut fds = [PollFd::new(&fd, PollFlags::IN)];
                match poll(&mut fds, None) {
                    Ok(_) | Err(rustix::io::Errno::INTR) => {}
                    Err(e) => {
                        tracing::warn!(error = %e, "settings are not watched");
                        return;
                    }
                }
                if !watcher.dispatch().is_empty() && !changed() {
                    return;
                }
            })
            .map(drop)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::document::WarningKind;

    #[test]
    fn save_load_update() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("pinkstaros"));
        let loaded = store.load::<DesktopSettings>();
        assert_eq!(loaded.status, FileStatus::Missing);
        assert_eq!(loaded.value, DesktopSettings::default());
        assert!(loaded.warnings.is_empty());

        let saved = store
            .update::<DesktopSettings>(|d| d.panel.clock_seconds = true)
            .unwrap();
        assert!(saved.panel.clock_seconds);
        let loaded = store.load::<DesktopSettings>();
        assert_eq!(loaded.status, FileStatus::Loaded);
        assert_eq!(loaded.value, saved);
    }

    #[test]
    fn broken_file_is_reported_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        std::fs::write(store.path::<InputSettings>(), "[keyboard\n").unwrap();
        let loaded = store.load::<InputSettings>();
        assert_eq!(
            loaded.value,
            InputSettings::from_table(&mut toml::Table::new(), &mut Vec::new())
        );
        assert!(matches!(
            loaded.warnings[0].kind,
            WarningKind::Broken { backup: Some(_) }
        ));
        // A save replaces the broken file, the copy keeps the user's text.
        store.save(&loaded.value).unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.path().join("input.toml.broken")).unwrap(),
            "[keyboard\n"
        );
        assert_eq!(store.load::<InputSettings>().status, FileStatus::Loaded);
    }

    #[test]
    fn invalid_sections_become_warnings() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        std::fs::write(
            store.path::<DesktopSettings>(),
            "version = 2\n[panel]\nheight = \"tall\"\n",
        )
        .unwrap();
        let loaded = store.load::<DesktopSettings>();
        assert_eq!(loaded.warnings.len(), 1);
        assert_eq!(loaded.warnings[0].kind, WarningKind::Invalid);
        assert_eq!(loaded.warnings[0].file, "desktop.toml");
    }
}
