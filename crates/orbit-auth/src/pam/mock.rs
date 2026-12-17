// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! In-memory PAM stand-in for tests and the explicit test mode of the
//! greeter daemon. It is never used unless a caller constructs it.
//!
//! It mimics the conversation of a typical `pam_unix` stack: user name
//! prompt when none is set, hidden password prompt, failure delay, expired
//! passwords that must be changed with a new password typed twice.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use super::types::{Converse, CredAction, Item, Pam, PamError, PamErrorKind, PamFactory};
use crate::secret::Secret;

/// One fake account.
#[derive(Debug)]
pub struct MockAccount {
    /// Login name.
    pub name: String,
    /// Password.
    pub password: Secret,
    /// The password has expired and must be changed at login.
    pub expired: bool,
    /// The account is locked (`pam_acct_mgmt` fails).
    pub locked: bool,
}

impl MockAccount {
    /// An ordinary account.
    pub fn new(name: &str, password: &str) -> Self {
        Self {
            name: name.to_owned(),
            password: Secret::from(password),
            expired: false,
            locked: false,
        }
    }
}

/// Calls recorded by the mock, for assertions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MockCall {
    /// `pam_start` with service and user.
    Start(String, Option<String>),
    /// `pam_authenticate` result.
    Authenticate(bool),
    /// `pam_acct_mgmt`.
    AcctMgmt,
    /// `pam_chauthtok` result.
    Chauthtok(bool),
    /// `pam_setcred`.
    Setcred(CredAction),
    /// `pam_open_session`.
    OpenSession,
    /// `pam_close_session`.
    CloseSession,
    /// `pam_end`.
    End,
}

#[derive(Debug, Default)]
struct Shared {
    accounts: Vec<MockAccount>,
    calls: Vec<MockCall>,
}

/// Factory for mock transactions; clones share accounts and call log.
#[derive(Debug, Clone)]
pub struct MockPam {
    shared: Arc<Mutex<Shared>>,
    fail_delay: Duration,
}

impl MockPam {
    /// A mock with the given accounts and failure delay.
    pub fn new(accounts: Vec<MockAccount>, fail_delay: Duration) -> Self {
        Self {
            shared: Arc::new(Mutex::new(Shared {
                accounts,
                calls: Vec::new(),
            })),
            fail_delay,
        }
    }

    /// The accounts of the greeter test mode: `alice` (password `alice`),
    /// `bob` (password `bob`, expired) and `carol` (locked).
    pub fn demo(fail_delay: Duration) -> Self {
        let mut bob = MockAccount::new("bob", "bob");
        bob.expired = true;
        let mut carol = MockAccount::new("carol", "carol");
        carol.locked = true;
        Self::new(
            vec![MockAccount::new("alice", "alice"), bob, carol],
            fail_delay,
        )
    }

    /// Names of all accounts.
    pub fn account_names(&self) -> Vec<String> {
        self.lock()
            .accounts
            .iter()
            .map(|a| a.name.clone())
            .collect()
    }

