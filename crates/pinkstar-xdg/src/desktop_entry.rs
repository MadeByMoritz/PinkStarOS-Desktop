// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Desktop Entry Specification 1.5: parsing and `Exec` expansion.

use std::fmt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::basedir::Env;
use crate::keyfile::{Group, KeyFile, KeyFileError};
use crate::locale::Locale;
use crate::uri;

const MAIN_GROUP: &str = "Desktop Entry";

/// Error while loading a desktop entry.
#[derive(Debug)]
pub enum DesktopEntryError {
    /// The file could not be read.
    Io(std::io::Error),
    /// The key file syntax is broken.
    Syntax(KeyFileError),
    /// The first group is not `[Desktop Entry]`.
    MissingMainGroup,
    /// A required key is missing.
    MissingKey(&'static str),
}

impl fmt::Display for DesktopEntryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DesktopEntryError::Io(e) => write!(f, "cannot read desktop entry: {e}"),
            DesktopEntryError::Syntax(e) => write!(f, "invalid desktop entry: {e}"),
            DesktopEntryError::MissingMainGroup => write!(f, "missing [Desktop Entry] group"),
            DesktopEntryError::MissingKey(k) => write!(f, "missing required key {k}"),
        }
    }
}

impl std::error::Error for DesktopEntryError {}

/// The `Type` of a desktop entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryType {
    /// A launchable application.
    Application,
    /// A link to a URL.
    Link,
    /// A menu directory description.
    Directory,
    /// Any other type; the spec asks to ignore unknown types, so callers
    /// usually skip these.
    Other(String),
}

/// A `[Desktop Action id]` group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopAction {
    /// Action identifier from the `Actions` key.
    pub id: String,
    /// Localized label.
    pub name: String,
    /// Icon name or path.
    pub icon: Option<String>,
    /// Command line, already unescaped from the key file level.
    pub exec: Option<String>,
}

/// A parsed desktop entry. Localized keys are resolved at load time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopEntry {
    /// File the entry was read from.
    pub path: PathBuf,
    /// Desktop file ID (e.g. `org.gnome.Nautilus.desktop`), set by the index.
    pub id: Option<String>,
    /// Entry type.
    pub kind: EntryType,
    /// Localized `Name`.
    pub name: String,
    /// Localized `GenericName`.
    pub generic_name: Option<String>,
    /// Localized `Comment`.
    pub comment: Option<String>,
    /// `Icon`: a theme icon name or an absolute path.
    pub icon: Option<String>,
    /// Localized `Keywords`.
    pub keywords: Vec<String>,
    /// `Categories`.
    pub categories: Vec<String>,
    /// `MimeType`.
    pub mime_types: Vec<String>,
    /// `Exec`, unescaped from the key file level but still quoted.
    pub exec: Option<String>,
    /// `TryExec`.
    pub try_exec: Option<String>,
    /// `Path`: working directory.
    pub working_dir: Option<PathBuf>,
    /// `Terminal`.
    pub terminal: bool,
    /// `NoDisplay`.
    pub no_display: bool,
    /// `Hidden`: the entry counts as deleted.
    pub hidden: bool,
    /// `OnlyShowIn`.
    pub only_show_in: Vec<String>,
    /// `NotShowIn`.
    pub not_show_in: Vec<String>,
    /// `StartupNotify`.
    pub startup_notify: bool,
    /// `StartupWMClass`.
    pub startup_wm_class: Option<String>,
    /// `DBusActivatable`.
    pub dbus_activatable: bool,
    /// `PrefersNonDefaultGPU`.
    pub prefers_non_default_gpu: bool,
    /// `SingleMainWindow`.
    pub single_main_window: bool,
    /// `URL` of a `Link` entry.
    pub url: Option<String>,
    /// Additional actions in the order of the `Actions` key.
    pub actions: Vec<DesktopAction>,
}

impl DesktopEntry {
    /// Reads and parses a desktop file.
    pub fn load(path: &Path, locale: Option<&Locale>) -> Result<Self, DesktopEntryError> {
        let data = std::fs::read(path).map_err(DesktopEntryError::Io)?;
        Self::parse(&data, path, locale)
    }

