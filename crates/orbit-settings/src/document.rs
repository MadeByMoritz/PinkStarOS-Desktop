// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Loading of versioned TOML documents that never fails.
//!
//! Every settings file carries a `version` field. Older files are lifted step
//! by step through a chain of migration functions, so each change of the
//! format only needs one small, testable function. A file without `version`
//! counts as version 0.
//!
//! Errors never stop a program: a file that cannot be parsed yields the
//! defaults, a copy of it is kept next to it (`<name>.broken`) so a later save
//! does not destroy the user's text, and a [`Warning`] tells the caller what
//! happened. Sections are read one by one; an error in one leaves the others
//! untouched.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;

use crate::atomic::write_atomic;

/// One step of a migration chain: lifts a document by one version. Notes for
/// the user (for example about dropped settings) go into the vector.
pub type Migration = fn(&mut toml::Table, &mut Vec<String>);

/// Name and migration chain of one settings file.
#[derive(Debug, Clone, Copy)]
pub struct Schema {
    /// File name inside the settings directory, e.g. `desktop.toml`.
    pub file_name: &'static str,
    /// `migrations[n]` lifts version `n` to `n + 1`. The current version is
    /// the length of the chain.
    pub migrations: &'static [Migration],
}

impl Schema {
    pub fn current_version(&self) -> i64 {
        self.migrations.len() as i64
    }
}

/// What a warning is about, so a user interface can pick a fitting hint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WarningKind {
    /// The file could not be parsed at all; defaults are in effect. `backup`
    /// names the copy of the broken text, if one could be written.
    Broken { backup: Option<PathBuf> },
    /// The file exists but could not be read (permissions, I/O error).
    Unreadable,
    /// The file was written by an older or newer version.
    Version,
    /// A section or value was invalid and replaced by its default.
    Invalid,
}

/// A problem found while loading, meant to be logged or shown to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    /// File name such as `desktop.toml`.
    pub file: String,
    pub kind: WarningKind,
    pub message: String,
}

impl fmt::Display for Warning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.file, self.message)
    }
}

/// Bring `doc` to the current version of `schema` and remove the `version`
/// key. Returns the version the document had.
///
/// A `version` that is not a number counts as current (the content is most
/// likely recent, only the field was mangled). A newer version is read as far
/// as this program understands it.
pub fn migrate(doc: &mut toml::Table, schema: &Schema, notes: &mut Vec<String>) -> i64 {
    let current = schema.current_version();
    let version = match doc.remove("version") {
        None => 0,
        Some(toml::Value::Integer(v)) => v,
        Some(other) => {
            notes.push(format!(
                "'version' must be a number, got {}; treating file as version {current}",
                other.type_str()
            ));
            current
        }
    };
    if version > current {
        notes.push(format!(
            "file has version {version}, this program knows {current}; newer settings are ignored"
        ));
        return version;
    }
    let start = version.max(0);
    if start < current {
        if version == 0 {
            notes.push(format!(
                "file has no 'version'; migrated from version 0 to {current}"
            ));
        } else {
            notes.push(format!("migrated from version {version} to {current}"));
        }
    }
    for step in schema.migrations.iter().skip(start as usize) {
        step(doc, notes);
    }
    version
}

/// Remove section `name` from `doc` and deserialize it. A missing section
/// gives the defaults, an invalid one the defaults plus a note.
pub fn take_section<T>(doc: &mut toml::Table, name: &str, notes: &mut Vec<String>) -> T
where
    T: Default + DeserializeOwned,
{
    match doc.remove(name) {
        None => T::default(),
        Some(value) => match value.clone().try_into::<T>() {
            Ok(v) => v,
            Err(e) => {
                if let toml::Value::Table(fields) = value {
                    let mut valid = toml::Table::new();
                    for (key, field) in fields {
                        valid.insert(key.clone(), field);
                        if valid.clone().try_into::<T>().is_err() {
                            valid.remove(&key);
                            notes.push(format!("[{name}] ignoring invalid or unknown field {key}"));
                        }
                    }
                    if let Ok(part) = valid.try_into::<T>() {
                        return part;
                    }
                }
                notes.push(format!(
                    "[{name}] is invalid, using defaults: {}",
                    e.to_string().trim()
                ));
                T::default()
            }
        },
    }
}

