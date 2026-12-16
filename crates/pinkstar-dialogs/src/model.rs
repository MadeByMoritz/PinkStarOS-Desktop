// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! What the file dialogs decide, without any window: texts and names that
//! come from other programs, filters, the folder to start in and the
//! answer.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use pinkstar_files_app::entry::Entry;
use pinkstar_files_app::rename::NAME_MAX;
use pinkstar_i18n::tr;
use pinkstar_portal::{Choice, DialogRequest, FileDialog, FileFilter, FilterRule};
use pinkstar_xdg::mime::glob::glob_match;
use pinkstar_xdg::MimeDb;

/// Longest text of another program that is shown in one line.
const LINE_MAX: usize = 120;

/// The three dialogs.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Open {
        multiple: bool,
    },
    Folder {
        multiple: bool,
    },
    Save {
        name: String,
    },
    /// Several files into one folder; only their names.
    SaveInto {
        names: Vec<OsString>,
    },
}

impl Kind {
    /// The dialog for a request and its common part, `None` for requests
    /// that are not about files.
    pub fn of(request: DialogRequest) -> Option<(Kind, FileDialog)> {
        Some(match request {
            DialogRequest::OpenFile {
                dialog,
                multiple,
                directory,
            } => (
                if directory {
                    Kind::Folder { multiple }
                } else {
                    Kind::Open { multiple }
                },
                dialog,
            ),
            DialogRequest::SaveFile {
                mut dialog,
                current_name,
                current_file,
            } => {
                let file_name = |p: &Path| p.file_name().map(OsStr::to_owned);
                let name = current_name
                    .as_deref()
                    .and_then(|n| file_name(Path::new(n)))
                    .or_else(|| current_file.as_deref().and_then(file_name))
                    .map(|n| line(&n.to_string_lossy(), NAME_MAX))
                    .unwrap_or_default();
                if let Some(folder) = current_file.as_deref().and_then(Path::parent) {
                    dialog.current_folder = Some(folder.to_path_buf());
                }
                (Kind::Save { name }, dialog)
            }
            DialogRequest::SaveFiles { dialog, files } => (
                Kind::SaveInto {
                    names: files
                        .iter()
                        .filter_map(|f| f.file_name().map(OsStr::to_owned))
                        .collect(),
                },
                dialog,
            ),
            DialogRequest::Screenshot { .. }
            | DialogRequest::PickColor { .. }
            | DialogRequest::ScreenCast { .. }
            | DialogRequest::Access { .. }
            | DialogRequest::Account { .. } => return None,
        })
    }

    pub fn multiple(&self) -> bool {
        matches!(
            self,
            Kind::Open { multiple: true } | Kind::Folder { multiple: true }
        )
    }

    /// Only folders are of interest.
    pub fn folders_only(&self) -> bool {
        matches!(self, Kind::Folder { .. } | Kind::SaveInto { .. })
    }

    pub fn saves(&self) -> bool {
        matches!(self, Kind::Save { .. } | Kind::SaveInto { .. })
    }

    pub fn title(&self, dialog: &FileDialog) -> String {
        let wanted = line(&dialog.title, LINE_MAX);
        // Chromium sends the name of a filter where the title belongs.
        let mixed_up = dialog.filters.iter().any(|f| f.name == dialog.title);
        if !wanted.is_empty() && !mixed_up {
            return wanted;
        }
        match self {
            Kind::Open { multiple: false } => tr("Datei öffnen"),
            Kind::Open { multiple: true } => tr("Dateien öffnen"),
            Kind::Folder { .. } | Kind::SaveInto { .. } => tr("Ordner wählen"),
            Kind::Save { .. } => tr("Speichern unter"),
        }
        .to_owned()
    }

    /// The button that answers. Portals mark the shortcut letter with `_`,
    /// the kit with `&`.
    pub fn accept_label(&self, wanted: Option<&str>) -> String {
        match wanted.map(|w| line(w, 40)).filter(|w| !w.is_empty()) {
            Some(w) => mnemonic(&w),
            None => match self {
                Kind::Open { .. } => tr("Ö&ffnen"),
                Kind::Folder { .. } => tr("Aus&wählen"),
                Kind::Save { .. } | Kind::SaveInto { .. } => tr("&Speichern"),
            }
            .to_owned(),
        }
    }
}

/// Text of another program in one line: without control characters and
/// not longer than `max` bytes.
pub fn line(text: &str, max: usize) -> String {
    let mut out = String::new();
    for c in text.trim().chars() {
        // Direction marks could make a name look like another one.
        let hidden = matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
        if c.is_control() || hidden {
            continue;
        }
        if out.len() + c.len_utf8() > max {
            break;
        }
        out.push(c);
    }
    out
}

