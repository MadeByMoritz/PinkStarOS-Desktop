// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! PAM: backend-independent types, the system binding and a mock.

pub mod mock;
#[cfg(feature = "pam")]
pub mod system;
mod types;

pub use mock::{MockAccount, MockCall, MockPam};
#[cfg(feature = "pam")]
pub use system::SystemPam;
pub use types::{
    split_env_entry, ConvError, Converse, CredAction, Item, Pam, PamError, PamErrorKind, PamFactory,
};
