// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Translations of the PinkStarOS desktop.
//!
//! The programs are written in German; the German text in the source is the
//! key of a translation. Every program embeds one English catalog, a TOML
//! file of the form `"Deutscher Text" = "English text"`, and registers it
//! once with [`add_catalog`]. [`tr`] then returns the text in the current
//! language: the key itself for German, the catalog entry for English, and
//! the key again when an entry is missing, so nothing ever shows up empty.
//!
//! The language comes from `desktop.toml` (`[locale] language`, one of
//! `"system"`, `"de"`, `"en"`); [`resolve`] turns that value into a
//! [`Language`] and [`set_language`] switches at run time. Programs that
//! follow the settings watcher call both again when the file changes and
//! rebuild their texts.
//!
//! [`check`] holds the test helper that keeps source and catalog in step.

pub mod check;
mod plural;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{PoisonError, RwLock};

pub use plural::Forms;

/// A language the desktop speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Language {
    /// The language of the source texts.
    German,
    English,
}

impl Language {
    /// The code used in `desktop.toml` and in locale names.
    pub fn code(self) -> &'static str {
        match self {
            Language::German => "de",
            Language::English => "en",
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

/// English entries by German key. The texts live as long as the process,
/// which lets [`tr`] hand out `&'static str` without copying.
static ENGLISH: RwLock<Option<HashMap<&'static str, Forms>>> = RwLock::new(None);

/// The language [`tr`] answers in.
pub fn language() -> Language {
    match CURRENT.load(Ordering::Relaxed) {
        1 => Language::English,
        _ => Language::German,
    }
}

/// Switch the language of this process. Texts already handed out keep
/// their language; the caller rebuilds what is on screen.
pub fn set_language(language: Language) {
    let n = match language {
        Language::German => 0,
        Language::English => 1,
    };
    CURRENT.store(n, Ordering::Relaxed);
}

/// The language for a `language` setting.
///
/// `"de"` and `"en"` are taken as they are. Everything else counts as
/// `"system"` and follows `LC_ALL`, `LC_MESSAGES` and `LANG` in the order
/// POSIX gives them: a German locale means German, any other locale
/// English, and no locale at all the source language.
pub fn resolve(setting: &str, env: impl Fn(&str) -> Option<String>) -> Language {
    match setting.trim().to_ascii_lowercase().as_str() {
        "de" => return Language::German,
        "en" => return Language::English,
        _ => {}
    }
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(env)
        .find(|v| !v.trim().is_empty());
    match locale {
        None => Language::German,
        Some(l) if l.trim().to_ascii_lowercase().starts_with("de") => Language::German,
        Some(_) => Language::English,
    }
}

/// [`resolve`] with the environment of this process.
pub fn resolve_from_env(setting: &str) -> Language {
    resolve(setting, |name| std::env::var(name).ok())
}

/// Register an English catalog, usually
/// `include_str!("../i18n/en.toml")`. Several catalogs add up (a program
/// and a library it uses); a broken catalog is logged and skipped, the
/// program then simply stays German.
pub fn add_catalog(text: &str) {
    let entries = match parse_catalog(text) {
        Ok(e) => e,
        Err(e) => {
            tracing::warn!("translation catalog ignored: {e}");
            return;
        }
    };
    let mut guard = ENGLISH.write().unwrap_or_else(PoisonError::into_inner);
    let map = guard.get_or_insert_with(HashMap::new);
    for (key, forms) in entries {
        // Leaked on purpose: catalogs are registered once per process and
        // their texts are referenced from widgets for its whole life.
        map.insert(Box::leak(key.into_boxed_str()), forms.leak());
    }
}

/// Entries of a catalog text: plain strings, or `{ one = "…", other = "…" }`
/// for texts with a count.
pub fn parse_catalog(text: &str) -> Result<Vec<(String, plural::Owned)>, String> {
    let table: toml::Table = toml::from_str(text).map_err(|e| e.to_string().trim().to_owned())?;
    let mut out = Vec::with_capacity(table.len());
    for (key, value) in table {
        let forms = match value {
            toml::Value::String(s) => plural::Owned {
                one: s.clone(),
                other: s,
            },
            toml::Value::Table(t) => {
                let get = |name: &str| t.get(name).and_then(toml::Value::as_str).map(str::to_owned);
                match (get("one"), get("other")) {
                    (Some(one), Some(other)) if t.len() == 2 => plural::Owned { one, other },
                    _ => return Err(format!("\"{key}\" needs exactly the forms one and other")),
                }
            }
            other => {
                return Err(format!(
                    "\"{key}\" must be a text or a table of forms, not {}",
                    other.type_str()
                ))
            }
        };
        out.push((key, forms));
    }
    Ok(out)
}

fn lookup(key: &str) -> Option<Forms> {
    if language() == Language::German {
        return None;
    }
    let guard = ENGLISH.read().unwrap_or_else(PoisonError::into_inner);
    guard.as_ref().and_then(|m| m.get(key).copied())
}

/// The text in the current language.
pub fn tr(text: &'static str) -> &'static str {
    tr_text(text)
}

/// Look up a runtime string, borrowing it unchanged for unknown messages.
pub fn tr_text(text: &str) -> &str {
    lookup(text).map_or(text, |f| f.other)
}

/// Marks a text for translation without translating it, for constants and
/// tables whose entries go through [`tr`] where they are shown.
pub const fn mark(text: &'static str) -> &'static str {
    text
}

/// Replace `{name}` placeholders in `text`. Unknown placeholders stay as
/// they are, so a typo is visible instead of silently empty.
pub fn fill(text: &str, args: &[(&str, &dyn std::fmt::Display)]) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let known = after.find('}').and_then(|end| {
            let name = &after[..end];
            args.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, value)| (end, value))
        });
        match known {
            Some((end, value)) => {
                out.push_str(&value.to_string());
                rest = &after[end + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The translated text with its `{name}` placeholders filled in.
pub fn trf(text: &'static str, args: &[(&str, &dyn std::fmt::Display)]) -> String {
    fill(tr(text), args)
}

/// The translated text for a count: `one` for exactly one, `other`
/// otherwise (German and English agree on that rule). `{n}` stands for the
/// count; further placeholders come from `args`.
pub fn trn(
    one: &'static str,
    other: &'static str,
    n: u64,
    args: &[(&str, &dyn std::fmt::Display)],
) -> String {
    let forms = lookup(one).unwrap_or(Forms { one, other });
    let mut all: Vec<(&str, &dyn std::fmt::Display)> = Vec::with_capacity(args.len() + 1);
    all.push(("n", &n));
    all.extend_from_slice(args);
    fill(forms.pick(n), &all)
}

/// `tr!("Text")` is [`tr`]; with arguments it fills placeholders:
/// `tr!("{name} wird gelöscht", name = file)`.
#[macro_export]
macro_rules! tr {
    ($text:literal) => {
        $crate::tr($text)
    };
    ($text:literal, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::trf($text, &[$((stringify!($name), &$value as &dyn ::std::fmt::Display)),+])
    };
}

/// `trn!("{n} Datei", "{n} Dateien", count)` picks the form for `count`;
/// further placeholders follow as `name = value`.
#[macro_export]
macro_rules! trn {
    ($one:literal, $other:literal, $n:expr) => {
        $crate::trn($one, $other, $n as u64, &[])
    };
    ($one:literal, $other:literal, $n:expr, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::trn(
            $one,
            $other,
            $n as u64,
            &[$((stringify!($name), &$value as &dyn ::std::fmt::Display)),+],
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            vars.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| (*v).to_owned())
        }
    }

    #[test]
    fn explicit_settings_win_over_the_environment() {
        let e = env(&[("LANG", "de_DE.UTF-8")]);
        assert_eq!(resolve("en", &e), Language::English);
        assert_eq!(
            resolve(" DE ", env(&[("LANG", "en_US.UTF-8")])),
            Language::German
        );
    }

    #[test]
    fn system_follows_the_locale_in_posix_order() {
        assert_eq!(resolve("system", env(&[])), Language::German);
        assert_eq!(
            resolve("system", env(&[("LANG", "de_AT.UTF-8")])),
            Language::German
        );
        assert_eq!(
            resolve("system", env(&[("LANG", "C.UTF-8")])),
            Language::English
        );
        assert_eq!(
            resolve(
                "system",
                env(&[("LANG", "de_DE.UTF-8"), ("LC_MESSAGES", "en_GB.UTF-8")])
            ),
            Language::English
        );
        assert_eq!(
            resolve(
                "",
                env(&[("LC_ALL", "de_CH.UTF-8"), ("LC_MESSAGES", "fr_FR.UTF-8")])
            ),
            Language::German
        );
        // Empty variables count as unset.
        assert_eq!(
            resolve("system", env(&[("LC_ALL", ""), ("LANG", "en_US.UTF-8")])),
            Language::English
        );
    }

    #[test]
    fn placeholders_are_filled_by_name() {
        let n = 3;
        assert_eq!(
            fill("{a} von {b}, {a}", &[("a", &n), ("b", &"zehn")]),
            "3 von zehn, 3"
        );
        assert_eq!(fill("{x} bleibt {", &[("a", &n)]), "{x} bleibt {");
        assert_eq!(fill("ohne", &[]), "ohne");
    }

    #[test]
    fn catalogs_take_texts_and_plural_tables() {
        let c = parse_catalog(
            "\"Hallo\" = \"Hello\"\n\"{n} Datei\" = { one = \"{n} file\", other = \"{n} files\" }\n",
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(c.len(), 2);
        assert!(parse_catalog("\"a\" = 1").is_err());
        assert!(parse_catalog("\"a\" = { one = \"x\" }").is_err());
        assert!(parse_catalog("not toml").is_err());
    }

    // One test for everything that touches the process-wide state, so
    // parallel tests do not see each other's language.
    #[test]
    fn switching_translates_and_falls_back() {
        add_catalog(
            "\"Hintergrund\" = \"Background\"\n\
             \"{name} wird gelöscht\" = \"Deleting {name}\"\n\
             \"{n} Netzwerk\" = { one = \"{n} network\", other = \"{n} networks\" }\n",
        );
        add_catalog("this is not a catalog");
        set_language(Language::German);
        assert_eq!(language(), Language::German);
        assert_eq!(tr("Hintergrund"), "Hintergrund");
        assert_eq!(trn!("{n} Netzwerk", "{n} Netzwerke", 1), "1 Netzwerk");
        assert_eq!(trn!("{n} Netzwerk", "{n} Netzwerke", 4), "4 Netzwerke");
        assert_eq!(
            tr!("{name} wird gelöscht", name = "a.txt"),
            "a.txt wird gelöscht"
        );

        set_language(Language::English);
        assert_eq!(tr!("Hintergrund"), "Background");
        assert_eq!(tr("Nicht im Katalog"), "Nicht im Katalog");
        assert_eq!(
            tr!("{name} wird gelöscht", name = "a.txt"),
            "Deleting a.txt"
        );
        assert_eq!(trn!("{n} Netzwerk", "{n} Netzwerke", 1), "1 network");
        assert_eq!(trn!("{n} Netzwerk", "{n} Netzwerke", 0), "0 networks");
        assert_eq!(
            trn!("{n} Fehler in {wo}", "{n} Fehler in {wo}", 2, wo = "x"),
            "2 Fehler in x"
        );
        assert_eq!(mark("Hintergrund"), "Hintergrund");
        set_language(Language::German);
    }
}
