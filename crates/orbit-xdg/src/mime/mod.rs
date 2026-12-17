// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Shared MIME-info database and MIME application associations.

mod assoc;
mod db;
pub mod glob;
mod magic;

pub use assoc::MimeApps;
pub use db::{GuessMode, MimeDb};
pub use magic::MagicError;

/// Type of directories.
pub const DIRECTORY: &str = "inode/directory";
/// Type of symbolic links that are not followed.
pub const SYMLINK: &str = "inode/symlink";
/// Generic binary data.
pub const OCTET_STREAM: &str = "application/octet-stream";
/// Generic text.
pub const TEXT_PLAIN: &str = "text/plain";
/// Empty regular files without a better match.
pub const ZERO_SIZE: &str = "application/x-zerosize";
