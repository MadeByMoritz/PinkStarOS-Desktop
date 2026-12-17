// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! MIME type detection from the installed shared-mime-info files.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};

use super::glob::{glob_match, has_wildcards};
use super::magic::{self, MagicEntry};
use super::{DIRECTORY, OCTET_STREAM, SYMLINK, TEXT_PLAIN, ZERO_SIZE};
use crate::basedir::BaseDirs;

#[derive(Debug, Clone, PartialEq, Eq)]
struct GlobRule {
    weight: u32,
    mime: String,
    pattern: String,
    case_sensitive: bool,
}

/// How much work [`MimeDb::guess_path`] may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuessMode {
    /// Only the file name; never opens the file. For fast directory listings.
    NameOnly,
    /// File name first, content sniffing when the name is ambiguous or
    /// unknown. This is the spec's recommended order.
    NameThenContent,
}

/// The merged MIME database of all `mime` directories.
#[derive(Debug, Default)]
pub struct MimeDb {
    literal_cs: HashMap<String, Vec<GlobRule>>,
    literal_ci: HashMap<String, Vec<GlobRule>>,
    suffix: HashMap<String, Vec<GlobRule>>,
    complex: Vec<GlobRule>,
    magic: Vec<MagicEntry>,
    magic_extent: usize,
    aliases: HashMap<String, String>,
    parents: HashMap<String, Vec<String>>,
    icons: HashMap<String, String>,
    generic_icons: HashMap<String, String>,
    errors: Vec<PathBuf>,
}

impl MimeDb {
    /// Loads the database from `mime` below all XDG data dirs.
    pub fn load(base: &BaseDirs) -> Self {
        let dirs: Vec<PathBuf> = base
            .all_data_dirs()
            .into_iter()
            .map(|d| d.join("mime"))
            .collect();
        Self::load_from_dirs(&dirs)
    }

    /// Loads from explicit `mime` directories, highest priority first.
    pub fn load_from_dirs(dirs: &[PathBuf]) -> Self {
        let mut db = MimeDb::default();
        let mut globs: Vec<GlobRule> = Vec::new();
        // Lowest priority first, so that higher directories can override
        // (and with __NOGLOBS__ remove) what lower ones defined.
        for dir in dirs.iter().rev() {
            if !dir.is_dir() {
                continue;
            }
            db.load_globs(dir, &mut globs);
            db.load_magic(dir);
            for (k, v) in read_pairs(&dir.join("aliases"), ' ') {
                db.aliases.insert(k, v);
            }
            let mut parents: HashMap<String, Vec<String>> = HashMap::new();
            for (k, v) in read_pairs(&dir.join("subclasses"), ' ') {
                parents.entry(k).or_default().push(v);
            }
            db.parents.extend(parents);
            for (k, v) in read_pairs(&dir.join("icons"), ':') {
                db.icons.insert(k, v);
            }
            for (k, v) in read_pairs(&dir.join("generic-icons"), ':') {
                db.generic_icons.insert(k, v);
            }
        }
        for g in globs {
            db.insert_glob(g);
        }
        // Stable sort: equal priorities keep the order of the file.
        db.magic.sort_by_key(|e| std::cmp::Reverse(e.priority));
        db.magic_extent = db.magic.iter().map(MagicEntry::extent).max().unwrap_or(0);
        db
    }

