// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Files the session sets up for the user, and XDG autostart.

use std::collections::BTreeSet;
use std::path::PathBuf;

use pinkstar_xdg::{BaseDirs, DesktopEntry, Env};

/// Copy `pinkstaros/user-gtk-4.0.css` from the data directories to
/// `~/.config/gtk-4.0/gtk.css` unless that file (or a link) exists. GTK 4
/// and libadwaita read only this user file for the PinkStarOS colours
/// (docs/THEMES.md). Returns the written path.
pub fn install_gtk4_css(base: &BaseDirs) -> Result<Option<PathBuf>, String> {
    let target = base.config_home.join("gtk-4.0/gtk.css");
    if target.symlink_metadata().is_ok() {
        return Ok(None);
    }
    let Some(source) = base
        .find_data_files("pinkstaros/user-gtk-4.0.css")
        .into_iter()
        .next()
    else {
        return Ok(None);
    };
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::copy(&source, &target).map_err(|e| format!("{}: {e}", target.display()))?;
    Ok(Some(target))
}

/// Autostart entries to start, as argument vectors, following the XDG
/// Autostart specification: `$XDG_CONFIG_HOME/autostart` first, then each
/// `$XDG_CONFIG_DIRS/autostart`; a file name found earlier hides later
/// ones. Hidden entries, entries for other desktops and entries whose
/// `TryExec` is missing are left out.
pub fn autostart(base: &BaseDirs, env: &Env) -> Vec<(String, Vec<String>)> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let dirs = std::iter::once(base.config_home.clone())
        .chain(base.config_dirs.iter().cloned())
        .map(|d| d.join("autostart"));
    for dir in dirs {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = read
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "desktop"))
            .collect();
        files.sort();
        for path in files {
            let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                continue;
            };
            if !seen.insert(name.clone()) {
                continue;
            }
            let Ok(entry) = DesktopEntry::load(&path, None) else {
                tracing::warn!(path = %path.display(), "unreadable autostart entry");
                continue;
            };
            if entry.hidden || !entry.shown_in(&env.current_desktops()) || !entry.try_exec_ok(env) {
                continue;
            }
            if let Some(argv) = entry.expand(&[]).ok().and_then(|v| v.into_iter().next()) {
                out.push((name, argv));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base(root: &std::path::Path) -> (BaseDirs, Env) {
        let env = Env::from_pairs([
            ("HOME", root.join("home").into_os_string()),
            (
                "XDG_CONFIG_HOME",
                root.join("home/.config").into_os_string(),
            ),
            ("XDG_CONFIG_DIRS", root.join("etc/xdg").into_os_string()),
            ("XDG_DATA_DIRS", root.join("usr/share").into_os_string()),
            ("XDG_CURRENT_DESKTOP", "PinkStarOS".into()),
            ("PATH", "/usr/bin:/bin".into()),
        ]);
        (BaseDirs::from_env(&env), env)
    }

    fn write(path: PathBuf, text: &str) {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).unwrap_or_default();
        }
        std::fs::write(path, text).unwrap_or_default();
    }

    #[test]
    fn autostart_follows_the_specification() {
        let root = std::env::temp_dir().join(format!("pinkstar-session-as-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (base, env) = base(&root);
        let sys = root.join("etc/xdg/autostart");
        let user = root.join("home/.config/autostart");
        let entry = |exec: &str, extra: &str| {
            format!("[Desktop Entry]\nType=Application\nName=X\nExec={exec}\n{extra}")
        };
        write(sys.join("a.desktop"), &entry("sh -c a", ""));
        write(sys.join("b.desktop"), &entry("sh -c b", ""));
        write(user.join("b.desktop"), &entry("sh -c b", "Hidden=true\n"));
        write(
            sys.join("c.desktop"),
            &entry("sh -c c", "OnlyShowIn=GNOME;\n"),
        );
        write(
            sys.join("d.desktop"),
            &entry("sh -c d", "NotShowIn=PinkStarOS;\n"),
        );
        write(
            sys.join("e.desktop"),
            &entry("sh -c e", "TryExec=no-such-program-xyz\n"),
        );
        write(
            user.join("f.desktop"),
            &entry("sh -c \"f g\"", "OnlyShowIn=PinkStarOS;\n"),
        );
        let list = autostart(&base, &env);
        let names: Vec<&str> = list.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, vec!["f.desktop", "a.desktop"]);
        assert_eq!(
            list[0].1,
            vec!["sh".to_owned(), "-c".to_owned(), "f g".to_owned()]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn gtk4_css_is_copied_once_and_never_overwritten() {
        let root =
            std::env::temp_dir().join(format!("pinkstar-session-css-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (base, _) = base(&root);
        assert_eq!(install_gtk4_css(&base), Ok(None));
        write(
            root.join("usr/share/pinkstaros/user-gtk-4.0.css"),
            "@define-color a #fff;",
        );
        let written = install_gtk4_css(&base).unwrap_or_default();
        let target = root.join("home/.config/gtk-4.0/gtk.css");
        assert_eq!(written.as_deref(), Some(target.as_path()));
        std::fs::write(&target, "mine").unwrap_or_default();
        assert_eq!(install_gtk4_css(&base), Ok(None));
        assert_eq!(std::fs::read_to_string(&target).unwrap_or_default(), "mine");
        let _ = std::fs::remove_dir_all(&root);
    }
}
