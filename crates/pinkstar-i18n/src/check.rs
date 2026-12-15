// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Keeps the source texts and the English catalog of a program in step.
//!
//! A test of the program calls [`assert_complete`] with its `src`
//! directory and its catalog. The helper collects every text literal that
//! is handed to `tr`, `trf`, `trn`, `mark` or the macros `tr!` and `trn!`
//! and fails when one has no catalog entry, when the catalog holds entries
//! no source text uses, or when an entry lost a placeholder.

use std::collections::BTreeSet;
use std::path::Path;

/// The functions and macros whose first literal is a key.
const CALLS: [&str; 4] = ["tr", "trf", "trn", "mark"];

/// A text found in the source.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Found {
    /// The German text, the key of the catalog.
    pub key: String,
    /// The plural, for `trn`.
    pub plural: Option<String>,
}

fn is_ident(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Reads a string literal that starts at the opening quote; returns the
/// text and the rest after the closing quote.
fn literal(source: &str) -> Option<(String, &str)> {
    let mut chars = source.strip_prefix('"')?.char_indices();
    let body = &source[1..];
    let mut out = String::new();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return Some((out, &body[i + 1..])),
            '\\' => match chars.next()?.1 {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                '0' => out.push('\0'),
                '\\' => out.push('\\'),
                '"' => out.push('"'),
                '\'' => out.push('\''),
                'u' => {
                    let mut hex = String::new();
                    if chars.next()?.1 != '{' {
                        return None;
                    }
                    for (_, h) in chars.by_ref() {
                        if h == '}' {
                            break;
                        }
                        hex.push(h);
                    }
                    out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
                }
                // A backslash before the line end swallows the break and
                // the indentation of the next line.
                '\n' => {
                    let rest = &body[chars.clone().next().map_or(body.len(), |(j, _)| j)..];
                    let skip = rest.len() - rest.trim_start().len();
                    let mut skipped = 0;
                    while skipped < skip {
                        skipped += chars.next()?.1.len_utf8();
                    }
                }
                _ => return None,
            },
            c => out.push(c),
        }
    }
    None
}

/// Skips whitespace and `//` comments.
fn skip_space(mut s: &str) -> &str {
    loop {
        s = s.trim_start();
        match s.strip_prefix("//") {
            Some(comment) => s = comment.split_once('\n').map_or("", |(_, rest)| rest),
            None => return s,
        }
    }
}

/// Every text of `source` that goes through a translation call.
pub fn collect(source: &str) -> Vec<Found> {
    let mut out = Vec::new();
    for name in CALLS {
        let mut rest = source;
        let mut before = ' ';
        while let Some(at) = rest.find(name) {
            let prev = rest[..at].chars().next_back().unwrap_or(before);
            let after = &rest[at + name.len()..];
            before = name.chars().next_back().unwrap_or(' ');
            rest = after;
            // `b.mark(…)` and other methods of the same name are not ours.
            if is_ident(prev) || prev == '.' {
                continue;
            }
            let call = after.strip_prefix('!').unwrap_or(after);
            let Some(args) = call.strip_prefix('(') else {
                continue;
            };
            let Some((key, tail)) = literal(skip_space(args)) else {
                continue;
            };
            let plural = (name == "trn")
                .then(|| skip_space(tail).strip_prefix(','))
                .flatten()
                .and_then(|t| literal(skip_space(t)))
                .map(|(p, _)| p);
            out.push(Found { key, plural });
        }
    }
    out
}

fn walk(dir: &Path, out: &mut Vec<Found>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            walk(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.extend(collect(&std::fs::read_to_string(&path)?));
        }
    }
    Ok(())
}

/// The `{name}` placeholders of a text.
pub fn placeholders(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        rest = &rest[start + 1..];
        if let Some(end) = rest.find('}') {
            let name = &rest[..end];
            if !name.is_empty() && name.chars().all(is_ident) {
                out.insert(name.to_owned());
            }
        }
    }
    out
}

