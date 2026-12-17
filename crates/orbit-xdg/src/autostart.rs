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
    store(base, file, &text)
}

/// Lets an installed program start with the session. `source` is its
/// desktop file. Returns the name of the new entry.
pub fn add_program(base: &BaseDirs, source: &Path) -> io::Result<String> {
    let name = source
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| n.ends_with(".desktop"))
        .ok_or(io::ErrorKind::InvalidInput)?;
    let mut text = read(source).ok_or(io::ErrorKind::InvalidData)?;
    let group = text.group_mut(GROUP);
    group.remove("Hidden");
    // What keeps it out of the menu does not keep it from starting.
    group.remove("NoDisplay");
    store(base, name, &text)?;
    Ok(name.to_owned())
}

/// Lets a command line start with the session under the name `name`.
pub fn add_command(base: &BaseDirs, name: &str, words: &[String]) -> io::Result<String> {
    if words.is_empty() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut slug: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .to_ascii_lowercase();
    slug.truncate(40);
    let slug = slug.trim_matches('-');
    let slug = if slug.is_empty() { "befehl" } else { slug };
    let taken = |n: &str| directories(base).any(|d| d.join(n).exists());
    let file = (1..)
        .map(|i| match i {
            1 => format!("{slug}.desktop"),
            _ => format!("{slug}-{i}.desktop"),
        })
        .find(|n| !taken(n))
        .ok_or(io::ErrorKind::AlreadyExists)?;
    let mut text = KeyFile::default();
    let group = text.group_mut(GROUP);
    group.set_raw("Type", "Application");
    group.set_string("Name", name);
    group.set_string("Exec", &quote(words));
    store(base, &file, &text)?;
    Ok(file)
}

/// Takes an entry away that the user added.
pub fn remove(base: &BaseDirs, file: &str) -> io::Result<()> {
    if file.contains('/') {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    std::fs::remove_file(base.config_home.join("autostart").join(file))
}

/// Words as an `Exec` value: quoted as the Desktop Entry Specification
/// wants it, with `%` meaning itself.
fn quote(words: &[String]) -> String {
    let plain = |c: char| c.is_alphanumeric() || "-_./:=@+,%".contains(c);
    words
        .iter()
        .map(|w| {
            let w = w.replace('%', "%%");
            if !w.is_empty() && w.chars().all(plain) {
                return w;
            }
            let mut out = String::from('"');
            for c in w.chars() {
                if matches!(c, '"' | '`' | '$' | '\\') {
                    out.push('\\');
                }
                out.push(c);
            }
            out.push('"');
            out
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn store(base: &BaseDirs, file: &str, text: &KeyFile) -> io::Result<()> {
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

        let words: Vec<String> = ["sh", "-c", "echo \"$HOME\" 5%"].map(Into::into).into();
        let file = add_command(&base, "Mein Skript!", &words).unwrap();
        assert_eq!(file, "mein-skript.desktop");
        let all = list(&base, &env, None);
        let mine = all.iter().find(|a| a.file == file).unwrap();
        assert!(mine.own && mine.enabled);
        assert_eq!(mine.entry.expand(&[]).unwrap(), [words]);
        assert_ne!(
            add_command(&base, "Mein Skript!", &["x".into()]).unwrap(),
            file
        );
        remove(&base, &file).unwrap();
        assert!(list(&base, &env, None).iter().all(|a| a.file != file));
        let app = root.join("app.desktop");
        std::fs::write(&app, format!("{text}NoDisplay=true\n")).unwrap();
        assert_eq!(add_program(&base, &app).unwrap(), "app.desktop");

        assert!(set_enabled(&base, "../x.desktop", true).is_err());
        assert!(set_enabled(&base, "missing.desktop", true).is_err());
    }
}
