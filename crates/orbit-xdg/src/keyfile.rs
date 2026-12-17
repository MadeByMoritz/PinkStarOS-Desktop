// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The key file syntax shared by desktop entries, `index.theme`,
//! `mimeapps.list` and `.trashinfo` files.
//!
//! Order of groups and keys is preserved so that files written back (for
//! example `mimeapps.list`) stay recognizable for the user and keep their
//! comments.

use std::fmt;

use crate::locale::Locale;

/// Error while parsing a key file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyFileError {
    /// The content is not valid UTF-8, which every freedesktop key file must be.
    NotUtf8,
    /// A line that is neither comment, group header nor `key=value`.
    InvalidLine(usize),
    /// A key/value pair before the first group header.
    KeyOutsideGroup(usize),
}

impl fmt::Display for KeyFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeyFileError::NotUtf8 => write!(f, "file is not valid UTF-8"),
            KeyFileError::InvalidLine(n) => write!(f, "invalid line {n}"),
            KeyFileError::KeyOutsideGroup(n) => write!(f, "key outside of a group on line {n}"),
        }
    }
}

impl std::error::Error for KeyFileError {}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Line {
    Comment(String),
    Entry {
        key: String,
        locale: Option<String>,
        value: String,
    },
}

/// One `[Group]` of a key file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    name: String,
    lines: Vec<Line>,
}

impl Group {
    fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            lines: Vec::new(),
        }
    }

    /// Group name without brackets.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Raw (still escaped) value of an unlocalized key.
    pub fn raw(&self, key: &str) -> Option<&str> {
        self.raw_locale(key, None)
    }

    fn raw_locale(&self, key: &str, locale: Option<&str>) -> Option<&str> {
        // Later duplicates win, the same way a merged duplicate group does.
        self.lines.iter().rev().find_map(|l| match l {
            Line::Entry {
                key: k,
                locale: lc,
                value,
            } if k == key && lc.as_deref() == locale => Some(value.as_str()),
            _ => None,
        })
    }

    /// Unescaped string value.
    pub fn string(&self, key: &str) -> Option<String> {
        self.raw(key).map(unescape_value)
    }

    /// Unescaped value of the best matching localized variant of `key`.
    pub fn localized(&self, key: &str, locale: Option<&Locale>) -> Option<String> {
        if let Some(locale) = locale {
            for cand in locale.candidates() {
                if let Some(v) = self.raw_locale(key, Some(&cand)) {
                    return Some(unescape_value(v));
                }
            }
        }
        self.string(key)
    }

    /// Boolean value; only `true`/`false` (and the deprecated `1`/`0`) count.
    pub fn boolean(&self, key: &str) -> Option<bool> {
        match self.raw(key)?.trim() {
            "true" | "1" => Some(true),
            "false" | "0" => Some(false),
            _ => None,
        }
    }

    /// List value separated by `;`.
    pub fn list(&self, key: &str) -> Option<Vec<String>> {
        self.raw(key).map(split_list)
    }

    /// Localized list value separated by `;`.
    pub fn localized_list(&self, key: &str, locale: Option<&Locale>) -> Option<Vec<String>> {
        if let Some(locale) = locale {
            for cand in locale.candidates() {
                if let Some(v) = self.raw_locale(key, Some(&cand)) {
                    return Some(split_list(v));
                }
            }
        }
        self.list(key)
    }

    /// Unlocalized keys in file order, without duplicates.
    pub fn keys(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for l in &self.lines {
            if let Line::Entry {
                key, locale: None, ..
            } = l
            {
                if !out.contains(&key.as_str()) {
                    out.push(key);
                }
            }
        }
        out
    }

    /// Sets an unlocalized key to a raw (already escaped) value, replacing
    /// existing occurrences in place.
    pub fn set_raw(&mut self, key: &str, value: &str) {
        let mut found = false;
        self.lines.retain_mut(|l| match l {
            Line::Entry {
                key: k,
                locale: None,
                value: v,
            } if k == key => {
                if found {
                    false
                } else {
                    found = true;
                    *v = value.to_owned();
                    true
                }
            }
            _ => true,
        });
        if !found {
            self.lines.push(Line::Entry {
                key: key.to_owned(),
                locale: None,
                value: value.to_owned(),
            });
        }
    }

    /// Sets a string value with escaping.
    pub fn set_string(&mut self, key: &str, value: &str) {
        self.set_raw(key, &escape_value(value));
    }

    /// Sets a list value; every element is escaped and terminated by `;`.
    pub fn set_list(&mut self, key: &str, values: &[String]) {
        let mut raw = String::new();
        for v in values {
            raw.push_str(&escape_value(v).replace(';', "\\;"));
            raw.push(';');
        }
        self.set_raw(key, &raw);
    }

    /// Removes an unlocalized key.
    pub fn remove(&mut self, key: &str) {
        self.lines
            .retain(|l| !matches!(l, Line::Entry { key: k, locale: None, .. } if k == key));
    }

    /// True if the group holds no key.
    pub fn is_empty(&self) -> bool {
        !self.lines.iter().any(|l| matches!(l, Line::Entry { .. }))
    }
}

