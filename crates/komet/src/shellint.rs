// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Shell integration: starts the user's shell with Komet's prompt.
//!
//! The scripts live in `packaging/komet/shell/` and are compiled in. At
//! run time they are written to a private directory and handed to the
//! shell on its command line or through its environment; no start file
//! of the user is touched. With the style "system", or a shell Komet has
//! no script for, the plain login shell starts.

use std::ffi::OsString;
use std::io;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use pinkstar_term::PtyCommand;

use crate::config::PromptStyle;

const BASH: &str = include_str!("../../../packaging/komet/shell/komet.bash");
const ZSH: &str = include_str!("../../../packaging/komet/shell/komet.zsh");
const ZSHENV: &str = include_str!("../../../packaging/komet/shell/zshenv");
const FISH: &str = include_str!("../../../packaging/komet/shell/komet.fish");

/// Environment variable the scripts read the style from.
pub const STYLE_ENV: &str = "KOMET_PROMPT";

/// Shells with an integration script.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Bash,
    Zsh,
    Fish,
}

impl Kind {
    /// The kind of a shell by its file name.
    pub fn of(shell: &Path) -> Option<Kind> {
        match shell.file_name()?.to_str()? {
            "bash" => Some(Kind::Bash),
            "zsh" => Some(Kind::Zsh),
            "fish" => Some(Kind::Fish),
            _ => None,
        }
    }
}

/// Where the scripts are written: a directory only the user can read.
pub fn script_dir() -> Option<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    let base = runtime.or_else(|| {
        let cache = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute());
        cache.or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
    })?;
    Some(base.join("pinkstaros").join("komet-shell"))
}

fn write_private(path: &Path, text: &str) -> io::Result<()> {
    use std::io::Write;
    // Written beside and renamed, so a shell starting right now never
    // reads half a script.
    let tmp = path.with_extension("tmp");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    file.write_all(text.as_bytes())?;
    std::fs::rename(&tmp, path)
}

/// Writes the scripts into `dir`.
pub fn install(dir: &Path) -> io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    write_private(&dir.join("komet.bash"), BASH)?;
    write_private(&dir.join("komet.zsh"), ZSH)?;
    write_private(&dir.join(".zshenv"), ZSHENV)?;
    write_private(&dir.join("komet.fish"), FISH)
}

/// A word quoted for fish: single quotes, with `\` and `'` escaped.
fn fish_quote(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// The command for `shell` with the scripts in `dir`.
pub fn command_with(
    style: PromptStyle,
    shell: &Path,
    dir: &Path,
    zdotdir: Option<OsString>,
) -> PtyCommand {
    let kind = match (style, Kind::of(shell)) {
        (PromptStyle::System, _) | (_, None) => return PtyCommand::login_shell(),
        (_, Some(kind)) => kind,
    };
    let mut cmd = PtyCommand {
        program: Some(shell.to_owned()),
        ..PtyCommand::default()
    };
    cmd.env.push((STYLE_ENV.into(), style.id().into()));
    match kind {
        Kind::Bash => {
            cmd.args = vec!["--rcfile".into(), dir.join("komet.bash").into_os_string()];
        }
        Kind::Zsh => {
            cmd.args = vec!["-l".into()];
            if let Some(user) = zdotdir {
                cmd.env.push(("KOMET_USER_ZDOTDIR".into(), user));
            }
            cmd.env.push(("ZDOTDIR".into(), dir.as_os_str().to_owned()));
        }
        Kind::Fish => {
            let source = format!(
                "source {}",
                fish_quote(&dir.join("komet.fish").to_string_lossy())
            );
            cmd.args = vec!["-l".into(), "--init-command".into(), source.into()];
        }
    }
    cmd
}

/// The command of a new shell tab in the chosen style. Falls back to the
/// plain login shell when the scripts cannot be written.
pub fn command(style: PromptStyle) -> PtyCommand {
    if style == PromptStyle::System {
        return PtyCommand::login_shell();
    }
    let shell = pinkstar_term::pty::user_shell();
    let Some(dir) = script_dir() else {
        return PtyCommand::login_shell();
    };
    if let Err(e) = install(&dir) {
        tracing::warn!("shell integration not available: {e}");
        return PtyCommand::login_shell();
    }
    let zdotdir = std::env::var_os("ZDOTDIR").filter(|v| !v.is_empty());
    command_with(style, &shell, &dir, zdotdir)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn shells_are_recognised_by_name() {
        assert_eq!(Kind::of(Path::new("/bin/bash")), Some(Kind::Bash));
        assert_eq!(Kind::of(Path::new("/usr/bin/zsh")), Some(Kind::Zsh));
        assert_eq!(Kind::of(Path::new("/usr/bin/fish")), Some(Kind::Fish));
        assert_eq!(Kind::of(Path::new("/bin/dash")), None);
    }

    #[test]
    fn system_style_and_unknown_shells_start_the_plain_login_shell() {
        let dir = Path::new("/x");
        assert!(
            command_with(PromptStyle::System, Path::new("/bin/bash"), dir, None)
                .program
                .is_none()
        );
        assert!(
            command_with(PromptStyle::PinkStar, Path::new("/bin/dash"), dir, None)
                .program
                .is_none()
        );
    }

    #[test]
    fn commands_per_shell() {
        let dir = Path::new("/run/k");
        let bash = command_with(PromptStyle::PinkStar, Path::new("/bin/bash"), dir, None);
        assert_eq!(
            bash.args,
            ["--rcfile", "/run/k/komet.bash"].map(OsString::from)
        );
        assert!(bash
            .env
            .contains(&("KOMET_PROMPT".into(), "pinkstar".into())));
        let zsh = command_with(
            PromptStyle::Classic,
            Path::new("/bin/zsh"),
            dir,
            Some("/home/a/.z".into()),
        );
        assert!(zsh.env.contains(&("ZDOTDIR".into(), "/run/k".into())));
        assert!(zsh
            .env
            .contains(&("KOMET_USER_ZDOTDIR".into(), "/home/a/.z".into())));
        assert!(zsh.env.contains(&("KOMET_PROMPT".into(), "classic".into())));
        let fish = command_with(
            PromptStyle::PinkStar,
            Path::new("/bin/fish"),
            Path::new("/a'b"),
            None,
        );
        assert_eq!(fish.args[2], OsString::from("source '/a\\'b/komet.fish'"));
    }

    #[test]
    fn scripts_are_installed_privately() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("a").join("b");
        install(&dir).unwrap();
        install(&dir).unwrap();
        for name in ["komet.bash", "komet.zsh", ".zshenv", "komet.fish"] {
            let meta = std::fs::metadata(dir.join(name)).unwrap();
            assert_eq!(meta.permissions().mode() & 0o777, 0o600, "{name}");
            assert!(meta.len() > 100);
        }
        assert_eq!(
            std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }
}
