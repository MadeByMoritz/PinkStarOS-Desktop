// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Programs that start with the session, after the XDG Autostart
//! specification: `$XDG_CONFIG_HOME/autostart` first, then each
//! `$XDG_CONFIG_DIRS/autostart`; a file name found earlier hides later ones.
//! Switching one off writes `Hidden=true` into a file of the user, so the
//! files of the system stay as they are.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use crate::keyfile::KeyFile;
use crate::{BaseDirs, DesktopEntry, Env, Locale};

const GROUP: &str = "Desktop Entry";

/// One program of the autostart directories.
#[derive(Debug, Clone)]
pub struct AutostartEntry {
    /// File name, which identifies the entry over all directories.
    pub file: String,
    /// What starts; for an entry switched off by a bare file of the user,
    /// the entry of the system below it.
    pub entry: DesktopEntry,
    /// Whether it starts.
    pub enabled: bool,
    /// The user added it; nothing of the system lies below it.
    pub own: bool,
}

/// All entries for this desktop that could start, sorted by file name.
pub fn list(base: &BaseDirs, env: &Env, locale: Option<&Locale>) -> Vec<AutostartEntry> {
    let mut files: BTreeMap<String, Vec<(usize, PathBuf)>> = BTreeMap::new();
    for (level, dir) in directories(base).enumerate() {
        let Ok(read) = std::fs::read_dir(dir) else {
            continue;
        };
        for path in read.filter_map(Result::ok).map(|e| e.path()) {
            if path.extension().is_some_and(|x| x == "desktop") {
                if let Some(name) = path.file_name() {
                    files
                        .entry(name.to_string_lossy().into_owned())
                        .or_default()
                        .push((level, path));
                }
            }
        }
    }
    files
        .into_iter()
        .filter_map(|(file, paths)| {
            let own = paths.iter().all(|(level, _)| *level == 0);
            let enabled = paths.first().is_some_and(|(_, p)| !hidden(p));
            let entry = paths
                .iter()
                .filter_map(|(_, p)| DesktopEntry::load(p, locale).ok())
                .find(|e| e.exec.is_some())?;
            (entry.shown_in(&env.current_desktops()) && entry.try_exec_ok(env)).then_some(
                AutostartEntry {
                    file,
                    entry,
                    enabled,
                    own,
                },
            )
        })
        .collect()
}

/// Switches the entry `file` on or off for the user.
pub fn set_enabled(base: &BaseDirs, file: &str, enabled: bool) -> io::Result<()> {
    if file.contains('/') || !file.ends_with(".desktop") {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let complete = |p: &PathBuf| {
        read(p)
            .and_then(|k| k.group(GROUP).and_then(|g| g.string("Exec")))
            .is_some()
    };
    let source = directories(base)
        .map(|d| d.join(file))
        .find(complete)
        .ok_or(io::ErrorKind::NotFound)?;
    let mut text = read(&source).ok_or(io::ErrorKind::InvalidData)?;
    let group = text.group_mut(GROUP);
    if enabled {
        group.remove("Hidden");
    } else {
        group.set_raw("Hidden", "true");
    }
    let dir = base.config_home.join("autostart");
    std::fs::create_dir_all(&dir)?;
    let part = dir.join(format!(".{file}.part"));
    std::fs::write(&part, text.to_string())?;
    std::fs::rename(&part, dir.join(file))
}

fn directories(base: &BaseDirs) -> impl Iterator<Item = PathBuf> + '_ {
    std::iter::once(&base.config_home)
        .chain(&base.config_dirs)
        .map(|d| d.join("autostart"))
}

fn read(path: &Path) -> Option<KeyFile> {
    KeyFile::parse_bytes(&std::fs::read(path).ok()?).ok()
}

fn hidden(path: &Path) -> bool {
    read(path)
        .and_then(|k| k.group(GROUP).and_then(|g| g.boolean("Hidden")))
        .unwrap_or(false)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn the_user_switches_entries_of_the_system() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let env = Env::from_pairs([
            ("HOME", root.join("home").into_os_string()),
            ("XDG_CONFIG_HOME", root.join("conf").into_os_string()),
            ("XDG_CONFIG_DIRS", root.join("etc").into_os_string()),
            ("XDG_CURRENT_DESKTOP", "PinkStarOS".into()),
        ]);
        let base = BaseDirs::from_env(&env);
        let system = root.join("etc/autostart");
        std::fs::create_dir_all(&system).unwrap();
        let text = "[Desktop Entry]\nType=Application\nName=Druck\nExec=druck --leise\n";
        std::fs::write(system.join("a.desktop"), text).unwrap();
        std::fs::write(
            system.join("kde.desktop"),
            format!("{text}OnlyShowIn=KDE;\n"),
        )
        .unwrap();

        let all = list(&base, &env, None);
        assert_eq!(all.len(), 1);
        assert!(all[0].enabled && !all[0].own);

        set_enabled(&base, "a.desktop", false).unwrap();
        let all = list(&base, &env, None);
        assert!(!all[0].enabled);
        assert_eq!(all[0].entry.exec.as_deref(), Some("druck --leise"));
        assert_eq!(
            std::fs::read_to_string(system.join("a.desktop")).unwrap(),
            text
        );
        set_enabled(&base, "a.desktop", true).unwrap();
        assert!(list(&base, &env, None)[0].enabled);

        // A bare file that only hides still names the program.
        std::fs::write(
            root.join("conf/autostart/a.desktop"),
            "[Desktop Entry]\nHidden=true\n",
        )
        .unwrap();
        let all = list(&base, &env, None);
        assert_eq!(all[0].entry.name, "Druck");
        assert!(!all[0].enabled);
        set_enabled(&base, "a.desktop", true).unwrap();
        assert!(list(&base, &env, None)[0].enabled);

        assert!(set_enabled(&base, "../x.desktop", true).is_err());
        assert!(set_enabled(&base, "missing.desktop", true).is_err());
    }
}