/// What is wrong between the texts under `src_dir` and `catalog`; empty
/// when they agree.
pub fn problems(src_dir: &Path, catalog: &str) -> Vec<String> {
    let mut found = Vec::new();
    if let Err(e) = walk(src_dir, &mut found) {
        return vec![format!("{}: {e}", src_dir.display())];
    }
    let entries = match crate::parse_catalog(catalog) {
        Ok(e) => e,
        Err(e) => return vec![format!("catalog: {e}")],
    };
    found.sort();
    found.dedup();
    let mut out = Vec::new();
    let keys: BTreeSet<&str> = found.iter().map(|f| f.key.as_str()).collect();
    for f in &found {
        let Some((_, forms)) = entries.iter().find(|(k, _)| *k == f.key) else {
            out.push(format!("missing in the catalog: {:?}", f.key));
            continue;
        };
        if f.plural.is_some() && forms.one == forms.other {
            out.push(format!("needs the forms one and other: {:?}", f.key));
        }
        let mut want = placeholders(&f.key);
        if let Some(p) = &f.plural {
            want.extend(placeholders(p));
        }
        for text in [&forms.one, &forms.other] {
            let have = placeholders(text);
            // A singular may spell the count out ("one file").
            let relaxed = f.plural.is_some() && std::ptr::eq(text, &forms.one);
            for name in &want {
                if !have.contains(name) && !(relaxed && name == "n") {
                    out.push(format!("{:?}: the translation lost {{{name}}}", f.key));
                }
            }
            for name in &have {
                if !want.contains(name) {
                    out.push(format!("{:?}: the translation invents {{{name}}}", f.key));
                }
            }
        }
        if forms.one.trim().is_empty() || forms.other.trim().is_empty() {
            out.push(format!("empty translation: {:?}", f.key));
        }
    }
    for (key, _) in &entries {
        if !keys.contains(key.as_str()) {
            out.push(format!("orphan in the catalog: {key:?}"));
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Fails the calling test with the full list of [`problems`].
///
/// ```no_run
/// let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
/// pinkstar_i18n::check::assert_complete(&src, "\"Hallo\" = \"Hello\"\n");
/// ```
pub fn assert_complete(src_dir: &Path, catalog: &str) {
    let list = problems(src_dir, catalog);
    assert!(
        list.is_empty(),
        "{} translation problem(s):\n{}",
        list.len(),
        list.join("\n")
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(source: &str) -> Vec<String> {
        collect(source).into_iter().map(|f| f.key).collect()
    }

    #[test]
    fn calls_and_macros_are_found() {
        let src = r#"
            let a = tr("Hintergrund");
            let b = tr!("{name} wird gelöscht", name = n);
            let c = pinkstar_i18n::trf("Noch {n} s", &[("n", &3)]);
            const M: &str = mark("Einfarbig");
            let d = tr(
                // long texts move to their own line
                "Ein \"Zitat\" mit \\ und \u{e4}",
            );
        "#;
        let mut k = keys(src);
        k.sort();
        assert_eq!(
            k,
            vec![
                "Ein \"Zitat\" mit \\ und ä",
                "Einfarbig",
                "Hintergrund",
                "Noch {n} s",
                "{name} wird gelöscht",
            ]
        );
    }

    #[test]
    fn other_identifiers_and_variables_are_skipped() {
        let src = r#"
            let a = str("nein"); let b = tr(variable); let c = attr("x");
            let d = pattr!("y"); let e = self.tr; mark_done("z");
            builder.mark("kein.text", row); x.tr("auch nicht");
        "#;
        assert!(keys(src).is_empty());
    }

    #[test]
    fn plural_calls_carry_both_forms() {
        let src =
            "trn!(\"{n} Gerät\", \"{n} Geräte\", count); trn(\n\"{n} Tag\",\n\"{n} Tage\", 2, &[])";
        let found = collect(src);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].plural.as_deref(), Some("{n} Geräte"));
        assert_eq!(found[1].key, "{n} Tag");
        assert_eq!(found[1].plural.as_deref(), Some("{n} Tage"));
    }

    #[test]
    fn line_continuations_join_the_text() {
        let src = "tr(\"Eins \\\n            zwei\")";
        assert_eq!(keys(src), vec!["Eins zwei"]);
    }

    #[test]
    fn placeholders_are_listed() {
        let p = placeholders("{n} von {gesamt} { } {a-b}");
        assert_eq!(p.into_iter().collect::<Vec<_>>(), vec!["gesamt", "n"]);
    }

    fn dir_with(source: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let sub = dir.path().join("ui");
        std::fs::create_dir(&sub).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(sub.join("page.rs"), source).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(dir.path().join("notes.txt"), "tr(\"kein Quelltext\")")
            .unwrap_or_else(|e| panic!("{e}"));
        dir
    }

    #[test]
    fn complete_catalogs_pass() {
        let dir = dir_with(
            "tr(\"Ton\"); trn!(\"{n} Gerät\", \"{n} Geräte\", n); tr!(\"Mit {x}\", x = 1);",
        );
        let catalog = "\"Ton\" = \"Sound\"\n\"{n} Gerät\" = { one = \"one device\", other = \"{n} devices\" }\n\"Mit {x}\" = \"With {x}\"\n";
        assert_eq!(problems(dir.path(), catalog), Vec::<String>::new());
        assert_complete(dir.path(), catalog);
    }

    #[test]
    fn gaps_orphans_and_lost_placeholders_are_reported() {
        let dir = dir_with("tr(\"Ton\"); tr(\"Bild\"); trn!(\"{n} Tag\", \"{n} Tage\", n); tr!(\"Mit {x}\", x = 1);");
        let catalog = "\"Ton\" = \"\"\n\"Alt\" = \"Old\"\n\"{n} Tag\" = \"{n} days\"\n\"Mit {x}\" = \"With {y}\"\n";
        let p = problems(dir.path(), catalog);
        assert!(
            p.iter().any(|l| l == "missing in the catalog: \"Bild\""),
            "{p:?}"
        );
        assert!(
            p.iter().any(|l| l == "orphan in the catalog: \"Alt\""),
            "{p:?}"
        );
        assert!(p.iter().any(|l| l == "empty translation: \"Ton\""), "{p:?}");
        assert!(p.iter().any(|l| l.contains("needs the forms")), "{p:?}");
        assert!(p.iter().any(|l| l.contains("lost {x}")), "{p:?}");
        assert!(p.iter().any(|l| l.contains("invents {y}")), "{p:?}");
        assert!(problems(dir.path(), "broken")
            .iter()
            .any(|l| l.starts_with("catalog:")));
        assert!(!problems(&dir.path().join("fehlt"), "").is_empty());
    }
}
