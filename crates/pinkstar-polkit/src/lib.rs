// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! polkit authentication agent of the PinkStarOS desktop (D-Bus part).
//!
//! [`Agent::start`] exports `org.freedesktop.PolicyKit1.AuthenticationAgent`
//! and registers it with the polkit authority for the own login session.
//! When polkitd calls `BeginAuthentication`, the identities are resolved to
//! users (groups expanded), the dialog chooses one through the
//! [`AuthFrontend`] trait, and the official setuid helper
//! `polkit-agent-helper-1` runs PAM ([`helper`] documents its line
//! protocol). Answers travel as [`pinkstar_auth::Secret`], are written to
//! the helper and wiped; they are never logged. Without a frontend every
//! request is cancelled cleanly.
//!
//! There is deliberately no program here yet: an agent without a dialog
//! would only cancel requests that a terminal agent (pkexec) could answer.

mod agent;
mod frontend;
pub mod helper;
pub mod identity;
mod oneshot;
mod session;

pub use agent::{
    Agent, AgentConfig, AgentError, Bus, IdentityResolver, Subject, AGENT_PATH, AUTHORITY_NAME,
};
pub use frontend::{
    channel_frontend, AgentEvent, AgentEvents, AuthFrontend, AuthId, AuthRequest, ChannelFrontend,
    IdentityReply, Outcome, Prompt, PromptReply,
};
pub use helper::HelperCommand;
pub use identity::{Identity, RawIdentity};