    fn load_globs(&mut self, dir: &Path, globs: &mut Vec<GlobRule>) {
        let (text, v2) = match fs::read_to_string(dir.join("globs2")) {
            Ok(t) => (t, true),
            Err(_) => match fs::read_to_string(dir.join("globs")) {
                Ok(t) => (t, false),
                Err(_) => return,
            },
        };
        let mut from_this_dir: Vec<GlobRule> = Vec::new();
        for line in text.lines() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let parts: Vec<&str> = line.split(':').collect();
            let (weight, mime, pattern, flags) = if v2 {
                match parts.as_slice() {
                    [w, m, p] => (w.parse().ok(), *m, *p, ""),
                    [w, m, p, f, ..] => (w.parse().ok(), *m, *p, *f),
                    _ => (None, "", "", ""),
                }
            } else {
                match parts.as_slice() {
                    [m, p] => (Some(50), *m, *p, ""),
                    _ => (None, "", "", ""),
                }
            };
            let Some(weight) = weight else {
                continue;
            };
            if mime.is_empty() || pattern.is_empty() {
                continue;
            }
            if pattern == "__NOGLOBS__" {
                globs.retain(|g| g.mime != mime);
                continue;
            }
            from_this_dir.push(GlobRule {
                weight,
                mime: mime.to_owned(),
                pattern: pattern.to_owned(),
                case_sensitive: flags.split(',').any(|f| f == "cs"),
            });
        }
        globs.extend(from_this_dir);
    }

    fn load_magic(&mut self, dir: &Path) {
        let path = dir.join("magic");
        let Ok(data) = fs::read(&path) else {
            return;
        };
        let (entries, err) = magic::parse(&data);
        if err.is_some() {
            self.errors.push(path);
        }
        // A higher-priority directory redefining a type replaces the lower
        // definition instead of adding to it.
        let types: HashSet<&str> = entries.iter().map(|e| e.mime.as_str()).collect();
        self.magic.retain(|e| !types.contains(e.mime.as_str()));
        self.magic.extend(entries);
    }

    fn insert_glob(&mut self, g: GlobRule) {
        if !has_wildcards(&g.pattern) {
            if g.case_sensitive {
                self.literal_cs
                    .entry(g.pattern.clone())
                    .or_default()
                    .push(g);
            } else {
                self.literal_ci
                    .entry(g.pattern.to_lowercase())
                    .or_default()
                    .push(g);
            }
        } else if let Some(ext) = g
            .pattern
            .strip_prefix("*.")
            .filter(|e| !has_wildcards(e) && !g.case_sensitive)
        {
            self.suffix.entry(ext.to_lowercase()).or_default().push(g);
        } else {
            // Case-insensitive patterns are lowered once here instead of
            // for every file name.
            let g = if g.case_sensitive {
                g
            } else {
                GlobRule {
                    pattern: g.pattern.to_lowercase(),
                    ..g
                }
            };
            self.complex.push(g);
        }
    }

    /// Files that had errors while loading (currently broken magic files).
    pub fn load_errors(&self) -> &[PathBuf] {
        &self.errors
    }

    /// Types matching a file name, best first. Several results mean the
    /// name is ambiguous (same weight, same pattern length).
    pub fn types_for_name(&self, name: &str) -> Vec<&str> {
        let lower = name.to_lowercase();
        // 1. Literal names; case-sensitive ones first.
        for (map, key) in [(&self.literal_cs, name), (&self.literal_ci, lower.as_str())] {
            if let Some(rules) = map.get(key) {
                return best_rules(rules.iter().map(|r| (r, r.pattern.len())));
            }
        }
        // 2. Case-sensitive patterns beat case-insensitive ones, so that
        // `*.C` (C++) and `*.c` (C) stay apart although shared-mime-info also
        // lists both without the flag.
        let cs: Vec<(&GlobRule, usize)> = self
            .complex
            .iter()
            .filter(|r| r.case_sensitive && glob_match(&r.pattern, name))
            .map(|r| (r, r.pattern.len()))
            .collect();
        if !cs.is_empty() {
            return best_rules(cs.into_iter());
        }
        // 3. Simple extensions (every suffix, so ".tar.gz" competes with
        // ".gz") and all other globs; the spec's tie-break (weight, then
        // pattern length) is applied over all of them.
        let mut cands: Vec<(&GlobRule, usize)> = Vec::new();
        let mut idx = 0;
        while let Some(pos) = lower[idx..].find('.') {
            let ext = &lower[idx + pos + 1..];
            if let Some(rules) = self.suffix.get(ext) {
                cands.extend(rules.iter().map(|r| (r, r.pattern.len())));
            }
            idx += pos + 1;
        }
        for r in self.complex.iter().filter(|r| !r.case_sensitive) {
            if glob_match(&r.pattern, &lower) {
                cands.push((r, r.pattern.len()));
            }
        }
        best_rules(cands.into_iter())
    }

    /// Endings of file names that mean this type, without the dot. Those of
    /// the highest weight come first, then the short ones. One in capitals
    /// comes last: `.C` is C++, but hardly anybody writes it.
    pub fn extensions(&self, mime: &str) -> Vec<String> {
        let mime = self.unalias(mime);
        let mut rules: Vec<&GlobRule> = self
            .suffix
            .values()
            .flatten()
            .filter(|r| r.mime == mime)
            .collect();
        rules.sort_by(|a, b| {
            let key = |r: &GlobRule| {
                let capitals = r.pattern.chars().any(char::is_uppercase);
                (std::cmp::Reverse(r.weight), capitals, r.pattern.len())
            };
            key(a).cmp(&key(b)).then_with(|| b.pattern.cmp(&a.pattern))
        });
        let mut out: Vec<String> = Vec::new();
        for r in rules {
            let ending = r.pattern.trim_start_matches('*').trim_start_matches('.');
            if !ending.is_empty() && !out.iter().any(|e| e == ending) {
                out.push(ending.to_owned());
            }
        }
        out
    }

    /// The best magic match for file content, if any.
    pub fn type_for_data(&self, data: &[u8]) -> Option<&str> {
        self.magic
            .iter()
            .find(|e| e.matches(data))
            .map(|e| e.mime.as_str())
    }

    /// All magic matches of the highest matching priority.
    fn magic_matches(&self, data: &[u8]) -> Vec<(&str, u32)> {
        self.magic
            .iter()
            .filter(|e| e.matches(data))
            .map(|e| (e.mime.as_str(), e.priority))
            .collect()
    }

    /// Number of bytes from the start of a file that magic sniffing needs.
    pub fn magic_extent(&self) -> usize {
        self.magic_extent.max(512)
    }

    /// Combines name and content following the spec's recommended order.
    ///
    /// `data` is the start of the file (at least [`magic_extent`](Self::magic_extent)
    /// bytes if available), `None` if the content is not known.
    pub fn guess(&self, name: Option<&str>, data: Option<&[u8]>) -> String {
        let globs = name.map(|n| self.types_for_name(n)).unwrap_or_default();
        if globs.len() == 1 {
            return globs[0].to_owned();
        }
        let Some(data) = data else {
            return globs
                .first()
                .map(|s| (*s).to_owned())
                .unwrap_or_else(|| OCTET_STREAM.to_owned());
        };
        let sniffed = self.magic_matches(data);
        if !globs.is_empty() {
            // Prefer the glob candidate that magic confirms, directly or as
            // a subclass, which resolves ambiguous extensions.
            for g in &globs {
                if sniffed.iter().any(|(m, _)| self.is_a(g, m)) {
                    return (*g).to_owned();
                }
            }
            return globs[0].to_owned();
        }
        if let Some((m, _)) = sniffed.first() {
            return (*m).to_owned();
        }
        if data.is_empty() {
            return ZERO_SIZE.to_owned();
        }
        if looks_like_text(data) {
            TEXT_PLAIN.to_owned()
        } else {
            OCTET_STREAM.to_owned()
        }
    }

    /// Determines the type of a file. Directories, symlinks (not followed)
    /// and special files get their `inode/*` types.
    pub fn guess_path(&self, path: &Path, meta: &Metadata, mode: GuessMode) -> String {
        let ft = meta.file_type();
        if ft.is_dir() {
            return DIRECTORY.to_owned();
        }
        if ft.is_symlink() {
            return SYMLINK.to_owned();
        }
        if ft.is_block_device() {
            return "inode/blockdevice".to_owned();
        }
        if ft.is_char_device() {
            return "inode/chardevice".to_owned();
        }
        if ft.is_fifo() {
            return "inode/fifo".to_owned();
        }
        if ft.is_socket() {
            return "inode/socket".to_owned();
        }
        let name = path.file_name().map(|n| n.to_string_lossy());
        let globs = name
            .as_deref()
            .map(|n| self.types_for_name(n))
            .unwrap_or_default();
        if globs.len() == 1 {
            return globs[0].to_owned();
        }
        if meta.len() == 0 {
            return globs
                .first()
                .map(|s| (*s).to_owned())
                .unwrap_or_else(|| ZERO_SIZE.to_owned());
        }
        match mode {
            GuessMode::NameOnly => globs
                .first()
                .map(|s| (*s).to_owned())
                .unwrap_or_else(|| OCTET_STREAM.to_owned()),
            GuessMode::NameThenContent => match read_head(path, self.magic_extent()) {
                Ok(head) => self.guess(name.as_deref(), Some(&head)),
                Err(_) => self.guess(name.as_deref(), None),
            },
        }
    }

    /// Canonical name of a possibly aliased type.
    pub fn unalias<'a>(&'a self, mime: &'a str) -> &'a str {
        self.aliases.get(mime).map(String::as_str).unwrap_or(mime)
    }

    /// Direct parents of a type, including the implicit ones of the spec:
    /// `text/*` derives from `text/plain`, `*+xml` from `application/xml`,
    /// and every non-`inode` type from `application/octet-stream`.
    pub fn parents(&self, mime: &str) -> Vec<String> {
        let mime = self.unalias(mime);
        let mut out: Vec<String> = self.parents.get(mime).cloned().unwrap_or_default();
        if mime.starts_with("text/") && mime != TEXT_PLAIN {
            out.push(TEXT_PLAIN.to_owned());
        }
        if mime.ends_with("+xml") && mime != "application/xml" {
            out.push("application/xml".to_owned());
        }
        if !mime.starts_with("inode/") && mime != OCTET_STREAM {
            out.push(OCTET_STREAM.to_owned());
        }
        let mut seen = HashSet::new();
        out.retain(|p| p != mime && seen.insert(p.clone()));
        out
    }

    /// The type and all its ancestors, nearest first (breadth-first).
    pub fn ancestors(&self, mime: &str) -> Vec<String> {
        let mut out = vec![self.unalias(mime).to_owned()];
        let mut i = 0;
        while i < out.len() && out.len() < 64 {
            for p in self.parents(&out[i]) {
                if !out.contains(&p) {
                    out.push(p);
                }
            }
            i += 1;
        }
        out
    }

    /// True if `mime` equals `ancestor` or derives from it.
    pub fn is_a(&self, mime: &str, ancestor: &str) -> bool {
        let anc = self.unalias(ancestor);
        self.ancestors(mime).iter().any(|m| m == anc)
    }

    /// Icon names to try for a type, best first: the specific icon of the
    /// `icons` file, the type with `/` replaced by `-`, the generic icon and
    /// finally the media's generic fallback.
    pub fn icon_names(&self, mime: &str) -> Vec<String> {
        let mime = self.unalias(mime);
        let mut out = Vec::with_capacity(4);
        if let Some(i) = self.icons.get(mime) {
            out.push(i.clone());
        }
        out.push(mime.replace('/', "-"));
        out.push(self.generic_icon(mime));
        if mime == DIRECTORY {
            out.insert(0, "folder".to_owned());
        }
        let mut seen = HashSet::new();
        out.retain(|i| seen.insert(i.clone()));
        out
    }

    /// The generic icon of a type (`generic-icons` or `<media>-x-generic`).
    pub fn generic_icon(&self, mime: &str) -> String {
        let mime = self.unalias(mime);
        if let Some(i) = self.generic_icons.get(mime) {
            return i.clone();
        }
        let media = mime.split('/').next().unwrap_or("application");
        match media {
            "inode" if mime == DIRECTORY => "folder".to_owned(),
            "text" | "image" | "audio" | "video" | "font" | "package" => {
                format!("{media}-x-generic")
            }
            _ => "application-x-generic".to_owned(),
        }
    }
}

