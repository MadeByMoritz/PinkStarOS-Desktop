// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Authentication foundations of the PinkStarOS desktop, shared by the
//! greeter daemon, the graphical greeter, the lock screen and the polkit
//! agent:
//!
//! - [`pam`]: a small safe binding to Linux-PAM plus a mock backend,
//! - `finger`: which fingerprints `fprintd` knows, adding and removing them,
//! - [`flow`]: the authenticate / account / expired-password sequence,
//! - [`transaction`]: the conversation as a pollable state machine,
//! - [`secret`]: a wiped-on-drop container for passwords,
//! - [`users`]: AccountsService and password database user lists, avatars,
//! - [`protocol`]: the line-based JSON protocol of `orbit-greeterd`.

#[cfg(feature = "accounts")]
pub mod finger;
pub mod flow;
pub mod pam;
pub mod protocol;
pub mod secret;
pub mod transaction;
pub mod users;

pub use flow::{AuthFailure, FailureReason, FlowOptions};
pub use secret::Secret;
pub use transaction::{Event, State, Transaction, TransactionOptions};
