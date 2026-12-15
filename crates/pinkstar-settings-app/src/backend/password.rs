// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Changing the own password.
//!
//! PAM checks the current password, the same way the lock screen does;
//! that works without privileges. Writing the new one does not: only root
//! may touch the shadow file, so the hash goes to AccountsService
//! (`SetPassword`), whose polkit rule lets users change their own
//! password. The hash comes from `crypt(3)` with the system's preferred
//! method. Everything here blocks and runs on the worker.

use std::ffi::{c_char, c_int, c_ulong, c_void, CStr, CString};
use std::sync::Arc;
use std::time::Duration;

use pinkstar_auth::flow::{FailureReason, FlowOptions};
use pinkstar_auth::pam::SystemPam;
use pinkstar_auth::secret::Secret;
use pinkstar_auth::transaction::{Event, Transaction, TransactionOptions};
use pinkstar_i18n::tr;

use crate::model::password::Outcome;

/// The PAM service that checks the password; packaged with the login.
const PAM_SERVICE: &str = "pinkstar-login";
/// PAM waits a few seconds after a wrong password.
const PAM_TIMEOUT: Duration = Duration::from_secs(20);

const DEST: &str = "org.freedesktop.Accounts";
const PATH: &str = "/org/freedesktop/Accounts";
const IFACE: &str = "org.freedesktop.Accounts";
const USER_IFACE: &str = "org.freedesktop.Accounts.User";

/// Size libxcrypt documents for the output of `crypt_gensalt_rn`.
const GENSALT_OUTPUT_SIZE: usize = 192;

#[link(name = "crypt")]
extern "C" {
    fn crypt_gensalt_rn(
        prefix: *const c_char,
        count: c_ulong,
        rbytes: *const c_char,
        nrbytes: c_int,
        output: *mut c_char,
        output_size: c_int,
    ) -> *mut c_char;
    fn crypt_ra(
        phrase: *const c_char,
        setting: *const c_char,
        data: *mut *mut c_void,
        size: *mut c_int,
    ) -> *mut c_char;
}

/// The `crypt(3)` hash of `password` with a fresh salt and the method the
/// system prefers for new passwords.
pub fn hash(password: &str) -> Option<String> {
    let phrase = CString::new(password).ok()?;
    let mut setting = [0 as c_char; GENSALT_OUTPUT_SIZE];
    // SAFETY: a null prefix and null random bytes are documented to select
    // the default method and the system's random source; the output buffer
    // is valid for the length passed.
    let salt = unsafe {
        crypt_gensalt_rn(
            std::ptr::null(),
            0,
            std::ptr::null(),
            0,
            setting.as_mut_ptr(),
            GENSALT_OUTPUT_SIZE as c_int,
        )
    };
    if salt.is_null() {
        return None;
    }
    let mut data: *mut c_void = std::ptr::null_mut();
    let mut size: c_int = 0;
    // SAFETY: both strings are NUL terminated and live across the call;
    // `data` and `size` start as null and zero as crypt_ra asks, and it
    // (re)allocates the scratch area itself.
    let out = unsafe { crypt_ra(phrase.as_ptr(), setting.as_ptr(), &mut data, &mut size) };
    let result = if out.is_null() {
        None
    } else {
        // SAFETY: a non-null result points to a NUL terminated string
        // inside `data`, which is still allocated here.
        let text = unsafe { CStr::from_ptr(out) }
            .to_string_lossy()
            .into_owned();
        // Failure tokens start with '*' and are never valid hashes.
        (!text.starts_with('*') && !text.is_empty()).then_some(text)
    };
    if !data.is_null() {
        // The scratch area held the password: wipe it before it goes back.
        // SAFETY: crypt_ra allocated `size` bytes at `data` with malloc.
        unsafe {
            std::ptr::write_bytes(data.cast::<u8>(), 0, usize::try_from(size).unwrap_or(0));
            libc::free(data);
        }
    }
    result
}

