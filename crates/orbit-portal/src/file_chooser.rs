// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `org.freedesktop.impl.portal.FileChooser`: options in, results out.
//!
//! The options follow the portal documentation: `accept_label`, `modal`,
//! `multiple`, `directory`, `filters` (`a(sa(us))`, 0 = glob, 1 = MIME),
//! `current_filter`, `choices` (`a(ssa(ss)s)`), `current_folder`,
//! `current_name`, `current_file` and `files` (byte strings with a
//! terminating NUL). Results: `uris`, `choices`, `current_filter`,
//! `writable`.

use std::{
    ffi::OsString,
    os::unix::ffi::OsStringExt,
    path::{Path, PathBuf},
};

use zbus::Variant;

use crate::{
    frontend::{Choice, FileDialog, FileFilter, FileSelection, FilterRule, RequestInfo},
    values::{array, bool_of, bytes_of, fields, opt, put, str_of, u32_of, Options, Results},
};

fn path_of(v: &Variant<'_>) -> Option<PathBuf> {
    let b = bytes_of(v)?;
    (!b.is_empty()).then(|| PathBuf::from(OsString::from_vec(b)))
}

pub(crate) fn parse_filter(v: &Variant<'_>) -> Option<FileFilter> {
    let f = fields(v);
    let name = str_of(f.first()?)?;
    let rules = array(f.get(1)?)
        .iter()
        .filter_map(|r| {
            let rf = fields(r);
            let kind = u32_of(rf.first()?)?;
            let pattern = str_of(rf.get(1)?)?;
            match kind {
                0 => Some(FilterRule::Glob(pattern)),
                1 => Some(FilterRule::Mime(pattern)),
                _ => None,
            }
        })
        .collect();
    Some(FileFilter { name, rules })
}

fn parse_choice(v: &Variant<'_>) -> Option<Choice> {
    let f = fields(v);
    let options = array(f.get(2)?)
        .iter()
        .filter_map(|o| {
            let of = fields(o);
            Some((str_of(of.first()?)?, str_of(of.get(1)?)?))
        })
        .collect();
    Some(Choice {
        id: str_of(f.first()?)?,
        label: str_of(f.get(1)?)?,
        options,
        initial: str_of(f.get(3)?)?,
    })
}

/// The common part of the three calls.
pub(crate) fn parse_dialog(info: RequestInfo, title: String, o: &Options) -> FileDialog {
    FileDialog {
        info,
        title,
        accept_label: opt(o, "accept_label")
            .and_then(str_of)
            .filter(|s| !s.is_empty()),
        filters: opt(o, "filters")
            .map(|v| array(v).iter().filter_map(parse_filter).collect())
            .unwrap_or_default(),
        current_filter: opt(o, "current_filter").and_then(parse_filter),
        choices: opt(o, "choices")
            .map(|v| array(v).iter().filter_map(parse_choice).collect())
            .unwrap_or_default(),
        current_folder: opt(o, "current_folder").and_then(path_of),
    }
}

/// `modal` defaults to true.
pub(crate) fn modal(o: &Options) -> bool {
    opt(o, "modal").and_then(bool_of).unwrap_or(true)
}

pub(crate) fn flag(o: &Options, key: &str) -> bool {
    opt(o, key).and_then(bool_of).unwrap_or(false)
}

pub(crate) fn current_name(o: &Options) -> Option<String> {
    opt(o, "current_name")
        .and_then(str_of)
        .filter(|s| !s.is_empty())
}

pub(crate) fn current_file(o: &Options) -> Option<PathBuf> {
    opt(o, "current_file").and_then(path_of)
}

pub(crate) fn files(o: &Options) -> Vec<PathBuf> {
    opt(o, "files")
        .map(|v| array(v).iter().filter_map(path_of).collect())
        .unwrap_or_default()
}

