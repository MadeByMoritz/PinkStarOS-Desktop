// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The name of a received file. The other device chooses it, so it must
//! neither leave the folder nor hide or replace anything.

use std::path::{Path, PathBuf};

use orbit_i18n::tr;

/// File systems end at 255 bytes; this leaves room for a number.
const LONGEST: usize = 200;

/// A harmless name made of the one that was offered.
pub fn safe(offered: &str) -> String {
    let last = offered.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = last.chars().filter(|c| !c.is_control()).collect();
    let clean = clean.trim().trim_start_matches('.').trim();
    if clean.is_empty() {
        return tr("Datei").to_owned();
    }
    if clean.len() <= LONGEST {
        return clean.to_owned();
    }
    // The ending says what it is, so the cut is in front of it.
    let (stem, ending) = split(clean);
    let room = LONGEST.saturating_sub(ending.len());
    let mut cut = room.min(stem.len());
    while !stem.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}{ending}", &stem[..cut])
}

/// Name and ending with its dot; endings are short.
fn split(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 && name.len() - i <= 12 => name.split_at(i),
        _ => (name, ""),
    }
}

/// A path in `folder` where nothing is yet.
pub fn free(folder: &Path, name: &str) -> PathBuf {
    let (stem, ending) = split(name);
    let taken = |p: &PathBuf| p.symlink_metadata().is_ok();
    let first = folder.join(name);
    if !taken(&first) {
        return first;
    }
    (2u32..)
        .map(|n| folder.join(format!("{stem} ({n}){ending}")))
        .find(|p| !taken(p))
        .unwrap_or(first)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_in_the_folder() {
        assert_eq!(safe("foto.jpg"), "foto.jpg");
        assert_eq!(safe("../../.ssh/authorized_keys"), "authorized_keys");
        assert_eq!(safe("C:\\Bilder\\a b.png"), "a b.png");
        assert_eq!(safe(".bashrc"), "bashrc");
        assert_eq!(safe("a\n\u{1b}b.txt"), "ab.txt");
        for empty in ["", "..", "/", "a/", " . "] {
            assert_eq!(safe(empty), "Datei", "{empty:?}");
        }
        let long = safe(&format!("{}.jpeg", "ü".repeat(300)));
        assert!(long.len() <= LONGEST && long.ends_with("ü.jpeg"));
    }

    #[test]
    fn nothing_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let at = |n: &str| dir.path().join(n);
        assert_eq!(free(dir.path(), "a.tar"), at("a.tar"));
        std::fs::write(at("a.tar"), "x").unwrap();
        assert_eq!(free(dir.path(), "a.tar"), at("a (2).tar"));
        // A link that leads nowhere is something, too.
        std::os::unix::fs::symlink("/nowhere", at("a (2).tar")).unwrap();
        assert_eq!(free(dir.path(), "a.tar"), at("a (3).tar"));
    }
}