/// Turns `_Open` into `&Open` and keeps a literal `&` and `__`.
fn mnemonic(text: &str) -> String {
    let mut out = String::new();
    let mut marked = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '&' => out.push_str("&&"),
            '_' if chars.peek() == Some(&'_') => {
                chars.next();
                out.push('_');
            }
            '_' if !marked && chars.peek().is_some_and(|n| n.is_alphanumeric()) => {
                marked = true;
                out.push('&');
            }
            _ => out.push(c),
        }
    }
    out
}

/// The name of a filter or choice as shown.
pub fn label(text: &str) -> String {
    line(text, LINE_MAX)
}

/// Whether a file passes the filter. Without rules everything does.
pub fn passes(filter: &FileFilter, name: &str, mime: &str, db: &MimeDb) -> bool {
    filter.rules.is_empty()
        || filter.rules.iter().any(|rule| match rule {
            FilterRule::Glob(g) => glob_match(&g.to_lowercase(), &name.to_lowercase()),
            FilterRule::Mime(m) => match m.strip_suffix("/*") {
                Some("*") => true,
                Some(group) => mime
                    .split_once('/')
                    .is_some_and(|(own, _)| own.eq_ignore_ascii_case(group)),
                None => mime.eq_ignore_ascii_case(m) || db.is_a(mime, m),
            },
        })
}

/// Whether the dialog lists an entry. Folders always show, they lead on.
pub fn shows(kind: &Kind, filter: Option<&FileFilter>, e: &Entry, db: &MimeDb) -> bool {
    e.dir_like || (!kind.folders_only() && filter.is_none_or(|f| passes(f, &e.name, &e.mime, db)))
}

/// The filters to offer and the one to start with. A wish that is not in
/// the list is offered as well.
pub fn filters(dialog: &FileDialog) -> (Vec<FileFilter>, Option<usize>) {
    let mut list = dialog.filters.clone();
    let start = match &dialog.current_filter {
        Some(f) => Some(list.iter().position(|o| o == f).unwrap_or_else(|| {
            list.insert(0, f.clone());
            0
        })),
        None => (!list.is_empty()).then_some(0),
    };
    (list, start)
}

/// The value a choice starts with.
pub fn initial(choice: &Choice) -> String {
    if choice.options.is_empty() {
        return (choice.initial == "true").to_string();
    }
    choice
        .options
        .iter()
        .find(|(id, _)| *id == choice.initial)
        .or_else(|| choice.options.first())
        .map(|(id, _)| id.clone())
        .unwrap_or_default()
}

/// The closest existing folder at or above `path`.
pub fn existing(path: &Path) -> PathBuf {
    path.ancestors()
        .find(|p| p.is_absolute() && p.is_dir())
        .unwrap_or(Path::new("/"))
        .to_path_buf()
}

/// Why a name cannot be saved under, in words for the user.
pub fn name_problem(name: &str) -> Option<&'static str> {
    if name.is_empty() {
        Some(tr("Der Name darf nicht leer sein."))
    } else if name.contains('/') {
        Some(tr("Der Name darf keinen Schrägstrich „/“ enthalten."))
    } else if name == "." || name == ".." || name.contains('\0') {
        Some(tr("Dieser Name ist nicht erlaubt."))
    } else if name.len() > NAME_MAX {
        Some(tr("Der Name ist zu lang."))
    } else {
        None
    }
}

/// `name (2).ext` and so on until `taken` has no objection.
pub fn free_name(name: &OsStr, taken: impl Fn(&OsStr) -> bool) -> OsString {
    if !taken(name) {
        return name.to_owned();
    }
    let path = Path::new(name);
    let stem = path.file_stem().unwrap_or(name);
    let mut n = 2u32;
    loop {
        let mut next = stem.to_owned();
        next.push(format!(" ({n})"));
        if let Some(ext) = path.extension() {
            next.push(".");
            next.push(ext);
        }
        if !taken(&next) {
            return next;
        }
        n += 1;
    }
}

