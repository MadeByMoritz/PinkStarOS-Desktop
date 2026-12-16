// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Descriptions of MIME types ("PNG-Bild", "Ordner") from the
//! shared-mime-info package files.
//!
//! Each `mime/<media>/<subtype>.xml` carries the translated `<comment>`
//! elements. Only the few types a folder shows are ever read, so they are
//! looked up lazily and cached instead of parsing the whole database.

use crate::text;
use pinkstar_i18n::{language, Language};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

/// Lazily filled cache of descriptions.
pub struct MimeText {
    dirs: Vec<PathBuf>,
    cache: HashMap<String, Arc<str>>,
    /// The language the cache is in.
    language: Language,
}

impl MimeText {
    /// Looks in `<dir>/mime` for each data directory, most important first.
    pub fn new(data_dirs: Vec<PathBuf>) -> Self {
        Self {
            dirs: data_dirs.into_iter().map(|d| d.join("mime")).collect(),
            cache: HashMap::new(),
            language: language(),
        }
    }

    /// The description of `mime`, or the type itself when no
    /// package describes it.
    pub fn describe(&mut self, mime: &str) -> Arc<str> {
        if self.language != language() {
            self.language = language();
            self.cache.clear();
        }
        if let Some(d) = self.cache.get(mime) {
            return d.clone();
        }
        let text = self.read(mime).unwrap_or_else(|| fallback(mime));
        let text: Arc<str> = Arc::from(text);
        self.cache.insert(mime.to_owned(), text.clone());
        text
    }

    fn read(&self, mime: &str) -> Option<String> {
        // A type name never contains path separators beyond the one
        // between media and subtype; anything else is not a type.
        if mime.contains("..") || mime.matches('/').count() != 1 {
            return None;
        }
        self.dirs.iter().find_map(|d| {
            let xml = std::fs::read_to_string(d.join(format!("{mime}.xml"))).ok()?;
            comment(&xml, self.language.code())
        })
    }
}

/// Short words for types no package describes.
fn fallback(mime: &str) -> String {
    match mime {
        "inode/directory" => text::folder().to_owned(),
        "inode/symlink" => text::broken_link().to_owned(),
        "application/octet-stream" => text::unknown_kind().to_owned(),
        _ => mime.to_owned(),
    }
}

/// The `<comment>` for `lang`, else the untranslated one.
fn comment(xml: &str, lang: &str) -> Option<String> {
    let mut plain = None;
    let mut rest = xml;
    while let Some(start) = rest.find("<comment") {
        let after = &rest[start + "<comment".len()..];
        let close = after.find('>')?;
        let attrs = &after[..close];
        let body_start = &after[close + 1..];
        let end = body_start.find("</comment>")?;
        let body = unescape(body_start[..end].trim());
        rest = &body_start[end..];
        if attrs.trim().is_empty() {
            plain.get_or_insert(body);
        } else if attr(attrs, "xml:lang") == Some(lang) {
            return Some(body);
        }
    }
    plain
}

fn attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let at = attrs.find(name)?;
    let rest = attrs[at + name.len()..].trim_start().strip_prefix('=')?;
    let rest = rest.trim_start();
    let quote = rest.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let rest = &rest[1..];
    rest.find(quote).map(|e| &rest[..e])
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<mime-type xmlns="http://www.freedesktop.org/standards/shared-mime-info" type="image/png">
  <comment>PNG image</comment>
  <comment xml:lang="da">PNG-billede</comment>
  <comment xml:lang="de">PNG-Bild</comment>
  <comment xml:lang="fr">image PNG</comment>
</mime-type>"#;

    #[test]
    fn picks_the_german_comment() {
        assert_eq!(comment(PNG, "de").as_deref(), Some("PNG-Bild"));
        assert_eq!(comment(PNG, "xx").as_deref(), Some("PNG image"));
        assert_eq!(comment("<x/>", "de"), None);
    }

    #[test]
    fn decodes_entities() {
        let xml = r#"<comment xml:lang='de'>Text &amp; &quot;mehr&quot;</comment>"#;
        assert_eq!(comment(xml, "de").as_deref(), Some("Text & \"mehr\""));
    }

    #[test]
    fn reads_package_files_and_caches() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let image = dir.path().join("mime/image");
        std::fs::create_dir_all(&image).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(image.join("png.xml"), PNG).unwrap_or_else(|e| panic!("{e}"));
        let mut t = MimeText::new(vec![dir.path().to_path_buf()]);
        assert_eq!(&*t.describe("image/png"), "PNG-Bild");
        std::fs::remove_file(image.join("png.xml")).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(&*t.describe("image/png"), "PNG-Bild");
        assert_eq!(&*t.describe("inode/directory"), "Ordner");
        assert_eq!(&*t.describe("image/x-unknown"), "image/x-unknown");
        assert_eq!(&*t.describe("../../etc/passwd"), "../../etc/passwd");
    }
}
