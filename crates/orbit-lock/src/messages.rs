// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! German texts for what PAM and the greeter daemon report.
//!
//! PAM modules translate their messages with the locale of the process; the
//! greeter runs without a user locale, so the common English messages of
//! `pam_unix` are translated here. Unknown texts pass through unchanged.

use orbit_auth::FailureReason;
use orbit_i18n::{mark, Language};

/// The language before anything else is known, for the command line.
pub fn early() {
    orbit_i18n::add_catalog(crate::CATALOG_EN);
    orbit_i18n::add_catalog(orbit_shell::CATALOG_EN);
    orbit_settings::language::apply(&orbit_settings::Store::from_env());
}

pub fn init(desktop: &orbit_settings::DesktopSettings, layouts: &[String]) {
    let setting = desktop.locale.language.as_str();
    // The system greeter and the session can inherit different locales.
    // Honour explicit choices before using the German login default.
    let language = match (setting, layouts.first().map(String::as_str)) {
        ("system", Some("de")) => Language::German,
        _ => orbit_i18n::resolve_from_env(setting),
    };
    orbit_i18n::set_language(language);
}

// Every visible text of the login view lives in this module, so the
// translation into other languages has one place to start from.

pub const FINGER: &str = mark("Oder den Finger auf den Sensor legen.");
pub const FINGER_MISSED: &str = mark("Finger nicht erkannt. Bitte noch einmal auflegen.");
pub const FINGER_REFUSED: &str = mark("Finger nicht erkannt. Bitte das Passwort eingeben.");
pub const PASSWORD: &str = mark("Passwort");
pub const LOG_IN: &str = mark("Anmelden");
pub const UNLOCK: &str = mark("Entsperren");
pub const NEXT: &str = mark("Weiter");
pub const RETRY: &str = mark("Erneut versuchen");
pub const BACK: &str = mark("Zurück");
pub const WAITING: &str = mark("Einen Moment …");
pub const CAPS_LOCK: &str = mark("Die Feststelltaste ist aktiv.");
pub const EXPIRED: &str = mark("Das Passwort ist abgelaufen. Bitte ein neues festlegen.");
pub const SESSION_STARTING: &str = mark("Die Sitzung wird gestartet …");
pub const REFUSED: &str = mark("Die Anmeldung ist gerade nicht möglich.");
pub const NO_SERVICE: &str = mark("Der Anmeldedienst ist nicht erreichbar.");
pub const POWER_OFF: &str = mark("Ausschalten");
pub const REBOOT: &str = mark("Neu starten");
pub const CANCEL: &str = mark("Abbrechen");
pub const POWER_OFF_QUESTION: &str = mark("Den Rechner jetzt ausschalten?");
pub const REBOOT_QUESTION: &str = mark("Den Rechner jetzt neu starten?");
pub const POWER_FAILED: &str = mark("Der Rechner lässt sich gerade nicht ausschalten.");
pub const SESSION: &str = mark("Sitzung");
pub const KEYBOARD: &str = mark("Tastaturbelegung");
pub const KEYBOARD_SEVERAL: &str = mark("Tastaturbelegungen");
pub const ON_BATTERY: &str = mark("Akku");
pub const CHARGING: &str = mark("Akku wird geladen");
pub const LOCKED_TITLE: &str = mark("Gesperrt");

/// Battery charge as shown in the bar.
pub fn percent(value: f64) -> String {
    format!("{} %", value.round().clamp(0.0, 100.0) as u32)
}

/// What the card says after a failed attempt.
pub fn failure_text(reason: FailureReason) -> &'static str {
    match reason {
        FailureReason::BadCredentials => mark("Das Passwort ist falsch. Bitte erneut versuchen."),
        FailureReason::TooManyAttempts => {
            mark("Zu viele Fehlversuche. Bitte später noch einmal versuchen.")
        }
        FailureReason::AccountExpired => mark("Dieses Konto ist gesperrt oder abgelaufen."),
        FailureReason::AccessDenied => {
            mark("Für dieses Konto ist die Anmeldung gerade nicht erlaubt.")
        }
        FailureReason::PasswordChangeFailed => mark("Das Passwort konnte nicht geändert werden."),
        FailureReason::Cancelled => mark("Die Anmeldung wurde abgebrochen."),
        FailureReason::ServiceUnavailable => mark("Der Anmeldedienst ist nicht erreichbar."),
    }
}

