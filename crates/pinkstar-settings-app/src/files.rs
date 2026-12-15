// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Where settings are read from and written to: the real configuration
//! directory, or memory for `--demo`.

use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

use pinkstar_i18n::tr;
use pinkstar_settings::atomic::write_atomic;
use pinkstar_settings::{SettingsFile, Store};

/// Files outside the typed settings that the application edits as text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextFile {
    /// Outputs, key bindings and the input mirror of the compositor.
    Compositor,
    /// Per-application notification switches.
    NotifyApps,
}

impl TextFile {
    pub fn file_name(self) -> &'static str {
        match self {
            TextFile::Compositor => "compositor.toml",
            TextFile::NotifyApps => "notifications-apps.toml",
        }
    }
}

enum Inner {
    Disk(Store),
    Memory {
        values: RefCell<HashMap<&'static str, Box<dyn Any>>>,
        texts: RefCell<HashMap<TextFile, String>>,
    },
}

pub struct Files {
    inner: Inner,
}

impl Files {
    pub fn disk(store: Store) -> Self {
        Self {
            inner: Inner::Disk(store),
        }
    }

    /// Writes stay in this process; reads start from the defaults.
    pub fn memory() -> Self {
        Self {
            inner: Inner::Memory {
                values: RefCell::new(HashMap::new()),
                texts: RefCell::new(HashMap::new()),
            },
        }
    }

    pub fn is_memory(&self) -> bool {
        matches!(self.inner, Inner::Memory { .. })
    }

    /// The current settings; broken files give defaults, the warnings go to
    /// the log because the files are hand editable.
    pub fn load<F: SettingsFile + 'static>(&self) -> F {
        match &self.inner {
            Inner::Disk(store) => {
                let loaded = store.load::<F>();
                for w in &loaded.warnings {
                    tracing::warn!("{}: {}", F::SCHEMA.file_name, w.message);
                }
                loaded.value
            }
            Inner::Memory { values, .. } => values
                .borrow()
                .get(F::SCHEMA.file_name)
                .and_then(|v| v.downcast_ref::<F>())
                .cloned()
                .unwrap_or_default(),
        }
    }

    pub fn save<F: SettingsFile + 'static>(&self, value: &F) -> Result<(), String> {
        match &self.inner {
            Inner::Disk(store) => store
                .save(value)
                .map_err(|e| tr!("{datei}: {fehler}", datei = F::SCHEMA.file_name, fehler = e)),
            Inner::Memory { values, .. } => {
                values
                    .borrow_mut()
                    .insert(F::SCHEMA.file_name, Box::new(value.clone()));
                Ok(())
            }
        }
    }

    /// Load, change and save in one go; returns the saved value.
    pub fn update<F: SettingsFile + 'static>(
        &self,
        change: impl FnOnce(&mut F),
    ) -> Result<F, String> {
        let mut value = self.load::<F>();
        change(&mut value);
        self.save(&value)?;
        Ok(value)
    }

    fn text_path(&self, file: TextFile) -> Option<PathBuf> {
        match &self.inner {
            Inner::Disk(store) => Some(store.dir().join(file.file_name())),
            Inner::Memory { .. } => None,
        }
    }

    /// The text of `file`; empty when it does not exist yet.
    pub fn text(&self, file: TextFile) -> String {
        match &self.inner {
            Inner::Disk(_) => self
                .text_path(file)
                .and_then(|p| std::fs::read_to_string(p).ok())
                .unwrap_or_default(),
            Inner::Memory { texts, .. } => texts.borrow().get(&file).cloned().unwrap_or_default(),
        }
    }

    pub fn write_text(&self, file: TextFile, text: &str) -> Result<(), String> {
        match &self.inner {
            Inner::Disk(_) => {
                let path = self.text_path(file).ok_or_else(|| {
                    tr!("{datei} hat keinen Speicherort.", datei = file.file_name())
                })?;
                write_atomic(&path, text.as_bytes())
                    .map_err(|e| tr!("{datei}: {fehler}", datei = file.file_name(), fehler = e))
            }
            Inner::Memory { texts, .. } => {
                texts.borrow_mut().insert(file, text.to_owned());
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinkstar_settings::DesktopSettings;

    #[test]
    fn memory_keeps_values_and_texts() {
        let files = Files::memory();
        assert!(files.is_memory());
        assert_eq!(files.load::<DesktopSettings>(), DesktopSettings::default());
        let saved = files
            .update::<DesktopSettings>(|d| d.panel.clock_seconds = true)
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(saved.panel.clock_seconds);
        assert!(files.load::<DesktopSettings>().panel.clock_seconds);
        assert_eq!(files.text(TextFile::Compositor), "");
        files
            .write_text(TextFile::Compositor, "[keys]\n")
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(files.text(TextFile::Compositor), "[keys]\n");
    }

    #[test]
    fn disk_round_trips_through_the_store() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let files = Files::disk(Store::new(dir.path()));
        files
            .update::<DesktopSettings>(|d| d.notifications.timeout_seconds = 9)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            files
                .load::<DesktopSettings>()
                .notifications
                .timeout_seconds,
            9
        );
        files
            .write_text(TextFile::NotifyApps, "x = 1\n")
            .unwrap_or_else(|e| panic!("{e}"));
        let on_disk = std::fs::read_to_string(dir.path().join("notifications-apps.toml"))
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(on_disk, "x = 1\n");
        assert_eq!(files.text(TextFile::NotifyApps), "x = 1\n");
    }
}
