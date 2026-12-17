// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! freedesktop.org foundations shared by the PinkStarOS desktop programs.
//!
//! Everything here is plain logic without any user interface: the start
//! menu, the panel, the file manager and the file dialog build on it.
//!
//! - [`basedir`]: XDG Base Directory Specification and `user-dirs.dirs`.
//! - [`desktop_entry`]: Desktop Entry Specification parser and `Exec` expansion.
//! - [`autostart`]: programs that start with the session.
//! - [`apps`]: application index, menu categories, search and recently used apps.
//! - [`mime`]: shared-mime-info database and `mimeapps.list` handling.
//! - [`icons`]: Icon Theme Specification lookup.
//! - [`keyfile`]: the shared key file syntax (`[Group]`, `Key[locale]=Value`).
//! - [`launch`]: detached process start without a shell.
//!
//! Functions that depend on the process environment come in two flavours: one
//! reading the real environment and one taking an [`Env`] lookup, so tests and
//! sandboxes can inject their own values without touching global state.

pub mod apps;
pub mod autostart;
pub mod basedir;
pub mod desktop_entry;
pub mod icons;
pub mod keyfile;
pub mod launch;
pub mod locale;
pub mod mime;
pub mod uri;

pub use apps::{AppIndex, MenuCategory, RecentApps};
pub use basedir::{BaseDirs, Env, UserDir, UserDirs};
pub use desktop_entry::{DesktopAction, DesktopEntry, DesktopEntryError, ExecError};
pub use icons::IconLookup;
pub use launch::{launch_entry, spawn_detached, LaunchError, LaunchOptions};
pub use locale::Locale;
pub use mime::{GuessMode, MimeApps, MimeDb};
