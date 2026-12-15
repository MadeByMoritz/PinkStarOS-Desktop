// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Keyboard layouts and variants from the XKB rules list.

use std::path::Path;

use pinkstar_i18n::{mark, tr};

/// Where xkeyboard-config lists its layouts.
pub const RULES_LIST: &str = "/usr/share/X11/xkb/rules/evdev.lst";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub name: String,
    pub description: String,
    /// `(name, description)` of the variants.
    pub variants: Vec<(String, String)>,
}

/// German names of the layouts people here use most; the rules list only
/// has English ones.
const GERMAN: &[(&str, &str)] = &[
    ("de", mark("Deutsch")),
    ("at", mark("Deutsch (Österreich)")),
    ("ch", mark("Deutsch (Schweiz)")),
    ("us", mark("Englisch (USA)")),
    ("gb", mark("Englisch (Großbritannien)")),
    ("fr", mark("Französisch")),
    ("be", mark("Belgisch")),
    ("nl", mark("Niederländisch")),
    ("es", mark("Spanisch")),
    ("pt", mark("Portugiesisch")),
    ("it", mark("Italienisch")),
    ("pl", mark("Polnisch")),
    ("cz", mark("Tschechisch")),
    ("sk", mark("Slowakisch")),
    ("hu", mark("Ungarisch")),
    ("dk", mark("Dänisch")),
    ("se", mark("Schwedisch")),
    ("no", mark("Norwegisch")),
    ("fi", mark("Finnisch")),
    ("tr", mark("Türkisch")),
    ("gr", mark("Griechisch")),
    ("ru", mark("Russisch")),
    ("ua", mark("Ukrainisch")),
    ("jp", mark("Japanisch")),
];

/// Parse the `! layout` and `! variant` sections of a rules list.
pub fn parse(text: &str) -> Vec<Layout> {
    let mut layouts: Vec<Layout> = Vec::new();
    let mut section = "";
    for line in text.lines() {
        if let Some(name) = line.strip_prefix("! ") {
            section = name.trim();
            continue;
        }
        let t = line.trim();
        let Some((name, rest)) = t.split_once(char::is_whitespace) else {
            continue;
        };
        let rest = rest.trim();
        match section {
            "layout" => layouts.push(Layout {
                name: name.to_owned(),
                description: rest.to_owned(),
                variants: Vec::new(),
            }),
            "variant" => {
                let Some((layout, desc)) = rest.split_once(':') else {
                    continue;
                };
                if let Some(l) = layouts.iter_mut().find(|l| l.name == layout.trim()) {
                    l.variants.push((name.to_owned(), desc.trim().to_owned()));
                }
            }
            _ => {}
        }
    }
    for l in &mut layouts {
        if let Some((_, de)) = GERMAN.iter().find(|(n, _)| *n == l.name) {
            l.description = tr(de).to_owned();
        }
    }
    layouts.sort_by_key(|l| l.description.to_lowercase());
    layouts
}

/// The layouts of this system; the German names alone when the rules list
/// is missing.
pub fn load(path: &Path) -> Vec<Layout> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text),
        Err(_) => fallback(),
    }
}

pub fn fallback() -> Vec<Layout> {
    let mut v: Vec<Layout> = GERMAN
        .iter()
        .map(|(n, d)| Layout {
            name: (*n).to_owned(),
            description: tr(d).to_owned(),
            variants: Vec::new(),
        })
        .collect();
    if let Some(de) = v.iter_mut().find(|l| l.name == "de") {
        de.variants = vec![
            (
                "nodeadkeys".into(),
                tr("Deutsch (ohne Akzenttasten)").into(),
            ),
            ("neo".into(), tr("Deutsch (Neo 2)").into()),
            ("mac".into(), tr("Deutsch (Macintosh)").into()),
        ];
    }
    v.sort_by(|a, b| a.description.cmp(&b.description));
    v
}

/// Description of layout `name`, the name itself when unknown.
pub fn describe(layouts: &[Layout], name: &str, variant: &str) -> String {
    let Some(l) = layouts.iter().find(|l| l.name == name) else {
        return name.to_owned();
    };
    if variant.is_empty() {
        return l.description.clone();
    }
    l.variants.iter().find(|(v, _)| v == variant).map_or_else(
        || format!("{} ({variant})", l.description),
        |(_, d)| d.clone(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "\
! model
  pc105           Generic 105-key PC
! layout
  us              English (US)
  de              German
  ara             Arabic
! variant
  nodeadkeys      de: German (no dead keys)
  intl            us: English (US, intl., with dead keys)
  broken          without colon
! option
  grp             Switching to another layout
";

    #[test]
    fn parses_layouts_and_variants() {
        let l = parse(LIST);
        let names: Vec<&str> = l.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["ara", "de", "us"]);
        let de = &l[1];
        assert_eq!(de.description, "Deutsch");
        assert_eq!(
            de.variants,
            [("nodeadkeys".to_owned(), "German (no dead keys)".to_owned())]
        );
        assert_eq!(l[2].description, "Englisch (USA)");
        assert_eq!(l[0].description, "Arabic");
    }

    #[test]
    fn describes_layouts_with_variants() {
        let l = parse(LIST);
        assert_eq!(describe(&l, "de", ""), "Deutsch");
        assert_eq!(describe(&l, "de", "nodeadkeys"), "German (no dead keys)");
        assert_eq!(describe(&l, "de", "neo"), "Deutsch (neo)");
        assert_eq!(describe(&l, "xx", ""), "xx");
    }

    #[test]
    fn falls_back_without_the_list() {
        let l = load(Path::new("/nonexistent/evdev.lst"));
        assert!(l.iter().any(|l| l.name == "de" && !l.variants.is_empty()));
        assert!(l.len() > 10);
    }
}
