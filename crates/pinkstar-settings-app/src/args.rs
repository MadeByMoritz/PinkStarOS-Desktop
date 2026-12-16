// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Command line: `pinkstar-settings [KATEGORIE] [--demo] [--lang de|en]
//! [--stats] [--quit-after MS]`.

use std::time::Duration;

use pinkstar_i18n::tr;

use crate::catalog::Category;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// Page shown first.
    pub category: Category,
    /// Fake system, writes stay in memory.
    pub demo: bool,
    /// Language instead of the one from the settings; for screenshots.
    pub language: Option<pinkstar_i18n::Language>,
    /// Print start-up time and memory use.
    pub stats: bool,
    /// Quit after this long; for measurements.
    pub quit_after: Option<Duration>,
}

pub fn usage() -> &'static str {
    tr("Aufruf: pinkstar-settings [KATEGORIE] [--demo] [--lang de|en] [--stats] [--quit-after MS]")
}

pub fn parse(args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut o = Options {
        category: Category::Appearance,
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
            "--lang" => {
                o.language = Some(match args.next().as_deref() {
                    Some("de") => pinkstar_i18n::Language::German,
                    Some("en") => pinkstar_i18n::Language::English,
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
        assert_eq!(o.language, Some(pinkstar_i18n::Language::English));
        assert_eq!(o.quit_after, Some(Duration::from_millis(1500)));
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
