// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! What the page about programs that start with the session shows.

/// One of those programs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Startup {
    /// File name of its entry.
    pub file: String,
    pub name: String,
    pub icon: Option<String>,
    pub command: String,
    pub enabled: bool,
    /// The user added it and can take it away again.
    pub own: bool,
}