/// Asks PAM whether `password` is the password of `login`.
fn check_current(login: &str, password: &str) -> Result<(), Outcome> {
    let options = TransactionOptions {
        service: PAM_SERVICE.to_owned(),
        user: Some(login.to_owned()),
        tty: None,
        remote_user: None,
        flow: FlowOptions::unlock(),
        setcred: None,
    };
    let mut pam = Transaction::start(Arc::new(SystemPam::new()), options);
    let mut answered = false;
    loop {
        match pam.next_event_timeout(PAM_TIMEOUT) {
            Ok(Some(Event::Prompt { echo: false, .. })) if !answered => {
                answered = true;
                if pam.answer(Secret::from_bytes(password.as_bytes())).is_err() {
                    return Err(Outcome::Unavailable);
                }
            }
            // A second question means the first answer was not accepted
            // or the stack wants something this dialogue cannot give.
            Ok(Some(Event::Prompt { .. })) => {
                pam.cancel();
                return Err(Outcome::WrongCurrent);
            }
            Ok(Some(Event::Finished(Ok(_)))) => return Ok(()),
            Ok(Some(Event::Finished(Err(failure)))) => {
                return Err(match failure.reason {
                    FailureReason::BadCredentials => Outcome::WrongCurrent,
                    FailureReason::TooManyAttempts => Outcome::Locked,
                    FailureReason::ServiceUnavailable => Outcome::Unavailable,
                    _ => Outcome::Refused(tr("Das Konto lässt keine Anmeldung zu.").into()),
                });
            }
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => {
                pam.cancel();
                return Err(Outcome::Unavailable);
            }
        }
    }
}

fn refusal(error: &str) -> Outcome {
    if error.contains("PermissionDenied") || error.contains("NotAuthorized") {
        Outcome::Refused(tr("Die Änderung wurde nicht bestätigt.").into())
    } else if error.contains("ServiceUnknown") || error.contains("NameHasNoOwner") {
        Outcome::Unavailable
    } else {
        Outcome::Refused(pinkstar_i18n::tr!("Kontodienst: {fehler}", fehler = error))
    }
}

/// `SetPassword` of AccountsService with an empty hint.
fn store(login: &str, hash: &str) -> Result<(), Outcome> {
    let call = zbus::block_on(async {
        let conn = zbus::Connection::system().await?;
        let accounts = zbus::Proxy::new(&conn, DEST, PATH, IFACE).await?;
        let path: zbus::OwnedObjectPath = accounts.call("FindUserByName", &(login,)).await?;
        let user = zbus::Proxy::new(&conn, DEST, path.as_str(), USER_IFACE).await?;
        let () = user.call("SetPassword", &(hash, "")).await?;
        Ok::<(), zbus::Error>(())
    });
    call.map_err(|e| refusal(&e.to_string()))
}

/// Change the password of `login`, the user running the application.
pub fn change(login: &str, current: &str, new: &str) -> Outcome {
    if let Err(outcome) = check_current(login, current) {
        return outcome;
    }
    let Some(hash) = hash(new) else {
        return Outcome::Refused(tr("Das neue Passwort enthält unzulässige Zeichen.").into());
    };
    match store(login, &hash) {
        Ok(()) => Outcome::Changed,
        Err(outcome) => outcome,
    }
}

/// The demo account: its password is "demo".
pub fn change_demo(current: &str) -> Outcome {
    if current == "demo" {
        Outcome::Changed
    } else {
        Outcome::WrongCurrent
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_are_salted_and_well_formed() {
        let a = hash("geheim-1").unwrap_or_else(|| panic!("no hash"));
        let b = hash("geheim-1").unwrap_or_else(|| panic!("no hash"));
        assert!(a.starts_with('$'), "{a}");
        assert_ne!(a, b);
        assert!(!a.contains("geheim"));
        assert!(hash("mit\0null").is_none());
    }

    #[test]
    fn service_errors_become_outcomes() {
        assert_eq!(
            refusal("org.freedesktop.DBus.Error.ServiceUnknown: x"),
            Outcome::Unavailable
        );
        assert!(matches!(
            refusal("org.freedesktop.Accounts.Error.PermissionDenied"),
            Outcome::Refused(_)
        ));
        assert!(matches!(refusal("boom"), Outcome::Refused(m) if m.contains("boom")));
    }

    #[test]
    fn the_demo_account_knows_its_password() {
        assert_eq!(change_demo("demo"), Outcome::Changed);
        assert_eq!(change_demo("falsch"), Outcome::WrongCurrent);
    }
}