/// A parsed key file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyFile {
    header: Vec<String>,
    groups: Vec<Group>,
}

impl KeyFile {
    /// Parses bytes, which must be UTF-8.
    pub fn parse_bytes(data: &[u8]) -> Result<Self, KeyFileError> {
        let text = std::str::from_utf8(data).map_err(|_| KeyFileError::NotUtf8)?;
        Self::parse(text)
    }

    /// Parses text.
    pub fn parse(text: &str) -> Result<Self, KeyFileError> {
        let mut file = KeyFile::default();
        let mut current: Option<usize> = None;
        for (idx, raw_line) in text.lines().enumerate() {
            let lineno = idx + 1;
            let line = raw_line.trim_start();
            if line.is_empty() || line.starts_with('#') {
                let comment = raw_line.to_owned();
                match current {
                    Some(g) => file.groups[g].lines.push(Line::Comment(comment)),
                    None => file.header.push(comment),
                }
                continue;
            }
            if let Some(rest) = line.strip_prefix('[') {
                let name = rest
                    .trim_end()
                    .strip_suffix(']')
                    .ok_or(KeyFileError::InvalidLine(lineno))?;
                if name.is_empty()
                    || name.contains(['[', ']'])
                    || name.chars().any(char::is_control)
                {
                    return Err(KeyFileError::InvalidLine(lineno));
                }
                // Duplicate groups are not allowed by the spec, but merging
                // them is what established implementations do and loses
                // nothing.
                current = Some(match file.groups.iter().position(|g| g.name == name) {
                    Some(i) => i,
                    None => {
                        file.groups.push(Group::new(name));
                        file.groups.len() - 1
                    }
                });
                continue;
            }
            let (key_part, value) = line
                .split_once('=')
                .ok_or(KeyFileError::InvalidLine(lineno))?;
            let key_part = key_part.trim_end();
            let (key, locale) = match key_part.split_once('[') {
                Some((k, rest)) => {
                    let lc = rest
                        .strip_suffix(']')
                        .ok_or(KeyFileError::InvalidLine(lineno))?;
                    (k, Some(lc.to_owned()))
                }
                None => (key_part, None),
            };
            if key.is_empty()
                || !key.chars().all(|c| {
                    c.is_ascii_alphanumeric()
                        || c == '-'
                        || c == '_'
                        || c == '.'
                        || c == '/'
                        || c == ':'
                        || c == '+'
                        || c == ' '
                })
            {
                return Err(KeyFileError::InvalidLine(lineno));
            }
            let g = current.ok_or(KeyFileError::KeyOutsideGroup(lineno))?;
            file.groups[g].lines.push(Line::Entry {
                key: key.to_owned(),
                locale,
                value: value.trim_start().to_owned(),
            });
        }
        Ok(file)
    }

    /// A group by name.
    pub fn group(&self, name: &str) -> Option<&Group> {
        self.groups.iter().find(|g| g.name == name)
    }

    /// A group by name, created at the end if missing.
    pub fn group_mut(&mut self, name: &str) -> &mut Group {
        let idx = match self.groups.iter().position(|g| g.name == name) {
            Some(i) => i,
            None => {
                self.groups.push(Group::new(name));
                self.groups.len() - 1
            }
        };
        &mut self.groups[idx]
    }

    /// All groups in file order.
    pub fn groups(&self) -> impl Iterator<Item = &Group> {
        self.groups.iter()
    }

    /// Name of the first group.
    pub fn first_group(&self) -> Option<&Group> {
        self.groups.first()
    }
}

