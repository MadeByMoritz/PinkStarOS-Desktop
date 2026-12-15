// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The system locale as `org.freedesktop.locale1` keeps it: a list of
//! `NAME=value` assignments. Language (`LANG`) and regional formats (the
//! `LC_*` categories for dates, numbers, money, units and paper) are
//! chosen separately here, as users think of them.

use pinkstar_i18n::mark;
use pinkstar_settings::Language;

/// The categories that make up "formats".
pub const FORMAT_KEYS: [&str; 5] = [
    "LC_TIME",
    "LC_NUMERIC",
    "LC_MONETARY",
    "LC_MEASUREMENT",
    "LC_PAPER",
];

/// A region whose conventions can be chosen: locale code and German name.
pub const REGIONS: [(&str, &str); 6] = [
    ("de_DE", mark("Deutschland")),
    ("de_AT", mark("Österreich")),
    ("de_CH", mark("Schweiz")),
    ("en_US", mark("Vereinigte Staaten")),
    ("en_GB", mark("Vereinigtes Königreich")),
    ("en_IE", mark("Irland")),
];

/// The full locale name of a code such as `de_DE`.
pub fn locale_name(code: &str) -> String {
    format!("{code}.UTF-8")
}

/// The locale the system gets for a language of the desktop; `None` for
/// "follow the system", which leaves the system as it is.
pub fn system_locale(language: Language) -> Option<&'static str> {
    match language {
        Language::System => None,
        Language::De => Some("de_DE"),
        Language::En => Some("en_US"),
    }
}

fn value<'a>(entries: &'a [String], key: &str) -> Option<&'a str> {
    entries
        .iter()
        .filter_map(|e| e.split_once('='))
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v)
        .filter(|v| !v.is_empty())
}

/// `de_DE.UTF-8`, `de_DE.utf8` and `de_DE@euro` all name the code `de_DE`.
pub fn code_of(locale: &str) -> &str {
    locale.split(['.', '@']).next().unwrap_or(locale)
}

/// The code behind `LANG`.
pub fn language_code(entries: &[String]) -> Option<&str> {
    value(entries, "LANG").map(code_of)
}

/// The code the formats follow: `LC_TIME`, or `LANG` when no category is
/// set on its own.
pub fn formats_code(entries: &[String]) -> Option<&str> {
    value(entries, "LC_TIME")
        .or_else(|| value(entries, "LANG"))
        .map(code_of)
}

/// The index of `code` in [`REGIONS`].
pub fn region_index(code: &str) -> Option<usize> {
    REGIONS.iter().position(|(c, _)| *c == code)
}

/// `entries` with a new language and/or new formats. Assignments this
/// page does not manage (`LC_COLLATE`, `LANGUAGE`, …) stay as they are;
/// format categories equal to the language are left out, as `LANG` covers
/// them.
pub fn assign(entries: &[String], language: Option<&str>, formats: Option<&str>) -> Vec<String> {
    let lang = language
        .map(locale_name)
        .or_else(|| value(entries, "LANG").map(str::to_owned));
    let fmt = formats
        .map(locale_name)
        .or_else(|| value(entries, "LC_TIME").map(str::to_owned));
    let mut out = Vec::new();
    if let Some(l) = &lang {
        out.push(format!("LANG={l}"));
    }
    for e in entries {
        let key = e.split_once('=').map_or(e.as_str(), |(k, _)| k);
        if key != "LANG" && !FORMAT_KEYS.contains(&key) {
            out.push(e.clone());
        }
    }
    if let Some(f) = fmt.filter(|f| Some(f) != lang.as_ref()) {
        out.extend(FORMAT_KEYS.iter().map(|k| format!("{k}={f}")));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn codes_are_read_from_any_spelling() {
        assert_eq!(code_of("de_DE.UTF-8"), "de_DE");
        assert_eq!(code_of("de_DE@euro"), "de_DE");
        assert_eq!(code_of("C"), "C");
        let e = list(&["LANG=en_US.UTF-8", "LC_TIME=de_DE.utf8"]);
        assert_eq!(language_code(&e), Some("en_US"));
        assert_eq!(formats_code(&e), Some("de_DE"));
        assert_eq!(formats_code(&list(&["LANG=de_AT.UTF-8"])), Some("de_AT"));
        assert_eq!(language_code(&list(&["LANG="])), None);
        assert_eq!(region_index("de_CH"), Some(2));
        assert_eq!(region_index("fr_FR"), None);
    }

    #[test]
    fn language_changes_keep_formats_and_foreign_entries() {
        let e = list(&["LANG=de_DE.UTF-8", "LC_COLLATE=C"]);
        // The formats followed LANG; they do so after the change as well.
        assert_eq!(
            assign(&e, Some("en_US"), None),
            list(&["LANG=en_US.UTF-8", "LC_COLLATE=C"])
        );
        let e = list(&[
            "LANG=de_DE.UTF-8",
            "LC_TIME=de_CH.UTF-8",
            "LC_PAPER=de_CH.UTF-8",
        ]);
        let out = assign(&e, Some("en_US"), None);
        assert_eq!(out[0], "LANG=en_US.UTF-8");
        assert_eq!(out.len(), 1 + FORMAT_KEYS.len());
        assert!(out.contains(&"LC_MONETARY=de_CH.UTF-8".to_owned()));
    }

    #[test]
    fn formats_equal_to_the_language_are_not_written() {
        let e = list(&["LANG=en_US.UTF-8", "LC_TIME=de_DE.UTF-8"]);
        assert_eq!(assign(&e, None, Some("en_US")), list(&["LANG=en_US.UTF-8"]));
        let out = assign(&e, None, Some("en_GB"));
        assert!(out.contains(&"LC_MEASUREMENT=en_GB.UTF-8".to_owned()));
        // Nothing known yet: only what was chosen is written.
        assert_eq!(
            assign(&[], Some("de_DE"), None),
            list(&["LANG=de_DE.UTF-8"])
        );
        assert_eq!(assign(&[], None, None), Vec::<String>::new());
    }

    #[test]
    fn desktop_languages_map_to_system_locales() {
        assert_eq!(system_locale(Language::System), None);
        assert_eq!(system_locale(Language::De), Some("de_DE"));
        assert_eq!(system_locale(Language::En), Some("en_US"));
    }
}