/// The label above the field for a PAM prompt such as `Password: `.
pub fn prompt_label(text: &str) -> String {
    let key = normalize(text);
    let known = match key.as_str() {
        "password" | "passwort" | "unix password" => Some(mark("Passwort")),
        "current password" | "(current) unix password" | "current unix password" => {
            Some(mark("Aktuelles Passwort"))
        }
        "new password" | "new unix password" | "enter new unix password" => {
            Some(mark("Neues Passwort"))
        }
        "retype new password"
        | "retype new unix password"
        | "repeat new password"
        | "confirm new password" => Some(mark("Neues Passwort wiederholen")),
        "login" | "username" | "user name" | "benutzername" => Some(mark("Benutzername")),
        _ => None,
    };
    match known {
        Some(label) => label.to_owned(),
        None => text.trim().trim_end_matches(':').trim_end().to_owned(),
    }
}

/// Info and error messages of PAM in German.
pub fn pam_message(text: &str) -> String {
    let key = normalize(text);
    let known = if key.starts_with("you are required to change your password immediately") {
        Some(mark(
            "Das Passwort ist abgelaufen und muss jetzt geändert werden.",
        ))
    } else if key.starts_with("sorry, passwords do not match")
        || key.starts_with("passwords don't match")
    {
        Some(mark("Die Passwörter stimmen nicht überein."))
    } else if key.starts_with("password unchanged") {
        Some(mark("Das neue Passwort muss sich vom alten unterscheiden."))
    } else if key.starts_with("bad password") || key.contains("password is too") {
        None
    } else if key.starts_with("authentication token manipulation error") {
        Some(mark("Das Passwort konnte nicht geändert werden."))
    } else {
        None
    };
    match known {
        Some(t) => t.to_owned(),
        None => text.trim().to_owned(),
    }
}

/// Lower case, trimmed, without the trailing colon of prompts.
fn normalize(text: &str) -> String {
    text.trim()
        .trim_end_matches(':')
        .trim_end()
        .trim_end_matches('.')
        .to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_the_prompts_of_pam_unix() {
        assert_eq!(prompt_label("Password: "), "Passwort");
        assert_eq!(prompt_label("Current password: "), "Aktuelles Passwort");
        assert_eq!(prompt_label("New password: "), "Neues Passwort");
        assert_eq!(
            prompt_label("Retype new password: "),
            "Neues Passwort wiederholen"
        );
        assert_eq!(prompt_label("login:"), "Benutzername");
        assert_eq!(prompt_label("PIN für Token: "), "PIN für Token");
    }

    #[test]
    fn translates_common_messages() {
        assert_eq!(
            pam_message(
                "You are required to change your password immediately (administrator enforced)."
            ),
            "Das Passwort ist abgelaufen und muss jetzt geändert werden."
        );
        assert_eq!(
            pam_message("Sorry, passwords do not match."),
            "Die Passwörter stimmen nicht überein."
        );
        assert_eq!(
            pam_message("BAD PASSWORD: it is too short "),
            "BAD PASSWORD: it is too short"
        );
    }

    #[test]
    fn every_failure_has_a_text() {
        for r in [
            FailureReason::BadCredentials,
            FailureReason::TooManyAttempts,
            FailureReason::AccountExpired,
            FailureReason::AccessDenied,
            FailureReason::PasswordChangeFailed,
            FailureReason::Cancelled,
            FailureReason::ServiceUnavailable,
        ] {
            assert!(failure_text(r).ends_with('.'));
        }
    }
}