/// Parse and migrate document text. `Err` carries the syntax error.
pub fn parse(text: &str, schema: &Schema) -> Result<(toml::Table, Vec<String>), String> {
    let mut doc =
        toml::from_str::<toml::Table>(text).map_err(|e| e.to_string().trim().to_owned())?;
    let mut notes = Vec::new();
    migrate(&mut doc, schema, &mut notes);
    Ok((doc, notes))
}

/// How [`load`] treats missing and broken files.
#[derive(Debug, Clone, Default)]
pub struct LoadOptions {
    /// Write this text when the file does not exist yet (a commented default
    /// file the user can edit).
    pub create_with: Option<String>,
    /// Keep a copy of a broken file as `<name>.broken`.
    pub backup_broken: bool,
}

/// State of the file on disk after [`load`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileStatus {
    Missing,
    Loaded,
    /// Unreadable or unparsable; the table is empty.
    Broken,
}

/// A loaded document: the migrated table without `version`, ready for
/// [`take_section`].
#[derive(Debug, Clone)]
pub struct Document {
    pub table: toml::Table,
    pub warnings: Vec<Warning>,
    pub status: FileStatus,
}

fn warning(path: &Path, kind: WarningKind, message: String) -> Warning {
    Warning {
        file: path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string()),
        kind,
        message,
    }
}

/// Path of the copy kept for a broken file.
pub fn backup_path(path: &Path) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(".broken");
    path.with_file_name(name)
}

fn backup(path: &Path, bytes: &[u8]) -> Option<PathBuf> {
    let target = backup_path(path);
    // A broken file is read again on every reload; one copy is enough.
    if std::fs::read(&target).is_ok_and(|old| old == bytes) {
        return Some(target);
    }
    match write_atomic(&target, bytes) {
        Ok(()) => Some(target),
        Err(e) => {
            tracing::warn!(path = %target.display(), "cannot back up broken settings: {e}");
            None
        }
    }
}

/// Read, parse and migrate the file at `path`. Never fails: problems end up
/// in [`Document::warnings`] and the table falls back to empty (defaults).
pub fn load(path: &Path, schema: &Schema, options: &LoadOptions) -> Document {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mut warnings = Vec::new();
            if let Some(text) = &options.create_with {
                if let Err(e) = write_atomic(path, text.as_bytes()) {
                    warnings.push(warning(
                        path,
                        WarningKind::Unreadable,
                        format!("cannot write default file: {e}"),
                    ));
                }
            }
            return Document {
                table: toml::Table::new(),
                warnings,
                status: FileStatus::Missing,
            };
        }
        Err(e) => {
            return Document {
                table: toml::Table::new(),
                warnings: vec![warning(
                    path,
                    WarningKind::Unreadable,
                    format!("cannot read file, using defaults: {e}"),
                )],
                status: FileStatus::Broken,
            }
        }
    };
    let parsed = std::str::from_utf8(&bytes)
        .map_err(|e| format!("not UTF-8: {e}"))
        .and_then(|text| parse(text, schema));
    match parsed {
        Ok((table, notes)) => Document {
            table,
            warnings: notes
                .into_iter()
                .map(|n| warning(path, WarningKind::Version, n))
                .collect(),
            status: FileStatus::Loaded,
        },
        Err(e) => {
            let backup = if options.backup_broken {
                backup(path, &bytes)
            } else {
                None
            };
            let saved = backup
                .as_ref()
                .map(|b| format!("; a copy is kept as {}", b.display()))
                .unwrap_or_default();
            Document {
                table: toml::Table::new(),
                warnings: vec![warning(
                    path,
                    WarningKind::Broken { backup },
                    format!("cannot parse file, using defaults{saved}: {e}"),
                )],
                status: FileStatus::Broken,
            }
        }
    }
}