fn best_rules<'a>(cands: impl Iterator<Item = (&'a GlobRule, usize)>) -> Vec<&'a str> {
    let cands: Vec<(&GlobRule, usize)> = cands.collect();
    let Some(best) = cands.iter().map(|(r, l)| (r.weight, *l)).max() else {
        return Vec::new();
    };
    let mut out: Vec<&str> = Vec::new();
    for (r, l) in &cands {
        if (r.weight, *l) == best && !out.contains(&r.mime.as_str()) {
            out.push(&r.mime);
        }
    }
    out
}

fn read_pairs(path: &Path, sep: char) -> Vec<(String, String)> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_once(sep))
        .map(|(a, b)| (a.trim().to_owned(), b.trim().to_owned()))
        .filter(|(a, b)| !a.is_empty() && !b.is_empty())
        .collect()
}

fn read_head(path: &Path, len: usize) -> io::Result<Vec<u8>> {
    let f = File::open(path)?;
    let mut buf = Vec::with_capacity(len);
    f.take(len as u64).read_to_end(&mut buf)?;
    Ok(buf)
}

/// Heuristic of the spec's fallback: no NUL bytes, valid UTF-8 (a sequence
/// cut at the end of the sample is fine) and no control characters other
/// than common whitespace and escape.
pub fn looks_like_text(data: &[u8]) -> bool {
    let sample = &data[..data.len().min(256)];
    if sample.contains(&0) {
        return false;
    }
    let valid = match std::str::from_utf8(sample) {
        Ok(_) => true,
        Err(e) => e.error_len().is_none() && sample.len() - e.valid_up_to() < 4,
    };
    valid
        && sample
            .iter()
            .all(|b| *b >= 0x20 || matches!(b, b'\t' | b'\n' | b'\r' | 0x0c | 0x1b | 0x08))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
pub(crate) mod tests {
    use super::super::magic::tests::rule;
    use super::*;

    /// Creates a small but realistic MIME fixture directory.
    pub(crate) fn fixture(root: &Path) -> PathBuf {
        let dir = root.join("mime");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("globs2"),
            "# comment\n\
             50:text/plain:*.txt\n\
             50:text/x-csrc:*.c\n\
             50:text/x-chdr:*.h\n\
             50:application/gzip:*.gz\n\
             50:application/x-compressed-tar:*.tar.gz\n\
             50:image/png:*.png\n\
             50:application/x-perl:*.pl\n\
             50:text/x-prolog:*.pl\n\
             50:text/x-makefile:makefile\n\
             50:text/x-makefile:Makefile\n\
             10:text/x-readme:README*\n\
             50:text/x-csrc:*.C:cs\n\
             50:text/x-c++src:*.C:cs\n\
             50:text/x-c++src:*.C\n\
             50:text/x-csrc:*.c:cs\n\
             60:text/x-c++src:*.cpp\n\
             50:image/svg+xml:*.svg\n\
             broken line without colon\n\
             x:bad/weight:*.bad\n",
        )
        .unwrap();
        let mut magic = b"MIME-Magic\0\n".to_vec();
        magic.extend(b"[50:image/png]\n");
        magic.extend(rule(0, 0, b"\x89PNG", None, 1));
        magic.extend(b"[50:application/x-perl]\n");
        magic.extend(rule(0, 0, b"#!/usr/bin/perl", None, 1));
        magic.extend(b"[40:application/gzip]\n");
        magic.extend(rule(0, 0, b"\x1f\x8b", None, 1));
        fs::write(dir.join("magic"), magic).unwrap();
        fs::write(dir.join("aliases"), "application/x-gzip application/gzip\n").unwrap();
        fs::write(
            dir.join("subclasses"),
            "application/x-compressed-tar application/gzip\n\
             text/x-csrc text/plain\napplication/x-perl application/x-executable\n",
        )
        .unwrap();
        fs::write(
            dir.join("generic-icons"),
            "application/gzip:package-x-generic\n",
        )
        .unwrap();
        fs::write(dir.join("icons"), "image/png:image-png-special\n").unwrap();
        dir
    }

    #[test]
    fn globs() {
        let tmp = tempfile::tempdir().unwrap();
        let db = MimeDb::load_from_dirs(&[fixture(tmp.path())]);
        assert_eq!(db.types_for_name("a.TXT"), vec!["text/plain"]);
        assert_eq!(
            db.types_for_name("x.tar.gz"),
            vec!["application/x-compressed-tar"]
        );
        assert_eq!(db.types_for_name("x.gz"), vec!["application/gzip"]);
        assert_eq!(db.types_for_name("Makefile"), vec!["text/x-makefile"]);
        assert_eq!(db.types_for_name("README.md"), vec!["text/x-readme"]);
        assert_eq!(
            db.types_for_name("a.C"),
            vec!["text/x-csrc", "text/x-c++src"]
        );
        assert_eq!(db.types_for_name("a.c"), vec!["text/x-csrc"]);
        assert_eq!(db.types_for_name("A.CPP"), vec!["text/x-c++src"]);
        assert_eq!(db.types_for_name("a.cpp"), vec!["text/x-c++src"]);
        assert_eq!(db.types_for_name("x.pl").len(), 2);
        assert!(db.types_for_name("nothing").is_empty());
        assert!(db.types_for_name("a.bad").is_empty());
    }

    #[test]
    fn magic_resolves_conflicts_and_fallbacks() {
        let tmp = tempfile::tempdir().unwrap();
        let db = MimeDb::load_from_dirs(&[fixture(tmp.path())]);
        assert_eq!(
            db.guess(Some("x.pl"), Some(b"#!/usr/bin/perl\n")),
            "application/x-perl"
        );
        assert_eq!(
            db.guess(Some("x.pl"), Some(b":- module(x).")),
            "application/x-perl"
        );
        assert_eq!(
            db.guess(Some("pic"), Some(b"\x89PNG\r\n\x1a\n")),
            "image/png"
        );
        assert_eq!(
            db.guess(Some("notes"), Some(b"hello world\n")),
            "text/plain"
        );
        assert_eq!(
            db.guess(Some("blob"), Some(b"\x00\x01\x02")),
            "application/octet-stream"
        );
        assert_eq!(db.guess(Some("empty"), Some(b"")), ZERO_SIZE);
        assert_eq!(
            db.guess(Some("a.png"), Some(b"not a png")),
            "image/png",
            "glob first"
        );
        assert_eq!(db.guess(None, None), OCTET_STREAM);
        // UTF-8 cut in the middle of a character is still text.
        assert!(looks_like_text("grüße".as_bytes().split_at(4).0));
        assert!(!looks_like_text(b"\xff\xfe\xfd text"));
    }

    #[test]
    fn guess_path_kinds() {
        let tmp = tempfile::tempdir().unwrap();
        let db = MimeDb::load_from_dirs(&[fixture(tmp.path())]);
        let file = tmp.path().join("script");
        fs::write(&file, "#!/usr/bin/perl\nprint 1;\n").unwrap();
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        let m = |p: &Path, mode| db.guess_path(p, &fs::symlink_metadata(p).unwrap(), mode);
        assert_eq!(m(&file, GuessMode::NameThenContent), "application/x-perl");
        assert_eq!(m(&file, GuessMode::NameOnly), OCTET_STREAM);
        assert_eq!(m(&link, GuessMode::NameThenContent), SYMLINK);
        assert_eq!(m(tmp.path(), GuessMode::NameOnly), DIRECTORY);
        let empty = tmp.path().join("e.txt");
        fs::write(&empty, "").unwrap();
        assert_eq!(m(&empty, GuessMode::NameThenContent), "text/plain");
    }

    #[test]
    fn hierarchy_and_icons() {
        let tmp = tempfile::tempdir().unwrap();
        let db = MimeDb::load_from_dirs(&[fixture(tmp.path())]);
        assert_eq!(db.unalias("application/x-gzip"), "application/gzip");
        assert!(db.is_a("application/x-compressed-tar", "application/x-gzip"));
        assert!(db.is_a("text/x-chdr", "text/plain"));
        assert!(db.is_a("image/svg+xml", "application/xml"));
        assert!(db.is_a("image/png", OCTET_STREAM));
        assert!(!db.is_a(DIRECTORY, OCTET_STREAM));
        assert!(!db.is_a("text/plain", "image/png"));
        assert_eq!(
            db.icon_names("image/png"),
            vec!["image-png-special", "image-png", "image-x-generic"]
        );
        assert_eq!(
            db.icon_names("application/x-gzip"),
            vec!["application-gzip", "package-x-generic"]
        );
        assert_eq!(db.icon_names(DIRECTORY)[0], "folder");
        assert_eq!(db.generic_icon("application/pdf"), "application-x-generic");
    }

    #[test]
    fn higher_dirs_override_and_noglobs() {
        let tmp = tempfile::tempdir().unwrap();
        let low = fixture(tmp.path());
        let high = tmp.path().join("high/mime");
        fs::create_dir_all(&high).unwrap();
        fs::write(
            high.join("globs2"),
            "50:text/plain:__NOGLOBS__\n50:text/x-notes:*.txt\n",
        )
        .unwrap();
        fs::write(high.join("magic"), b"garbage").unwrap();
        let db = MimeDb::load_from_dirs(&[high.clone(), low]);
        assert_eq!(db.types_for_name("a.txt"), vec!["text/x-notes"]);
        assert_eq!(db.load_errors(), &[high.join("magic")]);
        assert_eq!(db.guess(Some("p"), Some(b"\x89PNG")), "image/png");
    }

    #[test]
    fn endings_of_a_type() {
        let tmp = tempfile::tempdir().unwrap();
        let db = MimeDb::load_from_dirs(&[fixture(tmp.path())]);
        assert_eq!(db.extensions("image/png"), ["png"]);
        assert_eq!(db.extensions("application/x-compressed-tar"), ["tar.gz"]);
        // Not names as a whole.
        assert_eq!(db.extensions("text/x-csrc"), ["c"]);
        assert!(db.extensions("text/x-makefile").is_empty());
        assert!(db.extensions("no/such").is_empty());
    }

    #[test]
    fn endings_in_capitals_come_last() {
        // The installed database has every rule that depends on the case a
        // second time without the mark, for readers that do not know it.
        let tmp = tempfile::tempdir().unwrap();
        fs::write(
            tmp.path().join("globs2"),
            "50:text/x-c++src:*.C:cs\n50:text/x-c++src:*.C\n\
             50:text/x-c++src:*.cpp\n50:text/x-c++src:*.cc\n",
        )
        .unwrap();
        let db = MimeDb::load_from_dirs(&[tmp.path().to_path_buf()]);
        assert_eq!(db.extensions("text/x-c++src"), ["cc", "cpp", "C"]);
    }

    #[test]
    fn missing_database_still_works() {
        let db = MimeDb::load_from_dirs(&[PathBuf::from("/nonexistent/mime")]);
        assert_eq!(db.guess(Some("a.txt"), Some(b"text")), TEXT_PLAIN);
        assert_eq!(db.guess(Some("a.txt"), Some(b"\0bin")), OCTET_STREAM);
    }
}
