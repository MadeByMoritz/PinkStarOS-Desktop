// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Rules for naming files: what a rename preselects and which names the
//! file system takes.

use std::ops::Range;

/// Extensions of two parts that belong together; renaming `a.tar.gz`
/// should not leave `.tar` in the selection.
const DOUBLE: [&str; 6] = [
    ".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst", ".tar.lz", ".tar.Z",
];

/// Longest name most Linux file systems accept, in bytes.
pub const NAME_MAX: usize = 255;

/// Byte range a rename selects at first: the name without its extension,
/// so typing replaces only that. Folders and dot files without a further
/// dot are selected whole.
pub fn stem_range(name: &str, is_dir: bool) -> Range<usize> {
    if is_dir {
        return 0..name.len();
    }
    let lower = name.to_ascii_lowercase();
    for ext in DOUBLE {
        let ext_lower = ext.to_ascii_lowercase();
        if lower.len() > ext.len() && lower.ends_with(&ext_lower) {
            return 0..name.len() - ext.len();
        }
    }
    // A leading dot marks a hidden file, not an extension.
    match name.rfind('.') {
        Some(dot) if dot > 0 && dot + 1 < name.len() => 0..dot,
        _ => 0..name.len(),
    }
}

/// Why a name cannot be used, in words for the user.
pub fn invalid_reason(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        Some("Der Name darf nicht leer sein.")
    } else if name.contains('/') {
        Some("Der Name darf keinen Schrägstrich „/“ enthalten.")
    } else if name.contains('\0') {
        Some("Der Name darf kein Nullzeichen enthalten.")
    } else if name == "." || name == ".." {
        Some("„.“ und „..“ sind keine erlaubten Namen.")
    } else if name.len() > NAME_MAX {
        Some("Der Name ist zu lang.")
    } else {
        None
    }
}

/// A short hint for names that work but surprise: a leading dot hides the
/// file, spaces at the ends are hard to see.
pub fn warning(name: &str, was_hidden: bool) -> Option<&'static str> {
    if name.starts_with('.') && !was_hidden {
        Some("Namen mit Punkt am Anfang sind versteckt.")
    } else if name.trim() != name {
        Some("Der Name beginnt oder endet mit Leerzeichen.")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stem(name: &str) -> &str {
        &name[stem_range(name, false)]
    }

    #[test]
    fn selects_the_stem() {
        assert_eq!(stem("Brief an Oma.odt"), "Brief an Oma");
        assert_eq!(stem("sicherung.tar.gz"), "sicherung");
        assert_eq!(stem("SICHERUNG.TAR.XZ"), "SICHERUNG");
        assert_eq!(stem("v1.2.3.txt"), "v1.2.3");
        assert_eq!(stem(".bashrc"), ".bashrc");
        assert_eq!(stem(".config.bak"), ".config");
        assert_eq!(stem("Makefile"), "Makefile");
        assert_eq!(stem("ende."), "ende.");
        assert_eq!(stem(".tar.gz"), ".tar");
        assert_eq!(stem("Äpfel.jpg"), "Äpfel");
        assert_eq!(stem_range("Ordner.alt", true), 0..10);
    }

    #[test]
    fn rejects_impossible_names() {
        assert!(invalid_reason("").is_some());
        assert!(invalid_reason("a/b").is_some());
        assert!(invalid_reason(".").is_some());
        assert!(invalid_reason("..").is_some());
        assert!(invalid_reason("a\0b").is_some());
        assert!(invalid_reason(&"ä".repeat(128)).is_some());
        assert!(invalid_reason("...").is_none());
        assert!(invalid_reason("Neuer Ordner (2)").is_none());
    }

    #[test]
    fn warns_about_surprises() {
        assert!(warning(".geheim", false).is_some());
        assert!(warning(".geheim", true).is_none());
        assert!(warning(" a ", false).is_some());
        assert!(warning("a", false).is_none());
    }
}