    /// Parses desktop file content. `path` is recorded for `%k`.
    pub fn parse(
        data: &[u8],
        path: &Path,
        locale: Option<&Locale>,
    ) -> Result<Self, DesktopEntryError> {
        let kf = KeyFile::parse_bytes(data).map_err(DesktopEntryError::Syntax)?;
        // The spec requires [Desktop Entry] to be the first group.
        let g = kf
            .first_group()
            .filter(|g| g.name() == MAIN_GROUP)
            .ok_or(DesktopEntryError::MissingMainGroup)?;
        let hidden = g.boolean("Hidden").unwrap_or(false);
        // A hidden entry only marks a lower-priority file as deleted and is
        // commonly written with nothing but `Hidden=true`.
        let kind = match g.string("Type") {
            Some(t) => match t.as_str() {
                "Application" => EntryType::Application,
                "Link" => EntryType::Link,
                "Directory" => EntryType::Directory,
                _ => EntryType::Other(t),
            },
            None if hidden => EntryType::Application,
            None => return Err(DesktopEntryError::MissingKey("Type")),
        };
        let name = match g.localized("Name", locale) {
            Some(n) => n,
            None if hidden => String::new(),
            None => return Err(DesktopEntryError::MissingKey("Name")),
        };
        let mut entry = DesktopEntry {
            path: path.to_path_buf(),
            id: None,
            kind,
            name,
            generic_name: g.localized("GenericName", locale),
            comment: g.localized("Comment", locale),
            icon: g.localized("Icon", locale).filter(|s| !s.is_empty()),
            keywords: g.localized_list("Keywords", locale).unwrap_or_default(),
            categories: g.list("Categories").unwrap_or_default(),
            mime_types: g.list("MimeType").unwrap_or_default(),
            exec: g.string("Exec").filter(|s| !s.trim().is_empty()),
            try_exec: g.string("TryExec").filter(|s| !s.is_empty()),
            working_dir: g
                .string("Path")
                .filter(|s| !s.is_empty())
                .map(PathBuf::from),
            terminal: g.boolean("Terminal").unwrap_or(false),
            no_display: g.boolean("NoDisplay").unwrap_or(false),
            hidden,
            only_show_in: g.list("OnlyShowIn").unwrap_or_default(),
            not_show_in: g.list("NotShowIn").unwrap_or_default(),
            startup_notify: g.boolean("StartupNotify").unwrap_or(false),
            startup_wm_class: g.string("StartupWMClass"),
            dbus_activatable: g.boolean("DBusActivatable").unwrap_or(false),
            prefers_non_default_gpu: g.boolean("PrefersNonDefaultGPU").unwrap_or(false),
            single_main_window: g.boolean("SingleMainWindow").unwrap_or(false),
            url: g.string("URL"),
            actions: Vec::new(),
        };
        for id in g.list("Actions").unwrap_or_default() {
            // Actions without their group are ignored, as the spec demands.
            if let Some(ag) = kf.group(&format!("Desktop Action {id}")) {
                if let Some(action) = parse_action(&id, ag, locale) {
                    entry.actions.push(action);
                }
            }
        }
        Ok(entry)
    }

    /// Whether the entry belongs into menus for the given desktops
    /// (`XDG_CURRENT_DESKTOP`), ignoring `TryExec`.
    pub fn shown_in(&self, desktops: &[String]) -> bool {
        if !self.only_show_in.is_empty() && !desktops.iter().any(|d| self.only_show_in.contains(d))
        {
            return false;
        }
        !desktops.iter().any(|d| self.not_show_in.contains(d))
    }

    /// Whether the `TryExec` program exists (true if there is none).
    pub fn try_exec_ok(&self, env: &Env) -> bool {
        match &self.try_exec {
            Some(prog) => find_program(prog, env).is_some(),
            None => true,
        }
    }

    /// True if the entry can be started: it has an `Exec` or is D-Bus
    /// activatable (applications), or has a URL (links).
    ///
    /// The spec makes `Exec` mandatory for applications, but installed files
    /// such as `NoDisplay` helper entries omit it; such entries are loaded
    /// and simply never offered for launching.
    pub fn is_launchable(&self) -> bool {
        match self.kind {
            EntryType::Application => self.exec.is_some() || self.dbus_activatable,
            EntryType::Link => self.url.is_some(),
            _ => false,
        }
    }