    /// The calls made so far.
    pub fn calls(&self) -> Vec<MockCall> {
        self.lock().calls.clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl PamFactory for MockPam {
    fn start(
        &self,
        service: &str,
        user: Option<&str>,
        conv: Box<dyn Converse>,
    ) -> Result<Box<dyn Pam>, PamError> {
        self.lock()
            .calls
            .push(MockCall::Start(service.to_owned(), user.map(str::to_owned)));
        Ok(Box::new(MockHandle {
            factory: self.clone(),
            conv,
            user: user.map(str::to_owned),
            env: Vec::new(),
            authenticated: false,
        }))
    }
}

struct MockHandle {
    factory: MockPam,
    conv: Box<dyn Converse>,
    user: Option<String>,
    env: Vec<(String, String)>,
    authenticated: bool,
}

fn conv_err() -> PamError {
    PamError::new(PamErrorKind::ConvErr, "Conversation error")
}

impl MockHandle {
    fn record(&self, call: MockCall) {
        self.factory.lock().calls.push(call);
    }

    fn fail(&self, kind: PamErrorKind, msg: &str) -> PamError {
        // Like libpam, the delay is served before the failure is reported.
        if !self.factory.fail_delay.is_zero() {
            std::thread::sleep(self.factory.fail_delay);
        }
        PamError::new(kind, msg)
    }
}

impl Pam for MockHandle {
    fn set_item(&mut self, item: Item<'_>) -> Result<(), PamError> {
        if let Item::User(u) = item {
            self.user = Some(u.to_owned());
        }
        Ok(())
    }

    fn user(&self) -> Option<String> {
        self.user.clone()
    }

    fn authenticate(&mut self, _disallow_null: bool) -> Result<(), PamError> {
        if self.user.is_none() {
            let name = self.conv.prompt(true, "login:").map_err(|_| conv_err())?;
            let name = name.expose_str().unwrap_or_default().trim().to_owned();
            self.user = Some(name);
        }
        let password = self
            .conv
            .prompt(false, "Password: ")
            .map_err(|_| conv_err())?;
        let user = self.user.clone().unwrap_or_default();
        let ok = self
            .factory
            .lock()
            .accounts
            .iter()
            .any(|a| a.name == user && a.password.ct_eq(password.expose()));
        self.record(MockCall::Authenticate(ok));
        if ok {
            self.authenticated = true;
            Ok(())
        } else {
            Err(self.fail(PamErrorKind::AuthErr, "Authentication failure"))
        }
    }

    fn acct_mgmt(&mut self, _disallow_null: bool) -> Result<(), PamError> {
        self.record(MockCall::AcctMgmt);
        let user = self.user.clone().unwrap_or_default();
        let shared = self.factory.lock();
        let Some(acct) = shared.accounts.iter().find(|a| a.name == user) else {
            return Err(PamError::new(PamErrorKind::UserUnknown, "User not known"));
        };
        if acct.locked {
            return Err(PamError::new(
                PamErrorKind::AcctExpired,
                "User account has expired",
            ));
        }
        if acct.expired {
            return Err(PamError::new(
                PamErrorKind::NewAuthtokRequired,
                "Authentication token is no longer valid; new one required",
            ));
        }
        Ok(())
    }

    fn chauthtok(&mut self, _expired_only: bool) -> Result<(), PamError> {
        if !self.authenticated {
            return Err(PamError::new(PamErrorKind::PermDenied, "Permission denied"));
        }
        self.conv
            .info("You are required to change your password immediately (administrator enforced).")
            .map_err(|_| conv_err())?;
        let first = self
            .conv
            .prompt(false, "New password: ")
            .map_err(|_| conv_err())?;
        let second = self
            .conv
            .prompt(false, "Retype new password: ")
            .map_err(|_| conv_err())?;
        if first.is_empty() || !first.ct_eq(second.expose()) {
            self.conv
                .error("Sorry, passwords do not match.")
                .map_err(|_| conv_err())?;
            self.record(MockCall::Chauthtok(false));
            return Err(PamError::new(
                PamErrorKind::AuthtokErr,
                "Authentication token manipulation error",
            ));
        }
        let user = self.user.clone().unwrap_or_default();
        if let Some(acct) = self
            .factory
            .lock()
            .accounts
            .iter_mut()
            .find(|a| a.name == user)
        {
            acct.password = first;
            acct.expired = false;
        }
        self.record(MockCall::Chauthtok(true));
        Ok(())
    }

    fn setcred(&mut self, action: CredAction) -> Result<(), PamError> {
        self.record(MockCall::Setcred(action));
        Ok(())
    }

    fn open_session(&mut self) -> Result<(), PamError> {
        self.record(MockCall::OpenSession);
        self.env
            .push(("XDG_SESSION_ID".to_owned(), "mock-1".to_owned()));
        Ok(())
    }

    fn close_session(&mut self) -> Result<(), PamError> {
        self.record(MockCall::CloseSession);
        Ok(())
    }

    fn putenv(&mut self, name: &str, value: &str) -> Result<(), PamError> {
        self.env.retain(|(k, _)| k != name);
        self.env.push((name.to_owned(), value.to_owned()));
        Ok(())
    }

    fn env(&self) -> Vec<(String, String)> {
        self.env.clone()
    }
}

impl Drop for MockHandle {
    fn drop(&mut self) {
        self.record(MockCall::End);
    }
}