/// Turn notes of section parsing into warnings for `file`.
pub fn invalid(file: &str, notes: Vec<String>) -> impl Iterator<Item = Warning> + '_ {
    notes.into_iter().map(move |message| Warning {
        file: file.to_owned(),
        kind: WarningKind::Invalid,
        message,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use serde::Deserialize;

    fn v0_to_v1(doc: &mut toml::Table, _: &mut Vec<String>) {
        if let Some(v) = doc.remove("old") {
            doc.insert("mid".into(), v);
        }
    }

    fn v1_to_v2(doc: &mut toml::Table, notes: &mut Vec<String>) {
        if let Some(v) = doc.remove("mid") {
            doc.insert("new".into(), v);
        }
        if doc.remove("dropped").is_some() {
            notes.push("'dropped' no longer exists".into());
        }
    }

    const CHAIN: Schema = Schema {
        file_name: "test.toml",
        migrations: &[v0_to_v1, v1_to_v2],
    };

    fn run(text: &str) -> (toml::Table, Vec<String>) {
        parse(text, &CHAIN).unwrap()
    }

    #[test]
    fn chain_runs_from_every_version() {
        let (doc, notes) = run("old = 1\ndropped = true");
        assert_eq!(doc.get("new").and_then(|v| v.as_integer()), Some(1));
        assert!(doc.get("version").is_none());
        assert_eq!(notes.len(), 2, "{notes:?}");

        let (doc, notes) = run("version = 1\nmid = 2");
        assert_eq!(doc.get("new").and_then(|v| v.as_integer()), Some(2));
        assert_eq!(notes, vec!["migrated from version 1 to 2".to_owned()]);

        let (doc, notes) = run("version = 2\nnew = 3\nold = 9");
        assert_eq!(doc.get("new").and_then(|v| v.as_integer()), Some(3));
        // A current file is not touched by old steps.
        assert_eq!(doc.get("old").and_then(|v| v.as_integer()), Some(9));
        assert!(notes.is_empty());
    }

    #[test]
    fn odd_versions() {
        let (doc, notes) = run("version = 7\nnew = 1");
        assert_eq!(doc.get("new").and_then(|v| v.as_integer()), Some(1));
        assert_eq!(notes.len(), 1);
        let (doc, notes) = run("version = \"x\"\nnew = 1");
        assert_eq!(doc.get("new").and_then(|v| v.as_integer()), Some(1));
        assert_eq!(notes.len(), 1);
        let (doc, _) = run("version = -3\nold = 4");
        assert_eq!(doc.get("new").and_then(|v| v.as_integer()), Some(4));
    }

    #[derive(Debug, Default, PartialEq, Deserialize)]
    #[serde(default, deny_unknown_fields)]
    struct Part {
        n: i64,
    }

    #[test]
    fn sections_fail_alone() {
        let (mut doc, _) = run("version = 2\n[a]\nn = 3\n[b]\nn = \"x\"\n");
        let mut notes = Vec::new();
        let a: Part = take_section(&mut doc, "a", &mut notes);
        let b: Part = take_section(&mut doc, "b", &mut notes);
        let c: Part = take_section(&mut doc, "c", &mut notes);
        assert_eq!((a.n, b.n, c.n), (3, 0, 0));
        assert_eq!(notes.len(), 1);
        assert!(notes[0].starts_with("[b]"));
    }

    #[test]
    fn broken_file_gives_defaults_warning_and_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.toml");
        std::fs::write(&path, "[a\nn = ").unwrap();
        let options = LoadOptions {
            create_with: None,
            backup_broken: true,
        };
        let doc = load(&path, &CHAIN, &options);
        assert_eq!(doc.status, FileStatus::Broken);
        assert!(doc.table.is_empty());
        let backup = backup_path(&path);
        assert_eq!(
            doc.warnings[0].kind,
            WarningKind::Broken {
                backup: Some(backup.clone())
            }
        );
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), "[a\nn = ");
        // The original stays in place for the user to fix.
        assert!(path.exists());
        // Loading again keeps the one copy.
        let again = load(&path, &CHAIN, &options);
        assert_eq!(again.status, FileStatus::Broken);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);

        std::fs::write(&path, [0xff, 0xfe]).unwrap();
        let doc = load(&path, &CHAIN, &LoadOptions::default());
        assert_eq!(doc.warnings[0].kind, WarningKind::Broken { backup: None });
    }

    #[test]
    fn missing_file_can_be_created() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deep/test.toml");
        let doc = load(&path, &CHAIN, &LoadOptions::default());
        assert_eq!(doc.status, FileStatus::Missing);
        assert!(!path.exists());
        let options = LoadOptions {
            create_with: Some("version = 2\n".into()),
            backup_broken: false,
        };
        let doc = load(&path, &CHAIN, &options);
        assert_eq!(doc.status, FileStatus::Missing);
        assert!(doc.warnings.is_empty());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "version = 2\n");
        let doc = load(&path, &CHAIN, &options);
        assert_eq!(doc.status, FileStatus::Loaded);
    }
}
