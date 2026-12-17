// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Backend-independent PAM types: result codes, flags and the conversation
//! interface. The system binding and the mock backend both speak these.

use std::fmt;

use crate::secret::Secret;

/// What a PAM call returned, mapped from the numeric `PAM_*` codes that
/// matter to a login front end. Everything else keeps its raw code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PamErrorKind {
    /// `PAM_AUTH_ERR`: wrong credentials.
    AuthErr,
    /// `PAM_USER_UNKNOWN`.
    UserUnknown,
    /// `PAM_MAXTRIES`: too many attempts.
    MaxTries,
    /// `PAM_NEW_AUTHTOK_REQD`: password expired, must be changed now.
    NewAuthtokRequired,
    /// `PAM_ACCT_EXPIRED`.
    AcctExpired,
    /// `PAM_PERM_DENIED`: e.g. login not allowed at this time or place.
    PermDenied,
    /// `PAM_CRED_INSUFFICIENT`.
    CredInsufficient,
    /// `PAM_AUTHINFO_UNAVAIL`: the authentication service is unreachable.
    AuthinfoUnavail,
    /// `PAM_CONV_ERR`: the conversation failed or was cancelled.
    ConvErr,
    /// `PAM_ABORT`.
    Abort,
    /// `PAM_AUTHTOK_ERR`: the new password was rejected.
    AuthtokErr,
    /// `PAM_AUTHTOK_RECOVERY_ERR`: old password could not be obtained.
    AuthtokRecoveryErr,
    /// `PAM_AUTHTOK_LOCK_BUSY`.
    AuthtokLockBusy,
    /// `PAM_TRY_AGAIN`: preliminary password check failed.
    TryAgain,
    /// `PAM_SESSION_ERR`.
    SessionErr,
    /// `PAM_CRED_ERR`, `PAM_CRED_UNAVAIL`, `PAM_CRED_EXPIRED`.
    CredErr,
    /// Any other code (system, buffer, module loading errors ...).
    Other(i32),
}

impl PamErrorKind {
    /// Maps a raw Linux-PAM return code (never `PAM_SUCCESS`).
    pub fn from_code(code: i32) -> Self {
        match code {
            7 => Self::AuthErr,
            10 => Self::UserUnknown,
            11 => Self::MaxTries,
            12 => Self::NewAuthtokRequired,
            13 => Self::AcctExpired,
            6 => Self::PermDenied,
            8 => Self::CredInsufficient,
            9 => Self::AuthinfoUnavail,
            19 => Self::ConvErr,
            26 => Self::Abort,
            20 => Self::AuthtokErr,
            21 => Self::AuthtokRecoveryErr,
            22 => Self::AuthtokLockBusy,
            24 => Self::TryAgain,
            14 => Self::SessionErr,
            15..=17 => Self::CredErr,
            other => Self::Other(other),
        }
    }
}

/// Error of a PAM call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PamError {
    /// Classified result code.
    pub kind: PamErrorKind,
    /// Human readable text (from `pam_strerror` for the system backend).
    pub message: String,
}

impl PamError {
    /// Creates an error from a kind and a message.
    pub fn new(kind: PamErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

impl fmt::Display for PamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({:?})", self.message, self.kind)
    }
}

impl std::error::Error for PamError {}

/// Action for `pam_setcred`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredAction {
    /// `PAM_ESTABLISH_CRED`, at login.
    Establish,
    /// `PAM_DELETE_CRED`, at logout.
    Delete,
    /// `PAM_REINITIALIZE_CRED`, after unlocking a locked session.
    Reinitialize,
    /// `PAM_REFRESH_CRED`.
    Refresh,
}

