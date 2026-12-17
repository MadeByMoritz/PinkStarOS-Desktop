// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Command line: `orbit-settings [KATEGORIE] [--search TEXT] [--demo]
//! [--lang de|en] [--stats] [--quit-after MS]`.

use std::time::Duration;

use orbit_i18n::tr;

use crate::catalog::{self, Category};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// Page shown first.
    pub category: Category,
    /// Key of a setting to show on it.
    pub setting: Option<&'static str>,
    /// Only print what is found for this text.
    pub search: Option<String>,
    /// Fake system, writes stay in memory.
    pub demo: bool,
    /// Language instead of the one from the settings; for screenshots.
    pub language: Option<orbit_i18n::Language>,
    /// Print start-up time and memory use.
    pub stats: bool,
    /// Quit after this long; for measurements.
    pub quit_after: Option<Duration>,
}

pub fn usage() -> &'static str {
    tr("Aufruf: orbit-settings [KATEGORIE] [--search TEXT] [--demo] [--lang de|en] [--stats] [--quit-after MS]")
}

pub fn parse(args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut o = Options {
        category: Category::Appearance,
        setting: None,
        search: None,
        demo: false,
        language: None,
        stats: false,
        quit_after: None,
    };
    let mut args = args.peekable();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--demo" => o.demo = true,
            "--stats" => o.stats = true,
            "--search" => {
                o.search = Some(args.next().ok_or(tr("--search braucht einen Text"))?);
            }
            "--lang" => {
                o.language = Some(match args.next().as_deref() {
                    Some("de") => orbit_i18n::Language::German,
                    Some("en") => orbit_i18n::Language::English,
                    _ => return Err(tr("--lang braucht de oder en").into()),
                });
            }
            "--quit-after" => {
                let v = args
                    .next()
                    .ok_or(tr("--quit-after braucht Millisekunden"))?;
                let ms = v
                    .parse()
                    .map_err(|_| tr!("ungültige Dauer: {value}", value = v))?;
                o.quit_after = Some(Duration::from_millis(ms));
            }
            "-h" | "--help" => return Err(usage().to_owned()),
            s if s.starts_with('-') => {
                return Err(format!(
                    "{}\n{}",
                    tr!("unbekannte Option {option}", option = s),
                    usage()
                ))
            }
            s if catalog::setting(s).is_some() => {
                let found = catalog::setting(s);
                o.setting = found.map(|f| f.key);
                o.category = found.map_or(o.category, |f| f.category);
            }
            s => {
                o.category = Category::from_arg(s).ok_or_else(|| {
                    let names: Vec<&str> = Category::ALL.iter().map(|c| c.slug()).collect();
                    tr!(
                        "unbekannte Kategorie {name}; vorhanden: {liste}",
                        name = s,
                        liste = names.join(", ")
                    )
                })?;
            }
        }
    }
    Ok(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> impl Iterator<Item = String> {
        v.iter()
            .map(|s| (*s).to_owned())
            .collect::<Vec<_>>()
            .into_iter()
    }

    #[test]
    fn defaults_to_appearance() {
        let o = parse(args(&[])).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(o.category, Category::Appearance);
        assert!(!o.demo && !o.stats && o.quit_after.is_none());
    }

    #[test]
    fn reads_category_and_flags() {
        let o = parse(args(&[
            "netzwerk",
            "--lang",
            "en",
            "--demo",
            "--stats",
            "--quit-after",
            "1500",
        ]))
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(o.category, Category::Network);
        assert!(o.demo && o.stats);
        assert_eq!(o.language, Some(orbit_i18n::Language::English));
        assert_eq!(o.quit_after, Some(Duration::from_millis(1500)));
    }

    #[test]
    fn a_setting_opens_its_page() {
        let o = parse(args(&["clock.seconds"])).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(o.category, Category::Panel);
        assert_eq!(o.setting, Some("clock.seconds"));
        let o = parse(args(&["--search", "--demo"])).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(o.search.as_deref(), Some("--demo"));
        assert!(!o.demo);
    }

    #[test]
    fn rejects_unknown_input() {
        assert!(parse(args(&["--laut"])).is_err());
        assert!(parse(args(&["kochen"])).is_err());
        assert!(parse(args(&["--quit-after", "bald"])).is_err());
        assert!(parse(args(&["--quit-after"])).is_err());
        assert!(parse(args(&["--lang", "fr"])).is_err());
    }
}
