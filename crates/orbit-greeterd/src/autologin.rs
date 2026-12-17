// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Signing one user in without a password after the machine started.
//!
//! The name stands alone in a file of the administrator. It is not part of
//! `greeter.toml`, so switching it on does not count as an edit of a file
//! that belongs to the package.

use std::fs::OpenOptions;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// Holds the login name.
pub const PATH: &str = "/etc/pinkstaros/autologin";
/// Exists from the first automatic login until the machine is switched off.
pub const MARKER: &str = "/run/orbit-autologin";
/// Accounts below this belong to the system.
pub const FIRST_USER: u32 = 1000;

/// The name in the file, if only root can have written it.
pub fn user(path: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    let trusted = meta.is_file() && meta.uid() == 0 && meta.mode() & 0o022 == 0;
    if !trusted {
        tracing::warn!(path = %path.display(), "ignored: not a file of root alone");
        return None;
    }
    parse(&std::fs::read_to_string(path).ok()?)
}

fn parse(text: &str) -> Option<String> {
    let name = text.trim();
    let fine = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    let valid = !name.is_empty()
        && name.len() <= 64
        && !name.starts_with(['-', '.'])
        && name.chars().all(fine);
    valid.then(|| name.to_owned())
}

/// Sets the marker; returns whether it was not there yet.
pub fn first_time(marker: &Path) -> bool {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(marker)
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_name_counts() {
        assert_eq!(parse("kim\n").as_deref(), Some("kim"));
        for bad in ["", "\n", "-x", "a b", "a/b", "../x", "kim\nrobin"] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_file_others_can_write_is_ignored() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let path = dir.path().join("autologin");
        std::fs::write(&path, "kim").unwrap_or_else(|e| panic!("{e}"));
        let mode = std::fs::Permissions::from_mode(0o666);
        std::fs::set_permissions(&path, mode).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(user(&path), None);
        assert_eq!(user(&dir.path().join("missing")), None);
    }

    #[test]
    fn it_happens_once() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let marker = dir.path().join("marker");
        assert!(first_time(&marker));
        assert!(!first_time(&marker));
    }
}
