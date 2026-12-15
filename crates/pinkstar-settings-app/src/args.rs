// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Command line: `pinkstar-settings [KATEGORIE] [--demo] [--stats]
//! [--quit-after MS]`.

use std::time::Duration;

use crate::catalog::Category;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// Page shown first.
    pub category: Category,
    /// Fake system, writes stay in memory.
    pub demo: bool,
    /// Print start-up time and memory use.
    pub stats: bool,
    /// Quit after this long; for measurements.
    pub quit_after: Option<Duration>,
}

pub const USAGE: &str =
    "Aufruf: pinkstar-settings [KATEGORIE] [--demo] [--stats] [--quit-after MS]";

pub fn parse(args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut o = Options {
        category: Category::Appearance,
        demo: false,
        stats: false,
        quit_after: None,
    };
    let mut args = args.peekable();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--demo" => o.demo = true,
            "--stats" => o.stats = true,
            "--quit-after" => {
                let v = args.next().ok_or("--quit-after braucht Millisekunden")?;
                let ms = v.parse().map_err(|_| format!("ungültige Dauer: {v}"))?;
                o.quit_after = Some(Duration::from_millis(ms));
            }
            "-h" | "--help" => return Err(USAGE.to_owned()),
            s if s.starts_with('-') => return Err(format!("unbekannte Option {s}\n{USAGE}")),
            s => {
                o.category = Category::from_arg(s).ok_or_else(|| {
                    let names: Vec<&str> = Category::ALL.iter().map(|c| c.slug()).collect();
                    format!("unbekannte Kategorie {s}; vorhanden: {}", names.join(", "))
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
            "--demo",
            "--stats",
            "--quit-after",
            "1500",
        ]))
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(o.category, Category::Network);
        assert!(o.demo && o.stats);
        assert_eq!(o.quit_after, Some(Duration::from_millis(1500)));
    }

    #[test]
    fn rejects_unknown_input() {
        assert!(parse(args(&["--laut"])).is_err());
        assert!(parse(args(&["kochen"])).is_err());
        assert!(parse(args(&["--quit-after", "bald"])).is_err());
        assert!(parse(args(&["--quit-after"])).is_err());
    }
}
