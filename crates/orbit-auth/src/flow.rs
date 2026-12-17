// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The authentication sequence shared by greeter, lock screen and polkit
//! agent: `pam_authenticate`, `pam_acct_mgmt` and, for an expired password,
//! `pam_chauthtok`. Credentials and sessions are left to the caller because
//! their order around `initgroups` and `fork` depends on the program.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::pam::{Pam, PamError, PamErrorKind};

/// What to do when `pam_acct_mgmt` reports an expired password.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpiredPassword {
    /// Run `pam_chauthtok` (login): the user must pick a new password.
    Change,
    /// Accept the login anyway (unlocking a running session; the password
    /// is changed at the next login or in the settings).
    Accept,
}

/// Options of [`authenticate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlowOptions {
    /// Pass `PAM_DISALLOW_NULL_AUTHTOK`. Off by default: the system policy
    /// (`nullok` in `common-auth`) decides.
    pub disallow_null: bool,
    /// Expired password handling.
    pub expired: ExpiredPassword,
}

impl FlowOptions {
    /// Options for a login.
    pub fn login() -> Self {
        Self {
            disallow_null: false,
            expired: ExpiredPassword::Change,
        }
    }

    /// Options for unlocking a session.
    pub fn unlock() -> Self {
        Self {
            disallow_null: false,
            expired: ExpiredPassword::Accept,
        }
    }
}

/// Why an authentication did not succeed. The front end localises these;
/// wrong user name and wrong password are deliberately not distinguished.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FailureReason {
    /// Wrong user name or password.
    BadCredentials,
    /// The module stack gave up after too many attempts.
    TooManyAttempts,
    /// The account has expired or is locked.
    AccountExpired,
    /// Login refused by policy (time, place, `nologin`).
    AccessDenied,
    /// The new password was rejected or the two entries differed.
    PasswordChangeFailed,
    /// The front end cancelled the conversation.
    Cancelled,
    /// PAM itself failed (misconfiguration, unreachable directory service).
    ServiceUnavailable,
}

impl FailureReason {
    /// Default English text; front ends usually translate the reason.
    pub fn message(self) -> &'static str {
        match self {
            Self::BadCredentials => "Wrong user name or password.",
            Self::TooManyAttempts => "Too many attempts. Please try again later.",
            Self::AccountExpired => "This account is locked or has expired.",
            Self::AccessDenied => "Login is not allowed for this account right now.",
            Self::PasswordChangeFailed => "The password could not be changed.",
            Self::Cancelled => "Login cancelled.",
            Self::ServiceUnavailable => "The authentication service is not available.",
        }
    }
}

/// Failed authentication with the PAM detail for the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthFailure {
    /// Classified reason.
    pub reason: FailureReason,
    /// PAM error text; may name modules, so it goes to logs, not to the UI.
    pub detail: String,
}

impl fmt::Display for AuthFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.reason, self.detail)
    }
}

impl std::error::Error for AuthFailure {}

fn failure(reason: FailureReason, err: &PamError) -> AuthFailure {
    AuthFailure {
        reason,
        detail: err.message.clone(),
    }
}

fn classify_auth(err: &PamError) -> FailureReason {
    match err.kind {
        PamErrorKind::AuthErr | PamErrorKind::UserUnknown | PamErrorKind::CredInsufficient => {
            FailureReason::BadCredentials
        }
        PamErrorKind::MaxTries => FailureReason::TooManyAttempts,
        PamErrorKind::AcctExpired => FailureReason::AccountExpired,
        PamErrorKind::PermDenied => FailureReason::AccessDenied,
        PamErrorKind::ConvErr => FailureReason::Cancelled,
        _ => FailureReason::ServiceUnavailable,
    }
}

