// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Logic of the PinkStarOS file manager, without any user interface.
//!
//! The file manager, the file dialog and the desktop build on these parts:
//!
//! - [`listing`]: directory listings in batches, sorting, filtering.
//! - [`jobs`]: copy, move, delete and friends as cancellable jobs.
//! - [`trash`]: the freedesktop.org Trash specification.
//! - [`drives`]: UDisks2 volumes over D-Bus.
//! - [`places`]: sidebar places and GTK bookmarks.
//! - [`search`]: recursive name search.
//! - [`thumbnails`]: the Thumbnail Managing Standard.
//! - [`props`]: selection summaries, permissions and "Open with".
//!
//! Long operations never spawn threads on their own (except the thumbnail
//! pool, whose purpose is exactly that): the caller drives them from a
//! worker thread and cancels through a [`CancelToken`].

pub mod cancel;
pub mod drives;
pub mod info;
pub mod jobs;
pub mod listing;
mod md5;
pub mod phones;
pub mod places;
pub mod props;
pub mod search;
pub mod sys;
pub mod thumbnails;
pub mod trash;

pub use cancel::CancelToken;
pub use info::{FileInfo, FileKind, InfoOptions};
pub use sys::OwnerCache;