    /// Whether a menu should list the entry: not hidden, not `NoDisplay`,
    /// launchable, allowed on the current desktop and `TryExec` satisfied.
    pub fn is_visible(&self, env: &Env) -> bool {
        !self.hidden
            && !self.no_display
            && self.is_launchable()
            && self.shown_in(&env.current_desktops())
            && self.try_exec_ok(env)
    }

    /// Expands the main `Exec` for the given files or URIs. See
    /// [`expand_exec`].
    pub fn expand(&self, targets: &[String]) -> Result<Vec<Vec<String>>, ExecError> {
        let exec = self.exec.as_deref().ok_or(ExecError::NoExec)?;
        expand_exec(exec, &self.context(), targets)
    }

    /// Expands the `Exec` of an action.
    pub fn expand_action(
        &self,
        action_id: &str,
        targets: &[String],
    ) -> Result<Vec<Vec<String>>, ExecError> {
        let action = self
            .actions
            .iter()
            .find(|a| a.id == action_id)
            .ok_or(ExecError::NoExec)?;
        let exec = action.exec.as_deref().ok_or(ExecError::NoExec)?;
        let mut ctx = self.context();
        if action.icon.is_some() {
            ctx.icon = action.icon.as_deref();
        }
        expand_exec(exec, &ctx, targets)
    }

    /// True if the command line takes files or URIs at all.
    pub fn accepts_targets(&self) -> bool {
        self.exec.as_deref().is_some_and(|e| {
            parse_exec(e).is_ok_and(|args| {
                args.iter()
                    .flatten()
                    .any(|p| matches!(p, Piece::Field('f' | 'F' | 'u' | 'U')))
            })
        })
    }

    fn context(&self) -> ExecContext<'_> {
        ExecContext {
            name: &self.name,
            icon: self.icon.as_deref(),
            location: Some(&self.path),
        }
    }
}

fn parse_action(id: &str, g: &Group, locale: Option<&Locale>) -> Option<DesktopAction> {
    Some(DesktopAction {
        id: id.to_owned(),
        name: g.localized("Name", locale)?,
        icon: g.localized("Icon", locale).filter(|s| !s.is_empty()),
        exec: g.string("Exec").filter(|s| !s.trim().is_empty()),
    })
}

/// Finds a program like `execvp` would: absolute paths are checked directly,
/// bare names are searched in `PATH`.
pub fn find_program(prog: &str, env: &Env) -> Option<PathBuf> {
    let is_exec = |p: &Path| {
        std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if prog.contains('/') {
        let p = PathBuf::from(prog);
        return (p.is_absolute() && is_exec(&p)).then_some(p);
    }
    let path = env
        .get_nonempty("PATH")
        .map(|p| p.to_os_string())
        .unwrap_or_else(|| "/usr/local/bin:/usr/bin:/bin".into());
    std::env::split_paths(&path)
        .filter(|d| d.is_absolute())
        .map(|d| d.join(prog))
        .find(|p| is_exec(p))
}

/// Error while expanding an `Exec` line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecError {
    /// The entry or action has no `Exec`.
    NoExec,
    /// A double quote is not closed.
    UnterminatedQuote,
    /// A field code that the spec does not define.
    InvalidFieldCode(char),
    /// The command line is empty after expansion.
    Empty,
}

impl fmt::Display for ExecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExecError::NoExec => write!(f, "no Exec key"),
            ExecError::UnterminatedQuote => write!(f, "unterminated quote in Exec"),
            ExecError::InvalidFieldCode(c) => write!(f, "invalid field code %{c} in Exec"),
            ExecError::Empty => write!(f, "empty command line"),
        }
    }
}

impl std::error::Error for ExecError {}

/// Values that the non-file field codes refer to.
#[derive(Debug, Clone, Copy, Default)]
pub struct ExecContext<'a> {
    /// `%c`: the translated name.
    pub name: &'a str,
    /// `%i`: the icon.
    pub icon: Option<&'a str>,
    /// `%k`: the location of the desktop file.
    pub location: Option<&'a Path>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Piece {
    Text(String),
    Field(char),
}

