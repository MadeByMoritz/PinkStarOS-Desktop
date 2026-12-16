// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Commands typed into the search of the start menu.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

fn executable(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// The words of `text` if it starts with a program that exists, either by
/// its path or in the directories of the `PATH` value `path`.
pub fn command(text: &str, path: &str) -> Option<Vec<String>> {
    let words = pinkstar_ipc::split_words(text.trim()).ok()?;
    let program = words.first().filter(|p| !p.is_empty())?;
    let found = if program.contains('/') {
        executable(Path::new(program))
    } else {
        std::env::split_paths(path).any(|dir| executable(&dir.join(program)))
    };
    found.then_some(words)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn only_programs_that_exist_are_commands() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("hallo");
        std::fs::write(&exe, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(dir.path().join("daten"), "x").unwrap();
        let path = dir.path().to_string_lossy();
        assert_eq!(
            command(" hallo -e 'a b' ", &path),
            Some(vec!["hallo".into(), "-e".into(), "a b".into()])
        );
        assert!(command(&format!("{} x", exe.display()), "").is_some());
        assert_eq!(command("daten", &path), None);
        assert_eq!(command("fehlt", &path), None);
        assert_eq!(command("  ", &path), None);
        assert_eq!(command("hallo 'offen", &path), None);
    }
}
