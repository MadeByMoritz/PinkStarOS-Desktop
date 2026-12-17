// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Message locale and the matching rules for localized keys.

use crate::basedir::Env;

/// A POSIX message locale, `lang_COUNTRY.ENCODING@MODIFIER`.
///
/// The encoding is kept only for completeness; the Desktop Entry
/// Specification says it is ignored when matching localized keys.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Locale {
    /// Language, e.g. `de`.
    pub lang: String,
    /// Country, e.g. `AT`.
    pub country: Option<String>,
    /// Encoding, e.g. `UTF-8`.
    pub encoding: Option<String>,
    /// Modifier, e.g. `euro`.
    pub modifier: Option<String>,
}

impl Locale {
    /// Parses a locale name. `C` and `POSIX` mean "no localization".
    pub fn parse(name: &str) -> Option<Self> {
        let name = name.trim();
        if name.is_empty() || name == "C" || name == "POSIX" || name.starts_with("C.") {
            return None;
        }
        let (rest, modifier) = match name.split_once('@') {
            Some((r, m)) => (r, Some(m.to_owned())),
            None => (name, None),
        };
        let (rest, encoding) = match rest.split_once('.') {
            Some((r, e)) => (r, Some(e.to_owned())),
            None => (rest, None),
        };
        let (lang, country) = match rest.split_once('_') {
            Some((l, c)) => (l, Some(c.to_owned())),
            None => (rest, None),
        };
        if lang.is_empty() || !lang.bytes().all(|b| b.is_ascii_alphabetic()) {
            return None;
        }
        Some(Self {
            lang: lang.to_owned(),
            country: country.filter(|c| !c.is_empty()),
            encoding: encoding.filter(|e| !e.is_empty()),
            modifier: modifier.filter(|m| !m.is_empty()),
        })
    }

    /// The message locale of an environment: the first language of
    /// `LANGUAGE`, as gettext does it, then `LC_ALL`, `LC_MESSAGES` and
    /// `LANG`, the order in which POSIX resolves the category.
    pub fn from_env(env: &Env) -> Option<Self> {
        let wanted = env
            .get_str("LANGUAGE")
            .and_then(|list| list.split(':').find(|l| !l.trim().is_empty()));
        if let Some(language) = wanted {
            return Self::parse(language);
        }
        ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .find_map(|k| env.get_str(k))
            .and_then(Self::parse)
    }

    /// Locale keys to try, best match first, as the Desktop Entry
    /// Specification orders them: `lang_COUNTRY@MODIFIER`, `lang_COUNTRY`,
    /// `lang@MODIFIER`, `lang`.
    pub fn candidates(&self) -> Vec<String> {
        let mut out = Vec::with_capacity(4);
        if let (Some(c), Some(m)) = (&self.country, &self.modifier) {
            out.push(format!("{}_{}@{}", self.lang, c, m));
        }
        if let Some(c) = &self.country {
            out.push(format!("{}_{}", self.lang, c));
        }
        if let Some(m) = &self.modifier {
            out.push(format!("{}@{}", self.lang, m));
        }
        out.push(self.lang.clone());
        out
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn parse_full() {
        let l = Locale::parse("sr_RS.UTF-8@latin").unwrap();
        assert_eq!(l.lang, "sr");
        assert_eq!(l.country.as_deref(), Some("RS"));
        assert_eq!(l.encoding.as_deref(), Some("UTF-8"));
        assert_eq!(l.modifier.as_deref(), Some("latin"));
        assert_eq!(
            l.candidates(),
            vec!["sr_RS@latin", "sr_RS", "sr@latin", "sr"]
        );
    }

    #[test]
    fn c_locale_is_none() {
        assert!(Locale::parse("C").is_none());
        assert!(Locale::parse("C.UTF-8").is_none());
        assert!(Locale::parse("POSIX").is_none());
        assert!(Locale::parse("").is_none());
    }

    #[test]
    fn env_order() {
        let env = Env::from_pairs([("LANG", "en_US.UTF-8"), ("LC_MESSAGES", "de_DE.UTF-8")]);
        assert_eq!(Locale::from_env(&env).unwrap().lang, "de");
        let env = Env::from_pairs([("LANG", "fr"), ("LC_ALL", "")]);
        assert_eq!(Locale::from_env(&env).unwrap().candidates(), vec!["fr"]);
    }
}