/// Runs authentication and account checks. `on_expired` is called right
/// before the password change conversation starts, so the UI can switch to
/// its "change password" layout. Returns the user name PAM settled on.
pub fn authenticate(
    pam: &mut dyn Pam,
    options: FlowOptions,
    on_expired: &mut dyn FnMut(),
) -> Result<String, AuthFailure> {
    pam.authenticate(options.disallow_null)
        .map_err(|e| failure(classify_auth(&e), &e))?;
    match pam.acct_mgmt(options.disallow_null) {
        Ok(()) => {}
        Err(e) if e.kind == PamErrorKind::NewAuthtokRequired => match options.expired {
            ExpiredPassword::Accept => {}
            ExpiredPassword::Change => {
                on_expired();
                pam.chauthtok(true).map_err(|e| {
                    let reason = if e.kind == PamErrorKind::ConvErr {
                        FailureReason::Cancelled
                    } else {
                        FailureReason::PasswordChangeFailed
                    };
                    failure(reason, &e)
                })?;
            }
        },
        Err(e) => return Err(failure(classify_auth(&e), &e)),
    }
    pam.user().ok_or_else(|| AuthFailure {
        reason: FailureReason::ServiceUnavailable,
        detail: "PAM did not report a user".to_owned(),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use super::*;
    use crate::pam::{ConvError, Converse, MockAccount, MockCall, MockPam, PamFactory};
    use crate::secret::Secret;

    /// Answers prompts from a script and records everything shown.
    struct Scripted {
        answers: VecDeque<&'static str>,
        seen: Arc<Mutex<Vec<String>>>,
    }

    impl Converse for Scripted {
        fn prompt(&mut self, echo: bool, text: &str) -> Result<Secret, ConvError> {
            self.seen
                .lock()
                .unwrap()
                .push(format!("prompt({echo}):{text}"));
            self.answers.pop_front().map(Secret::from).ok_or(ConvError)
        }
        fn info(&mut self, text: &str) -> Result<(), ConvError> {
            self.seen.lock().unwrap().push(format!("info:{text}"));
            Ok(())
        }
        fn error(&mut self, text: &str) -> Result<(), ConvError> {
            self.seen.lock().unwrap().push(format!("error:{text}"));
            Ok(())
        }
    }

    fn run(
        mock: &MockPam,
        user: Option<&str>,
        answers: &[&'static str],
        options: FlowOptions,
    ) -> (Result<String, AuthFailure>, Vec<String>, bool) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let conv = Scripted {
            answers: answers.iter().copied().collect(),
            seen: seen.clone(),
        };
        let mut pam = mock.start("test", user, Box::new(conv)).unwrap();
        let mut expired = false;
        let r = authenticate(pam.as_mut(), options, &mut || expired = true);
        drop(pam);
        let seen = seen.lock().unwrap().clone();
        (r, seen, expired)
    }

    #[test]
    fn good_password() {
        let mock = MockPam::demo(Duration::ZERO);
        let (r, seen, expired) = run(&mock, Some("alice"), &["alice"], FlowOptions::login());
        assert_eq!(r.unwrap(), "alice");
        assert_eq!(seen, vec!["prompt(false):Password: "]);
        assert!(!expired);
    }

    #[test]
    fn asks_for_user_name_with_echo() {
        let mock = MockPam::demo(Duration::ZERO);
        let (r, seen, _) = run(&mock, None, &["alice", "alice"], FlowOptions::login());
        assert_eq!(r.unwrap(), "alice");
        assert_eq!(seen[0], "prompt(true):login:");
    }

    #[test]
    fn wrong_password_waits_for_fail_delay() {
        let mock = MockPam::demo(Duration::from_millis(150));
        let start = std::time::Instant::now();
        let (r, _, _) = run(&mock, Some("alice"), &["nope"], FlowOptions::login());
        assert_eq!(r.unwrap_err().reason, FailureReason::BadCredentials);
        assert!(start.elapsed() >= Duration::from_millis(150));
    }

    #[test]
    fn unknown_user_looks_like_wrong_password() {
        let mock = MockPam::demo(Duration::ZERO);
        let (r, _, _) = run(&mock, Some("mallory"), &["x"], FlowOptions::login());
        assert_eq!(r.unwrap_err().reason, FailureReason::BadCredentials);
    }

    #[test]
    fn locked_account() {
        let mock = MockPam::demo(Duration::ZERO);
        let (r, _, _) = run(&mock, Some("carol"), &["carol"], FlowOptions::login());
        assert_eq!(r.unwrap_err().reason, FailureReason::AccountExpired);
    }

    #[test]
    fn expired_password_is_changed() {
        let mock = MockPam::demo(Duration::ZERO);
        let (r, seen, expired) = run(
            &mock,
            Some("bob"),
            &["bob", "n3w", "n3w"],
            FlowOptions::login(),
        );
        assert_eq!(r.unwrap(), "bob");
        assert!(expired);
        assert!(seen.iter().any(|s| s.starts_with("info:")));
        assert!(mock.calls().contains(&MockCall::Chauthtok(true)));
        // The new password works and is no longer expired.
        let (r, _, expired) = run(&mock, Some("bob"), &["n3w"], FlowOptions::login());
        assert_eq!(r.unwrap(), "bob");
        assert!(!expired);
    }

    #[test]
    fn mismatched_new_password_fails() {
        let mock = MockPam::demo(Duration::ZERO);
        let (r, seen, _) = run(&mock, Some("bob"), &["bob", "a", "b"], FlowOptions::login());
        assert_eq!(r.unwrap_err().reason, FailureReason::PasswordChangeFailed);
        assert!(seen.iter().any(|s| s.starts_with("error:")));
    }

    #[test]
    fn unlock_accepts_expired_password() {
        let mock = MockPam::demo(Duration::ZERO);
        let (r, _, expired) = run(&mock, Some("bob"), &["bob"], FlowOptions::unlock());
        assert_eq!(r.unwrap(), "bob");
        assert!(!expired);
    }

    #[test]
    fn cancel_during_prompt() {
        let mock = MockPam::new(vec![MockAccount::new("u", "p")], Duration::ZERO);
        let (r, _, _) = run(&mock, Some("u"), &[], FlowOptions::login());
        assert_eq!(r.unwrap_err().reason, FailureReason::Cancelled);
    }

    #[test]
    fn cancel_during_password_change() {
        let mock = MockPam::demo(Duration::ZERO);
        let (r, _, _) = run(&mock, Some("bob"), &["bob"], FlowOptions::login());
        assert_eq!(r.unwrap_err().reason, FailureReason::Cancelled);
    }

    #[test]
    fn reasons_have_messages() {
        assert!(!FailureReason::BadCredentials.message().is_empty());
        let json = serde_json::to_string(&FailureReason::TooManyAttempts).unwrap();
        assert_eq!(json, "\"too-many-attempts\"");
    }
}
