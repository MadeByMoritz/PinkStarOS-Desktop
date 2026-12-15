// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Checks on a new password before anything is sent to the system, and
//! what a change can end in.

use pinkstar_i18n::tr;

/// How a password change ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Changed,
    /// PAM refused the current password.
    WrongCurrent,
    /// Too many wrong attempts; PAM asks to wait.
    Locked,
    /// The account service or polkit refused; the text says why.
    Refused(String),
    /// PAM or the account service is not there.
    Unavailable,
}

impl Outcome {
    /// What the page shows.
    pub fn message(&self) -> String {
        match self {
            Outcome::Changed => tr("Das Passwort wurde geändert.").into(),
            Outcome::WrongCurrent => tr("Das aktuelle Passwort ist falsch.").into(),
            Outcome::Locked => {
                tr("Zu viele Fehlversuche. Das Konto ist vorübergehend gesperrt.").into()
            }
            Outcome::Refused(reason) => reason.clone(),
            Outcome::Unavailable => tr(
                "Das Passwort lässt sich hier nicht ändern: Der Kontodienst des Systems antwortet nicht.",
            )
            .into(),
        }
    }

    pub fn is_success(&self) -> bool {
        matches!(self, Outcome::Changed)
    }
}

/// What is wrong with the three fields, checked before the system is asked.
pub fn problem(current: &str, new: &str, repeat: &str) -> Option<&'static str> {
    if current.is_empty() {
        Some(tr("Aktuelles Passwort eingeben."))
    } else if new.is_empty() {
        Some(tr("Neues Passwort eingeben."))
    } else if new != repeat {
        Some(tr("Die neuen Passwörter stimmen nicht überein."))
    } else if new == current {
        Some(tr("Das neue Passwort gleicht dem aktuellen."))
    } else if new.chars().count() < MIN_LENGTH {
        Some(tr("Das neue Passwort braucht mindestens 8 Zeichen."))
    } else {
        None
    }
}

/// Shortest password the page accepts.
pub const MIN_LENGTH: usize = 8;

/// A rough measure of how hard a password is to guess.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Strength {
    TooShort,
    Weak,
    Fair,
    Strong,
}

impl Strength {
    /// The hint under the field.
    pub fn hint(self) -> &'static str {
        match self {
            Strength::TooShort => tr("Zu kurz: mindestens 8 Zeichen."),
            Strength::Weak => tr(
                "Schwach: länger oder mit Ziffern, Zeichen und Großbuchstaben wird es sicherer.",
            ),
            Strength::Fair => tr("Mittel: ein paar Zeichen mehr machen es stark."),
            Strength::Strong => tr("Stark."),
        }
    }

    /// Filled share of the strength bar.
    pub fn fraction(self) -> f64 {
        match self {
            Strength::TooShort => 0.1,
            Strength::Weak => 0.35,
            Strength::Fair => 0.65,
            Strength::Strong => 1.0,
        }
    }
}

/// Rates `password` by length and variety. The login name inside it and
/// one repeated character count as weak whatever the length.
pub fn strength(password: &str, login: &str) -> Strength {
    let chars: Vec<char> = password.chars().collect();
    if chars.len() < MIN_LENGTH {
        return Strength::TooShort;
    }
    let lower = password.to_lowercase();
    let login = login.trim().to_lowercase();
    let mut distinct = chars.clone();
    distinct.sort_unstable();
    distinct.dedup();
    if (!login.is_empty() && lower.contains(&login)) || distinct.len() < 4 {
        return Strength::Weak;
    }
    let classes = [
        chars.iter().any(|c| c.is_lowercase()),
        chars.iter().any(|c| c.is_uppercase()),
        chars.iter().any(|c| c.is_numeric()),
        chars.iter().any(|c| !c.is_alphanumeric()),
    ]
    .into_iter()
    .filter(|b| *b)
    .count();
    // Length counts more than variety: a long sentence beats "P@ssw0rd".
    let score = chars.len() + 2 * classes;
    match score {
        0..=15 => Strength::Weak,
        16..=21 => Strength::Fair,
        _ => Strength::Strong,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_are_checked_in_order() {
        assert!(problem("", "neu", "neu").is_some());
        assert!(problem("alt", "", "").is_some());
        assert_eq!(
            problem("alt", "neues-passwort", "neues-passwor"),
            Some("Die neuen Passwörter stimmen nicht überein.")
        );
        assert!(problem("gleich-gleich", "gleich-gleich", "gleich-gleich").is_some());
        assert!(problem("alt", "kurz", "kurz").is_some());
        assert!(problem("alt", "lang genug", "lang genug").is_none());
    }

    #[test]
    fn longer_and_more_varied_is_stronger() {
        assert_eq!(strength("abc", "kim"), Strength::TooShort);
        assert_eq!(strength("abcdefgh", "kim"), Strength::Weak);
        assert_eq!(strength("aaaaaaaaaaaaaaaaaaaa", "kim"), Strength::Weak);
        assert_eq!(strength("Kim-ist-toll-2026!", "kim"), Strength::Weak);
        assert_eq!(strength("Sommer2026!x", "kim"), Strength::Fair);
        assert_eq!(
            strength("ein langer satz ohne alles", "kim"),
            Strength::Strong
        );
        assert_eq!(strength("Tr0ub4dor&3-Pferd", "kim"), Strength::Strong);
        assert!(Strength::Strong > Strength::Fair);
        assert!(Strength::Strong.fraction() > Strength::Weak.fraction());
    }

    #[test]
    fn outcomes_have_messages() {
        assert!(Outcome::Changed.is_success());
        assert!(!Outcome::WrongCurrent.is_success());
        assert_eq!(Outcome::Refused("nein".into()).message(), "nein");
        assert!(!Outcome::Unavailable.message().is_empty());
    }
}