/// Where several files go in `folder`, in their order, none over another
/// or over something that exists.
pub fn save_into(folder: &Path, names: &[OsString]) -> Vec<PathBuf> {
    let mut used: HashSet<OsString> = HashSet::new();
    names
        .iter()
        .map(|name| {
            let free = free_name(name, |n| {
                used.contains(n) || std::fs::symlink_metadata(folder.join(n)).is_ok()
            });
            used.insert(free.clone());
            folder.join(free)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinkstar_portal::{ParentWindow, RequestId, RequestInfo};

    fn dialog() -> FileDialog {
        FileDialog {
            info: RequestInfo {
                id: RequestId(1),
                app_id: String::new(),
                parent_window: ParentWindow::None,
                modal: true,
            },
            title: String::new(),
            accept_label: None,
            filters: Vec::new(),
            current_filter: None,
            choices: Vec::new(),
            current_folder: None,
        }
    }

    fn filter(name: &str, rules: Vec<FilterRule>) -> FileFilter {
        FileFilter {
            name: name.into(),
            rules,
        }
    }

    #[test]
    fn foreign_texts_are_tamed() {
        assert_eq!(line("  a\nb\u{202e}c\t ", 99), "abc");
        assert_eq!(line("äää", 5), "ää");
        assert_eq!(mnemonic("_Open"), "&Open");
        assert_eq!(mnemonic("Save & _close __x_"), "Save && &close _x_");
        let k = Kind::Open { multiple: false };
        assert_eq!(k.accept_label(None), "Ö&ffnen");
        assert_eq!(k.accept_label(Some(" ")), "Ö&ffnen");
        let mut d = dialog();
        d.title = "\n".into();
        assert_eq!(k.title(&d), "Datei öffnen");
        d.title = "Bild wählen".into();
        assert_eq!(k.title(&d), "Bild wählen");
        d.filters = vec![filter("Bild wählen", Vec::new())];
        assert_eq!(k.title(&d), "Datei öffnen");
    }

    #[test]
    fn only_the_name_of_a_suggestion_counts() {
        let name = |current_name: &str| {
            let request = DialogRequest::SaveFile {
                dialog: dialog(),
                current_name: Some(current_name.into()),
                current_file: None,
            };
            match Kind::of(request) {
                Some((Kind::Save { name }, _)) => name,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(name("seite.html"), "seite.html");
        assert_eq!(name("../../.bashrc"), ".bashrc");
        assert_eq!(name("/etc/passwd"), "passwd");
        assert_eq!(name(".."), "");
        let again = DialogRequest::SaveFile {
            dialog: dialog(),
            current_name: None,
            current_file: Some("/srv/alt/brief.odt".into()),
        };
        let (kind, d) = Kind::of(again).unwrap_or_else(|| panic!("no dialog"));
        assert_eq!(
            kind,
            Kind::Save {
                name: "brief.odt".into()
            }
        );
        assert_eq!(d.current_folder, Some("/srv/alt".into()));
    }

    #[test]
    fn filters_match_like_everywhere() {
        let db = MimeDb::default();
        let images = filter(
            "Bilder",
            vec![
                FilterRule::Glob("*.PNG".into()),
                FilterRule::Mime("image/*".into()),
            ],
        );
        assert!(passes(&images, "a.png", "application/octet-stream", &db));
        assert!(passes(&images, "a", "image/webp", &db));
        assert!(!passes(&images, "a.txt", "text/plain", &db));
        assert!(passes(&filter("Alle", Vec::new()), "a", "x/y", &db));
        let text = filter("Text", vec![FilterRule::Mime("text/plain".into())]);
        assert!(passes(&text, "a", "text/plain", &db));
    }

    #[test]
    fn a_filter_that_is_not_listed_is_added() {
        let mut d = dialog();
        assert_eq!(filters(&d), (Vec::new(), None));
        let (a, b) = (filter("A", Vec::new()), filter("B", Vec::new()));
        d.filters = vec![a.clone(), b.clone()];
        assert_eq!(filters(&d).1, Some(0));
        d.current_filter = Some(b);
        assert_eq!(filters(&d).1, Some(1));
        d.current_filter = Some(filter("C", Vec::new()));
        let (list, start) = filters(&d);
        assert_eq!((list.len(), start), (3, Some(0)));
        assert_eq!(list[1], a);
    }

    #[test]
    fn choices_start_with_something_valid() {
        let mut c = Choice {
            id: "enc".into(),
            label: "Kodierung".into(),
            options: vec![("u8".into(), "UTF-8".into()), ("l1".into(), "L1".into())],
            initial: "l1".into(),
        };
        assert_eq!(initial(&c), "l1");
        c.initial = "nix".into();
        assert_eq!(initial(&c), "u8");
        c.options.clear();
        assert_eq!(initial(&c), "false");
        c.initial = "true".into();
        assert_eq!(initial(&c), "true");
    }

    #[test]
    fn missing_folders_lead_to_the_one_above() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(existing(&dir.path().join("weg/noch weiter")), dir.path());
        assert_eq!(existing(Path::new("relativ")), Path::new("/"));
    }

    #[test]
    fn several_files_never_replace_anything() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(dir.path().join("a.txt"), "alt").unwrap_or_else(|e| panic!("{e}"));
        let names: Vec<OsString> = ["a.txt", "b", "b"].iter().map(Into::into).collect();
        let got = save_into(dir.path(), &names);
        let want: Vec<PathBuf> = ["a (2).txt", "b", "b (2)"]
            .iter()
            .map(|n| dir.path().join(n))
            .collect();
        assert_eq!(got, want);
    }

    #[test]
    fn names_are_checked() {
        assert_eq!(name_problem("a b.txt"), None);
        for bad in ["", ".", "..", "a/b"] {
            assert!(name_problem(bad).is_some(), "{bad}");
        }
        assert!(name_problem(&"x".repeat(256)).is_some());
    }
}
