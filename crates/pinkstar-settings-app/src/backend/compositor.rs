// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The parts of `compositor.toml` this application edits: `[keys]` and
//! `[[output]]`. Edits go through [`Document`] line by line, so comments
//! and everything else of the hand written file stay. The compositor
//! watches the file and reloads it by itself.

use crate::model::display::Output;
use crate::model::shortcuts::{Combo, Edit};
use crate::model::tomledit::Document;

/// Version line for a file this application creates; without it the
/// compositor would treat the file as an old one and migrate it.
const NEW_FILE: &str = "version = 2\n";

/// The `[keys]` table as written: `(combination, action)` pairs.
pub fn keys(text: &str) -> Vec<(String, String)> {
    Document::parse(text)
        .entries("keys")
        .into_iter()
        .filter_map(|e| e.value.as_str().map(|v| (e.key, v.to_owned())))
        .collect()
}

fn document(text: &str) -> Document {
    if text.trim().is_empty() {
        Document::parse(NEW_FILE)
    } else {
        Document::parse(text)
    }
}

/// `text` with the edits of the shortcut model applied; a line is found
/// by the meaning of its combination, however it was spelled.
pub fn apply_key_edits(text: &str, edits: &[Edit]) -> String {
    let mut doc = document(text);
    for e in edits {
        let same = |k: &str| Combo::parse(k).is_ok_and(|c| c == e.combo);
        match &e.value {
            Some(v) => doc.set_where(
                "keys",
                same,
                &e.combo.to_config(),
                &toml::Value::String(v.clone()),
            ),
            None => {
                doc.remove_where("keys", same);
            }
        }
    }
    doc.to_text()
}

/// Size of the pointer the compositor uses when the file says nothing.
pub const DEFAULT_CURSOR_SIZE: u32 = 24;

/// `[cursor] size` of the file.
pub fn cursor_size(text: &str) -> u32 {
    Document::parse(text)
        .get("cursor", "size")
        .and_then(|v| v.as_integer())
        .and_then(|n| u32::try_from(n).ok())
        .filter(|n| *n > 0)
        .unwrap_or(DEFAULT_CURSOR_SIZE)
}

/// `text` with `[cursor] size` set.
pub fn set_cursor_size(text: &str, size: u32) -> String {
    let mut doc = document(text);
    doc.set("cursor", "size", &toml::Value::Integer(i64::from(size)));
    doc.to_text()
}

/// `text` with scale and position of every output stored in its
/// `[[output]]` element.
pub fn write_outputs(text: &str, outputs: &[Output]) -> String {
    let mut doc = document(text);
    for o in outputs {
        doc.set_in_array(
            "output",
            "name",
            &toml::Value::String(o.name.clone()),
            &[
                ("scale", toml::Value::Float(o.scale)),
                ("x", toml::Value::Integer(i64::from(o.x))),
                ("y", toml::Value::Integer(i64::from(o.y))),
            ],
        );
    }
    doc.to_text()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cursor_size_is_read_and_written_in_place() {
        let text = "version = 2\n\n[cursor]\n# Thema\ntheme = \"\"\nsize = 24\n\n[keys]\n\"Super+t\" = \"terminal\"\n";
        assert_eq!(cursor_size(text), 24);
        assert_eq!(cursor_size(""), DEFAULT_CURSOR_SIZE);
        assert_eq!(cursor_size("[cursor]\nsize = -3\n"), DEFAULT_CURSOR_SIZE);
        let out = set_cursor_size(text, 48);
        assert_eq!(cursor_size(&out), 48);
        assert!(out.contains("# Thema\ntheme = \"\"\nsize = 48\n"));
        assert!(out.contains("\"Super+t\" = \"terminal\""));
        assert_eq!(cursor_size(&set_cursor_size("", 32)), 32);
    }
    use crate::model::shortcuts;

    fn output(name: &str, x: i32, scale: f64) -> Output {
        Output {
            name: name.to_owned(),
            description: String::new(),
            x,
            y: 0,
            width: 1920,
            height: 1080,
            scale,
            refresh_mhz: 60_000,
        }
    }

    #[test]
    fn reads_the_key_table() {
        let text = "version = 2\n[keys]\n\"Super+q\" = \"close\"\n# note\n\"Super+t\" = \"none\"\n";
        assert_eq!(
            keys(text),
            vec![
                ("Super+q".to_owned(), "close".to_owned()),
                ("Super+t".to_owned(), "none".to_owned())
            ]
        );
        assert!(keys("").is_empty());
    }

    #[test]
    fn key_edits_keep_comments_and_spelling_of_others() {
        let text =
            "version = 2\n# mine\n[keys]\n\"super+Q\" = \"close\"\n\"Super+e\" = \"spawn files\"\n";
        let combo = Combo::parse("Super+Q").unwrap_or_else(|e| panic!("{e}"));
        let out = apply_key_edits(
            text,
            &[shortcuts::Edit {
                combo: combo.clone(),
                value: Some("maximize".to_owned()),
            }],
        );
        assert!(out.contains("# mine\n"));
        assert!(out.contains("\"Super+e\" = \"spawn files\""));
        assert_eq!(keys(&out).len(), 2);
        assert!(keys(&out).iter().any(|(_, a)| a == "maximize"));
        let out = apply_key_edits(&out, &[shortcuts::Edit { combo, value: None }]);
        assert_eq!(
            keys(&out),
            vec![("Super+e".to_owned(), "spawn files".to_owned())]
        );
    }

    #[test]
    fn a_new_file_gets_the_version() {
        let combo = Combo::parse("Super+x").unwrap_or_else(|e| panic!("{e}"));
        let out = apply_key_edits(
            "",
            &[shortcuts::Edit {
                combo,
                value: Some("none".to_owned()),
            }],
        );
        assert!(out.starts_with("version = 2\n"));
        let parsed: toml::Table = out.parse().unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            parsed.get("version").and_then(toml::Value::as_integer),
            Some(2)
        );
    }

    #[test]
    fn outputs_are_updated_in_place() {
        let text = "version = 2\n\n[[output]]\nname = \"B-1\"\nscale = 2.0 # retina\n";
        let out = write_outputs(text, &[output("A-1", 0, 1.0), output("B-1", 1920, 1.5)]);
        let parsed: toml::Table = out.parse().unwrap_or_else(|e| panic!("{e}"));
        let arr = parsed
            .get("output")
            .and_then(toml::Value::as_array)
            .cloned()
            .unwrap_or_default();
        assert_eq!(arr.len(), 2);
        let b = arr
            .iter()
            .find(|o| o.get("name").and_then(toml::Value::as_str) == Some("B-1"))
            .cloned()
            .unwrap_or(toml::Value::Boolean(false));
        assert_eq!(b.get("scale").and_then(toml::Value::as_float), Some(1.5));
        assert_eq!(b.get("x").and_then(toml::Value::as_integer), Some(1920));
        let again = write_outputs(&out, &[output("A-1", 0, 1.0), output("B-1", 1920, 1.5)]);
        assert_eq!(again, out);
    }
}