/// `file://` URI of an absolute path, percent-encoding everything outside
/// the unreserved set and `/`.
pub fn file_uri(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn filter_value(f: &FileFilter) -> (String, Vec<(u32, String)>) {
    (
        f.name.clone(),
        f.rules
            .iter()
            .map(|r| match r {
                FilterRule::Glob(g) => (0, g.clone()),
                FilterRule::Mime(m) => (1, m.clone()),
            })
            .collect(),
    )
}

/// Results of a file dialog. Only absolute paths become URIs; a frontend
/// returning a relative path is a bug and that entry is dropped.
pub(crate) fn results(sel: &FileSelection, with_writable: bool) -> Results {
    let mut r = Results::new();
    let uris: Vec<String> = sel
        .files
        .iter()
        .filter(|p| p.is_absolute())
        .map(|p| file_uri(p))
        .collect();
    put(&mut r, "uris", uris);
    if !sel.choices.is_empty() {
        put(&mut r, "choices", sel.choices.clone());
    }
    if let Some(f) = &sel.current_filter {
        put(&mut r, "current_filter", filter_value(f));
    }
    if with_writable {
        put(&mut r, "writable", sel.writable);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frontend::{ParentWindow, RequestId};
    use zbus::OwnedVariant;

    fn ov<'a>(v: impl Into<Variant<'a>>) -> OwnedVariant {
        OwnedVariant::try_from(v.into()).unwrap_or_else(|e| panic!("{e}"))
    }

    fn info() -> RequestInfo {
        RequestInfo {
            id: RequestId(3),
            app_id: "org.example.App".into(),
            parent_window: ParentWindow::None,
            modal: true,
        }
    }

    #[test]
    fn parses_all_options() {
        let mut o = Options::new();
        o.insert("accept_label".into(), ov("_Open"));
        o.insert("modal".into(), ov(false));
        o.insert(
            "filters".into(),
            ov(vec![
                (
                    "Images".to_owned(),
                    vec![(0u32, "*.png".to_owned()), (1, "image/jpeg".to_owned())],
                ),
                ("Text".to_owned(), vec![(1u32, "text/plain".to_owned())]),
            ]),
        );
        o.insert(
            "current_filter".into(),
            ov(("Text".to_owned(), vec![(1u32, "text/plain".to_owned())])),
        );
        o.insert(
            "choices".into(),
            ov(vec![
                (
                    "encoding".to_owned(),
                    "Encoding".to_owned(),
                    vec![
                        ("utf8".to_owned(), "Unicode".to_owned()),
                        ("latin1".to_owned(), "Western".to_owned()),
                    ],
                    "latin1".to_owned(),
                ),
                (
                    "reencode".to_owned(),
                    "Reencode".to_owned(),
                    Vec::<(String, String)>::new(),
                    "false".to_owned(),
                ),
            ]),
        );
        o.insert("current_folder".into(), ov(b"/home/user/Docs\0".to_vec()));
        o.insert("current_name".into(), ov("notes.txt"));
        o.insert(
            "current_file".into(),
            ov(b"/home/user/Docs/old.txt\0".to_vec()),
        );
        o.insert(
            "files".into(),
            ov(vec![b"a.txt\0".to_vec(), b"b.txt\0".to_vec()]),
        );
        o.insert("multiple".into(), ov(true));
        let d = parse_dialog(info(), "Pick".into(), &o);
        assert_eq!(d.accept_label.as_deref(), Some("_Open"));
        assert_eq!(d.filters.len(), 2);
        assert_eq!(
            d.filters[0].rules,
            [
                FilterRule::Glob("*.png".into()),
                FilterRule::Mime("image/jpeg".into())
            ]
        );
        assert_eq!(
            d.current_filter.as_ref().map(|f| f.name.as_str()),
            Some("Text")
        );
        assert_eq!(d.choices.len(), 2);
        assert_eq!(d.choices[0].options[1], ("latin1".into(), "Western".into()));
        assert_eq!(d.choices[0].initial, "latin1");
        assert!(d.choices[1].options.is_empty());
        assert_eq!(d.current_folder, Some(PathBuf::from("/home/user/Docs")));
        assert!(!modal(&o));
        assert!(flag(&o, "multiple"));
        assert!(!flag(&o, "directory"));
        assert_eq!(current_name(&o).as_deref(), Some("notes.txt"));
        assert_eq!(
            current_file(&o),
            Some(PathBuf::from("/home/user/Docs/old.txt"))
        );
        assert_eq!(files(&o), [PathBuf::from("a.txt"), PathBuf::from("b.txt")]);
        assert!(modal(&Options::new()));
        let empty = parse_dialog(info(), String::new(), &Options::new());
        assert!(empty.filters.is_empty() && empty.current_folder.is_none());
    }

    #[test]
    fn builds_results() {
        assert_eq!(
            file_uri(Path::new("/home/a b/Ä#1.txt")),
            "file:///home/a%20b/%C3%84%231.txt"
        );
        let sel = FileSelection {
            files: vec![PathBuf::from("/tmp/x.png"), PathBuf::from("relative")],
            choices: vec![("encoding".into(), "utf8".into())],
            current_filter: Some(FileFilter {
                name: "Images".into(),
                rules: vec![FilterRule::Glob("*.png".into())],
            }),
            writable: true,
        };
        let r = results(&sel, true);
        let uris: Vec<String> = r
            .get("uris")
            .map(|v| array(v).iter().filter_map(str_of).collect())
            .unwrap_or_default();
        assert_eq!(uris, ["file:///tmp/x.png"]);
        assert!(r.contains_key("choices"));
        assert_eq!(r.get("writable").and_then(|v| bool_of(v)), Some(true));
        let f = r.get("current_filter").and_then(|v| parse_filter(v));
        assert_eq!(f.map(|f| f.name), Some("Images".into()));
        assert!(!results(&sel, false).contains_key("writable"));
    }
}