/// Splits an `Exec` value (already unescaped at the key file level) into
/// arguments made of literal text and field codes.
fn parse_exec(exec: &str) -> Result<Vec<Vec<Piece>>, ExecError> {
    let mut args: Vec<Vec<Piece>> = Vec::new();
    let mut cur: Vec<Piece> = Vec::new();
    let mut text = String::new();
    let mut in_arg = false;
    let mut chars = exec.chars().peekable();
    let flush_text = |text: &mut String, cur: &mut Vec<Piece>| {
        if !text.is_empty() {
            cur.push(Piece::Text(std::mem::take(text)));
        }
    };
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' | '\n' => {
                if in_arg {
                    flush_text(&mut text, &mut cur);
                    args.push(std::mem::take(&mut cur));
                    in_arg = false;
                }
            }
            '"' => {
                in_arg = true;
                loop {
                    match chars.next() {
                        None => return Err(ExecError::UnterminatedQuote),
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(e @ ('"' | '`' | '$' | '\\')) => text.push(e),
                            Some(other) => {
                                text.push('\\');
                                text.push(other);
                            }
                            None => return Err(ExecError::UnterminatedQuote),
                        },
                        // Field codes inside quotes are not allowed by the
                        // spec, but real files use them (`sh -c "... %f"`);
                        // expanding them is what users expect.
                        Some('%') => {
                            parse_field(&mut chars, &mut text, &mut cur)?;
                        }
                        Some(other) => text.push(other),
                    }
                }
            }
            '%' => {
                in_arg = true;
                parse_field(&mut chars, &mut text, &mut cur)?;
            }
            '\\' => {
                // A backslash outside quotes escapes the next character, as
                // in the shell grammar the spec is modelled on.
                in_arg = true;
                if let Some(next) = chars.next() {
                    text.push(next);
                }
            }
            other => {
                in_arg = true;
                text.push(other);
            }
        }
    }
    if in_arg {
        flush_text(&mut text, &mut cur);
        args.push(cur);
    }
    Ok(args)
}

fn parse_field(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
    text: &mut String,
    cur: &mut Vec<Piece>,
) -> Result<(), ExecError> {
    match chars.next() {
        Some('%') => text.push('%'),
        // Deprecated codes are kept as markers so that an argument made of
        // nothing but such a code disappears instead of becoming "".
        Some(
            code @ ('f' | 'F' | 'u' | 'U' | 'i' | 'c' | 'k' | 'd' | 'D' | 'n' | 'N' | 'v' | 'm'),
        ) => {
            if !text.is_empty() {
                cur.push(Piece::Text(std::mem::take(text)));
            }
            cur.push(Piece::Field(code));
        }
        Some(other) => return Err(ExecError::InvalidFieldCode(other)),
        None => return Err(ExecError::InvalidFieldCode(' ')),
    }
    Ok(())
}

fn as_local_path(target: &str) -> Option<String> {
    if target.starts_with("file://") {
        uri::uri_to_path(target).map(|p| p.to_string_lossy().into_owned())
    } else if uri::has_scheme(target) {
        None
    } else {
        Some(target.to_owned())
    }
}

fn as_uri(target: &str) -> String {
    if uri::has_scheme(target) {
        return target.to_owned();
    }
    let p = Path::new(target);
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|d| d.join(p))
            .unwrap_or_else(|_| p.to_path_buf())
    };
    uri::path_to_uri(&abs).unwrap_or_else(|| target.to_owned())
}

/// Expands an `Exec` command line into one or more argument vectors.
///
/// `targets` are local paths or URIs. With `%f`/`%u` and several targets the
/// program has to be started once per target, so several command lines are
/// returned. `%F`/`%U` take all targets in one invocation. Targets that a
/// `%f`/`%F` program cannot open (non-local URIs) are skipped. When the line
/// has no file field code, the targets are ignored, as the spec prescribes.
pub fn expand_exec(
    exec: &str,
    ctx: &ExecContext<'_>,
    targets: &[String],
) -> Result<Vec<Vec<String>>, ExecError> {
    let args = parse_exec(exec)?;
    let mode = args.iter().flatten().find_map(|p| match p {
        Piece::Field(c @ ('f' | 'F' | 'u' | 'U')) => Some(*c),
        _ => None,
    });
    let converted: Vec<String> = match mode {
        Some('f' | 'F') => targets.iter().filter_map(|t| as_local_path(t)).collect(),
        Some(_) => targets.iter().map(|t| as_uri(t)).collect(),
        None => Vec::new(),
    };
    let groups: Vec<Vec<String>> = match mode {
        Some('f' | 'u') if converted.len() > 1 => {
            converted.iter().map(|t| vec![t.clone()]).collect()
        }
        _ => vec![converted],
    };
    let mut out = Vec::with_capacity(groups.len());
    for group in &groups {
        let mut argv = Vec::new();
        for arg in &args {
            expand_arg(arg, ctx, group, &mut argv);
        }
        if argv.is_empty() {
            return Err(ExecError::Empty);
        }
        out.push(argv);
    }
    Ok(out)
}