/// Items that a front end may set on a transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item<'a> {
    /// `PAM_TTY`, e.g. `tty7`.
    Tty(&'a str),
    /// `PAM_RHOST`.
    RemoteHost(&'a str),
    /// `PAM_RUSER`: the user asking (polkit agent, lock screen owner).
    RemoteUser(&'a str),
    /// `PAM_USER`.
    User(&'a str),
}

/// The conversation was aborted by the front end (cancel, disconnect,
/// invalid answer). PAM sees `PAM_CONV_ERR`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConvError;

impl fmt::Display for ConvError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("conversation aborted")
    }
}

impl std::error::Error for ConvError {}

/// The front end side of a PAM conversation. PAM calls these from inside
/// `authenticate`, `chauthtok` and the other operations; the calls block
/// until the user answered.
pub trait Converse: Send {
    /// A question. `echo` is false for passwords (`PAM_PROMPT_ECHO_OFF`).
    fn prompt(&mut self, echo: bool, text: &str) -> Result<Secret, ConvError>;
    /// An informational message (`PAM_TEXT_INFO`).
    fn info(&mut self, text: &str) -> Result<(), ConvError>;
    /// An error message (`PAM_ERROR_MSG`).
    fn error(&mut self, text: &str) -> Result<(), ConvError>;
}

/// A started PAM transaction (`pam_handle_t` or a stand-in).
///
/// Linux-PAM handles carry no thread affinity, so an implementation may be
/// moved between threads, but calls are never concurrent (`&mut self`).
pub trait Pam: Send {
    /// `pam_set_item` for the items a front end needs.
    fn set_item(&mut self, item: Item<'_>) -> Result<(), PamError>;
    /// Current `PAM_USER`; modules may have changed or canonicalised it.
    fn user(&self) -> Option<String>;
    /// `pam_authenticate`. Failure delays configured by the modules are
    /// served inside this call; front ends must not shorten them.
    fn authenticate(&mut self, disallow_null: bool) -> Result<(), PamError>;
    /// `pam_acct_mgmt`.
    fn acct_mgmt(&mut self, disallow_null: bool) -> Result<(), PamError>;
    /// `pam_chauthtok`; with `expired_only` the `PAM_CHANGE_EXPIRED_AUTHTOK`
    /// flag is passed, as login front ends do after `NewAuthtokRequired`.
    fn chauthtok(&mut self, expired_only: bool) -> Result<(), PamError>;
    /// `pam_setcred`.
    fn setcred(&mut self, action: CredAction) -> Result<(), PamError>;
    /// `pam_open_session`.
    fn open_session(&mut self) -> Result<(), PamError>;
    /// `pam_close_session`.
    fn close_session(&mut self) -> Result<(), PamError>;
    /// `pam_putenv` with `NAME=value`.
    fn putenv(&mut self, name: &str, value: &str) -> Result<(), PamError>;
    /// `pam_getenvlist` as pairs.
    fn env(&self) -> Vec<(String, String)>;
}

/// Starts transactions. The system backend loads `/etc/pam.d/<service>`;
/// the mock backend answers from a fixed account list.
pub trait PamFactory: Send + Sync {
    /// `pam_start`. `user` may be `None`, PAM then asks for it.
    fn start(
        &self,
        service: &str,
        user: Option<&str>,
        conv: Box<dyn Converse>,
    ) -> Result<Box<dyn Pam>, PamError>;
}

/// Splits `NAME=value` entries as returned by `pam_getenvlist`. Entries
/// without `=` or with an empty name are dropped.
pub fn split_env_entry(entry: &str) -> Option<(String, String)> {
    let (k, v) = entry.split_once('=')?;
    if k.is_empty() {
        return None;
    }
    Some((k.to_owned(), v.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_map() {
        assert_eq!(PamErrorKind::from_code(7), PamErrorKind::AuthErr);
        assert_eq!(
            PamErrorKind::from_code(12),
            PamErrorKind::NewAuthtokRequired
        );
        assert_eq!(PamErrorKind::from_code(16), PamErrorKind::CredErr);
        assert_eq!(PamErrorKind::from_code(4), PamErrorKind::Other(4));
    }

    #[test]
    fn env_entries_split() {
        assert_eq!(
            split_env_entry("A=b=c"),
            Some(("A".to_owned(), "b=c".to_owned()))
        );
        assert_eq!(split_env_entry("=x"), None);
        assert_eq!(split_env_entry("novalue"), None);
    }

    #[test]
    fn error_display_has_message() {
        let e = PamError::new(PamErrorKind::AuthErr, "Authentication failure");
        assert!(e.to_string().contains("Authentication failure"));
    }
}