impl fmt::Display for KeyFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for h in &self.header {
            writeln!(f, "{h}")?;
        }
        for (i, g) in self.groups.iter().enumerate() {
            if i > 0
                && !matches!(self.groups[i - 1].lines.last(), Some(Line::Comment(c)) if c.trim().is_empty())
            {
                writeln!(f)?;
            }
            writeln!(f, "[{}]", g.name)?;
            for l in &g.lines {
                match l {
                    Line::Comment(c) => writeln!(f, "{c}")?,
                    Line::Entry { key, locale, value } => match locale {
                        Some(lc) => writeln!(f, "{key}[{lc}]={value}")?,
                        None => writeln!(f, "{key}={value}")?,
                    },
                }
            }
        }
        Ok(())
    }
}

/// Resolves the escape sequences `\s \n \t \r \\` of a string value.
/// Unknown sequences are kept verbatim so that list separators (`\;`) and
/// Exec quoting survive for the next stage.
pub fn unescape_value(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('s') => out.push(' '),
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Escapes a string value for writing.
pub fn escape_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for (i, c) in value.chars().enumerate() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            // Only a leading space would be lost to trimming.
            ' ' if i == 0 => out.push_str("\\s"),
            c => out.push(c),
        }
    }
    out
}

/// Splits a raw list value on unescaped `;` and unescapes each element.
pub fn split_list(raw: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut cur = String::new();
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some(';') => cur.push(';'),
                Some(other) => {
                    cur.push('\\');
                    cur.push(other);
                }
                None => cur.push('\\'),
            },
            ';' => {
                items.push(unescape_value(&cur));
                cur.clear();
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        items.push(unescape_value(&cur));
    }
    items.retain(|s| !s.is_empty());
    items
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_lookup() {
        let kf = KeyFile::parse(
            "# head\n[Desktop Entry]\nName=Files\nName[de]=Dateien\nName[de_AT]=Dateien AT\n\
             Keywords=a;b\\;c;d;\nX = spaced \nTerminal=true\n\n[Other]\nA=1\n",
        )
        .unwrap();
        let g = kf.group("Desktop Entry").unwrap();
        assert_eq!(g.string("Name").unwrap(), "Files");
        let de_at = Locale::parse("de_AT.UTF-8").unwrap();
        let de_ch = Locale::parse("de_CH").unwrap();
        let fr = Locale::parse("fr_FR").unwrap();
        assert_eq!(g.localized("Name", Some(&de_at)).unwrap(), "Dateien AT");
        assert_eq!(g.localized("Name", Some(&de_ch)).unwrap(), "Dateien");
        assert_eq!(g.localized("Name", Some(&fr)).unwrap(), "Files");
        assert_eq!(g.list("Keywords").unwrap(), vec!["a", "b;c", "d"]);
        assert_eq!(g.string("X").unwrap(), "spaced ");
        assert_eq!(g.boolean("Terminal"), Some(true));
        assert_eq!(kf.group("Other").unwrap().raw("A"), Some("1"));
    }

    #[test]
    fn escapes() {
        assert_eq!(unescape_value(r"a\sb\nc\td\\e\;f"), "a b\nc\td\\e\\;f");
        assert_eq!(unescape_value(escape_value(" x\\y\n").as_str()), " x\\y\n");
    }

    #[test]
    fn broken_files() {
        assert_eq!(
            KeyFile::parse_bytes(b"[A]\nName=\xff\n"),
            Err(KeyFileError::NotUtf8)
        );
        assert_eq!(
            KeyFile::parse("A=1\n"),
            Err(KeyFileError::KeyOutsideGroup(1))
        );
        assert_eq!(
            KeyFile::parse("[A]\njunk\n"),
            Err(KeyFileError::InvalidLine(2))
        );
        assert_eq!(KeyFile::parse("[A\n"), Err(KeyFileError::InvalidLine(1)));
        assert_eq!(
            KeyFile::parse("[A]\nK[de=1\n"),
            Err(KeyFileError::InvalidLine(2))
        );
    }

    #[test]
    fn duplicate_groups_merge_and_roundtrip() {
        let mut kf = KeyFile::parse("# c\n[A]\nx=1\n[B]\ny=2\n[A]\nx=3\n").unwrap();
        assert_eq!(kf.group("A").unwrap().raw("x"), Some("3"));
        kf.group_mut("B").set_list("L", &["p;q".into(), "r".into()]);
        kf.group_mut("C").set_string("k", "v");
        kf.group_mut("A").remove("x");
        let text = kf.to_string();
        let again = KeyFile::parse(&text).unwrap();
        assert_eq!(
            again.group("B").unwrap().list("L").unwrap(),
            vec!["p;q", "r"]
        );
        assert!(again.group("A").unwrap().is_empty());
        assert!(text.starts_with("# c\n[A]\n"));
    }
}