fn expand_arg(arg: &[Piece], ctx: &ExecContext<'_>, targets: &[String], argv: &mut Vec<String>) {
    // Standalone list codes expand to a variable number of arguments.
    if let [Piece::Field(code)] = arg {
        match code {
            'F' | 'U' => {
                argv.extend(targets.iter().cloned());
                return;
            }
            'f' | 'u' => {
                argv.extend(targets.first().cloned());
                return;
            }
            'i' => {
                if let Some(icon) = ctx.icon {
                    argv.push("--icon".to_owned());
                    argv.push(icon.to_owned());
                }
                return;
            }
            'k' => {
                if let Some(loc) = ctx.location {
                    argv.push(loc.to_string_lossy().into_owned());
                }
                return;
            }
            'c' => {}
            // Deprecated codes expand to nothing.
            _ => return,
        }
    }
    let mut s = String::new();
    for piece in arg {
        match piece {
            Piece::Text(t) => s.push_str(t),
            Piece::Field('f' | 'u') => {
                if let Some(t) = targets.first() {
                    s.push_str(t);
                }
            }
            Piece::Field('F' | 'U') => s.push_str(&targets.join(" ")),
            Piece::Field('i') => {
                if let Some(icon) = ctx.icon {
                    s.push_str(icon);
                }
            }
            Piece::Field('c') => s.push_str(ctx.name),
            Piece::Field('k') => {
                if let Some(loc) = ctx.location {
                    s.push_str(&loc.to_string_lossy());
                }
            }
            Piece::Field(_) => {}
        }
    }
    argv.push(s);
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn entry(text: &str) -> DesktopEntry {
        DesktopEntry::parse(text.as_bytes(), Path::new("/apps/t.desktop"), None).unwrap()
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn parse_full_entry() {
        let text = "[Desktop Entry]\nType=Application\nName=Editor\nName[de]=Bearbeiter\n\
            GenericName=Text Editor\nKeywords=text;write;\nKeywords[de]=Text;Schreiben;\n\
            Categories=Utility;TextEditor;\nMimeType=text/plain;\nExec=edit %F\nIcon=accessories-text-editor\n\
            Terminal=false\nActions=new-window;missing;\nOnlyShowIn=PinkStarOS;\n\n\
            [Desktop Action new-window]\nName=New Window\nName[de]=Neues Fenster\nExec=edit --new\n";
        let de = Locale::parse("de_DE.UTF-8").unwrap();
        let e = DesktopEntry::parse(text.as_bytes(), Path::new("/a.desktop"), Some(&de)).unwrap();
        assert_eq!(e.name, "Bearbeiter");
        assert_eq!(e.keywords, s(&["Text", "Schreiben"]));
        assert_eq!(e.categories, s(&["Utility", "TextEditor"]));
        assert_eq!(e.actions.len(), 1);
        assert_eq!(e.actions[0].name, "Neues Fenster");
        assert!(e.shown_in(&s(&["PinkStarOS"])));
        assert!(!e.shown_in(&s(&["GNOME"])));
        assert!(e.accepts_targets());
        assert_eq!(
            e.expand_action("new-window", &[]).unwrap(),
            vec![s(&["edit", "--new"])]
        );
    }

    #[test]
    fn broken_entries() {
        let p = Path::new("/x.desktop");
        assert!(matches!(
            DesktopEntry::parse(b"[Other]\nType=Application\n", p, None),
            Err(DesktopEntryError::MissingMainGroup)
        ));
        assert!(matches!(
            DesktopEntry::parse(b"[Desktop Entry]\nName=X\nExec=x\n", p, None),
            Err(DesktopEntryError::MissingKey("Type"))
        ));
        let no_exec =
            DesktopEntry::parse(b"[Desktop Entry]\nType=Application\nName=X\n", p, None).unwrap();
        assert!(!no_exec.is_launchable());
        assert!(!no_exec.is_visible(&Env::default()));
        assert_eq!(no_exec.expand(&[]), Err(ExecError::NoExec));
        assert!(matches!(
            DesktopEntry::parse(b"\x00\xff\xfe", p, None),
            Err(DesktopEntryError::Syntax(_))
        ));
        let hidden = DesktopEntry::parse(b"[Desktop Entry]\nHidden=true\n", p, None).unwrap();
        assert!(hidden.hidden);
    }

    #[test]
    fn not_show_in() {
        let e = entry("[Desktop Entry]\nType=Application\nName=A\nExec=a\nNotShowIn=KDE;\n");
        assert!(e.shown_in(&s(&["GNOME"])));
        assert!(!e.shown_in(&s(&["X", "KDE"])));
        assert!(e.shown_in(&[]));
    }

    #[test]
    fn try_exec() {
        let tmp = tempfile::tempdir().unwrap();
        let prog = tmp.path().join("prog");
        std::fs::write(&prog, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
        let env = Env::from_pairs([("PATH", tmp.path().as_os_str())]);
        let mut e = entry("[Desktop Entry]\nType=Application\nName=A\nExec=a\nTryExec=prog\n");
        assert!(e.try_exec_ok(&env));
        assert!(e.is_visible(&env));
        e.try_exec = Some("does-not-exist".into());
        assert!(!e.try_exec_ok(&env));
        e.try_exec = Some(prog.to_string_lossy().into_owned());
        assert!(e.try_exec_ok(&env));
    }

    #[test]
    fn exec_quoting() {
        // The key file level turns `\\` into `\` and `\s` into a space before
        // the quoting rules apply, so the `\s` outside quotes splits arguments.
        let e = entry(
            "[Desktop Entry]\nType=Application\nName=A\n\
             Exec=sh -c \"echo \\\\\"hi \\\\$HOME\\\\\" \\\\\\\\\" plain\\sarg  \"\"\n",
        );
        assert_eq!(
            e.expand(&[]).unwrap(),
            vec![s(&["sh", "-c", "echo \"hi $HOME\" \\", "plain", "arg", ""])]
        );
    }

    #[test]
    fn field_codes() {
        let ctx = ExecContext {
            name: "My App",
            icon: Some("my-icon"),
            location: Some(Path::new("/apps/my.desktop")),
        };
        let t = s(&["/tmp/a b", "file:///tmp/c%20d", "https://x.org/e"]);
        assert_eq!(
            expand_exec("app %F", &ctx, &t).unwrap(),
            vec![s(&["app", "/tmp/a b", "/tmp/c d"])]
        );
        assert_eq!(
            expand_exec("app %U", &ctx, &t).unwrap(),
            vec![s(&[
                "app",
                "file:///tmp/a%20b",
                "file:///tmp/c%20d",
                "https://x.org/e"
            ])]
        );
        assert_eq!(
            expand_exec("app --file=%f", &ctx, &t).unwrap(),
            vec![
                s(&["app", "--file=/tmp/a b"]),
                s(&["app", "--file=/tmp/c d"])
            ]
        );
        assert_eq!(expand_exec("app %u", &ctx, &[]).unwrap(), vec![s(&["app"])]);
        assert_eq!(
            expand_exec("app %i %c %k 100%% %d", &ctx, &[]).unwrap(),
            vec![s(&[
                "app",
                "--icon",
                "my-icon",
                "My App",
                "/apps/my.desktop",
                "100%"
            ])]
        );
        let no_icon = ExecContext { icon: None, ..ctx };
        assert_eq!(
            expand_exec("app %i", &no_icon, &[]).unwrap(),
            vec![s(&["app"])]
        );
        assert_eq!(
            expand_exec("app", &ctx, &t).unwrap(),
            vec![s(&["app"])],
            "targets are ignored without a file field code"
        );
        assert_eq!(
            expand_exec("app %x", &ctx, &[]),
            Err(ExecError::InvalidFieldCode('x'))
        );
        assert_eq!(
            expand_exec("app \"open", &ctx, &[]),
            Err(ExecError::UnterminatedQuote)
        );
        assert_eq!(expand_exec("  ", &ctx, &[]), Err(ExecError::Empty));
        assert_eq!(
            expand_exec("sh -c \"cat %f\"", &ctx, &s(&["/x"])).unwrap(),
            vec![s(&["sh", "-c", "cat /x"])]
        );
    }
}
