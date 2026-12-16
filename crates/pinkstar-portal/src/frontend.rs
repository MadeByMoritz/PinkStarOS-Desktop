// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The interface between the D-Bus service and the dialogs.
//!
//! The service turns each portal call into a [`DialogRequest`] and hands it
//! to a [`DialogFrontend`] together with a [`Reply`]. The frontend shows
//! its dialog and sends a [`DialogResponse`] through the reply. A reply
//! dropped without an answer, or no frontend at all, makes the service
//! answer the portal call with response code 2 ("other"), so applications
//! never hang.
//!
//! [`ChannelFrontend`] is the frontend for a UI process with a calloop
//! loop: requests arrive in a queue whose eventfd is readable while
//! something waits, the same pattern as the `EventReceiver` of
//! `pinkstar-system`.

use std::{
    collections::VecDeque,
    io,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use rustix::event::{EventfdFlags, PollFd, PollFlags};

pub use crate::oneshot::Reply;

/// Identifies one request between `present` and `close`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RequestId(pub u64);

/// The window an application wants the dialog attached to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParentWindow {
    /// None given.
    None,
    /// `wayland:<handle>` from `xdg_foreign` export.
    Wayland(String),
    /// `x11:<hex window id>`.
    X11(u32),
    /// Anything else, passed through unchanged.
    Other(String),
}

impl ParentWindow {
    /// Parses the `parent_window` argument of the portal methods.
    pub fn parse(s: &str) -> Self {
        if s.is_empty() {
            Self::None
        } else if let Some(h) = s.strip_prefix("wayland:") {
            Self::Wayland(h.to_owned())
        } else if let Some(id) = s
            .strip_prefix("x11:")
            .and_then(|h| u32::from_str_radix(h.trim_start_matches("0x"), 16).ok())
        {
            Self::X11(id)
        } else {
            Self::Other(s.to_owned())
        }
    }
}

/// What every request carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequestInfo {
    /// Request id.
    pub id: RequestId,
    /// Application id (desktop file id without `.desktop`), empty for
    /// unsandboxed callers that do not set one.
    pub app_id: String,
    /// Parent window to attach the dialog to.
    pub parent_window: ParentWindow,
    /// Block the parent window while the dialog is open.
    pub modal: bool,
}

/// One pattern of a file filter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FilterRule {
    /// A glob such as `*.png` (case-insensitive as in GTK).
    Glob(String),
    /// A MIME type such as `image/png` or `image/*`.
    Mime(String),
}

/// A named file filter (`"Images" = *.png, image/jpeg`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileFilter {
    /// Name shown in the filter list.
    pub name: String,
    /// Patterns, any of which matches.
    pub rules: Vec<FilterRule>,
}

/// An extra choice in a file dialog: a combo box (with options) or a check
/// box (without).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    /// Id sent back in the result.
    pub id: String,
    /// Label.
    pub label: String,
    /// `(id, label)` options; empty for a check box (`"true"`/`"false"`).
    pub options: Vec<(String, String)>,
    /// Initially selected option id.
    pub initial: String,
}

/// Arguments common to the three file chooser calls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileDialog {
    /// Common request data.
    pub info: RequestInfo,
    /// Window title.
    pub title: String,
    /// Label of the accept button, `None` for the default.
    pub accept_label: Option<String>,
    /// Filters to offer.
    pub filters: Vec<FileFilter>,
    /// Filter selected initially.
    pub current_filter: Option<FileFilter>,
    /// Extra choices.
    pub choices: Vec<Choice>,
    /// Folder to start in.
    pub current_folder: Option<PathBuf>,
}

/// A dialog to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DialogRequest {
    /// Open one or more files or folders.
    OpenFile {
        /// Common file dialog data.
        dialog: FileDialog,
        /// Allow selecting several.
        multiple: bool,
        /// Select folders instead of files.
        directory: bool,
    },
    /// Save one file.
    SaveFile {
        /// Common file dialog data.
        dialog: FileDialog,
        /// Suggested file name.
        current_name: Option<String>,
        /// The file being saved again ("Save as" of an existing file).
        current_file: Option<PathBuf>,
    },
    /// Save several files into one folder that the user picks.
    SaveFiles {
        /// Common file dialog data.
        dialog: FileDialog,
        /// Names of the files to save.
        files: Vec<PathBuf>,
    },
    /// Confirm or choose a screenshot (interactive, or not yet permitted).
    Screenshot {
        /// Common request data.
        info: RequestInfo,
        /// The application asked for interactive options.
        interactive: bool,
    },
    /// Pick a colour from the screen.
    PickColor {
        /// Common request data.
        info: RequestInfo,
    },
    /// Ask whether to grant an application access to something.
    Access {
        /// Common request data.
        info: RequestInfo,
        /// Title.
        title: String,
        /// Subtitle.
        subtitle: String,
        /// Body text.
        body: String,
        /// Label of the deny button.
        deny_label: Option<String>,
        /// Label of the grant button.
        grant_label: Option<String>,
        /// Icon name.
        icon: Option<String>,
        /// Extra choices.
        choices: Vec<Choice>,
    },
    /// Choose the screen or window a program gets to see.
    ScreenCast {
        /// Common request data.
        info: RequestInfo,
        /// Screens may be chosen.
        screens: bool,
        /// Windows may be chosen.
        windows: bool,
    },
    /// Ask whether to share the user's name and picture.
    Account {
        /// Common request data.
        info: RequestInfo,
        /// Reason given by the application.
        reason: Option<String>,
        /// What would be shared.
        user: UserInfo,
    },
}

impl DialogRequest {
    /// The common request data.
    pub fn info(&self) -> &RequestInfo {
        match self {
            Self::OpenFile { dialog, .. }
            | Self::SaveFile { dialog, .. }
            | Self::SaveFiles { dialog, .. } => &dialog.info,
            Self::Screenshot { info, .. }
            | Self::PickColor { info }
            | Self::Access { info, .. }
            | Self::ScreenCast { info, .. }
            | Self::Account { info, .. } => info,
        }
    }
}

/// The user's public identity for the account portal.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UserInfo {
    /// Login name.
    pub id: String,
    /// Real name.
    pub name: String,
    /// Picture as a `file://` URI, empty if none.
    pub image: String,
}

/// The result of a file dialog.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileSelection {
    /// Selected files as absolute paths.
    pub files: Vec<PathBuf>,
    /// `(choice id, option id)` for every choice.
    pub choices: Vec<(String, String)>,
    /// Filter that was selected.
    pub current_filter: Option<FileFilter>,
    /// The application may write to the files (the "read only" box was
    /// not ticked).
    pub writable: bool,
}

/// A screen or window to share.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShareTarget {
    /// A screen by its connector.
    Screen(String),
    /// A window by its number in the compositor.
    Window(u64),
}

/// The answer of a frontend.
#[derive(Clone, Debug, PartialEq)]
pub enum DialogResponse {
    /// The user dismissed the dialog (response code 1).
    Cancelled,
    /// Files chosen.
    Files(FileSelection),
    /// The user allowed the screenshot (taken by the service).
    ScreenshotAllowed,
    /// A colour in sRGB, each channel 0.0 to 1.0.
    Color(f64, f64, f64),
    /// Access granted, with the selected choices.
    Granted(Vec<(String, String)>),
    /// Sharing the account information allowed.
    AccountShared,
    /// What to share of the screen.
    Share(ShareTarget),
}

/// Shows dialogs. Implementations must not block: answer later through the
/// reply.
pub trait DialogFrontend: Send + Sync + 'static {
    /// Shows a dialog. Dropping `reply` unanswered means "cannot show it",
    /// and the application gets response code 2.
    fn present(&self, request: DialogRequest, reply: Reply<DialogResponse>);

    /// The application closed the request; hide the dialog. Answers sent
    /// afterwards are ignored.
    fn close(&self, id: RequestId);
}

/// What [`ChannelFrontend`] delivers to the UI.
pub enum FrontendEvent {
    /// Show a dialog and answer through `reply`.
    Present {
        /// The dialog.
        request: Box<DialogRequest>,
        /// Where the answer goes.
        reply: Reply<DialogResponse>,
    },
    /// Close the dialog of this request.
    Close(RequestId),
}

impl std::fmt::Debug for FrontendEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Present { request, .. } => f.debug_tuple("Present").field(request).finish(),
            Self::Close(id) => f.debug_tuple("Close").field(id).finish(),
        }
    }
}

struct Queue {
    items: Mutex<VecDeque<FrontendEvent>>,
    wake: OwnedFd,
}

fn lock(m: &Mutex<VecDeque<FrontendEvent>>) -> std::sync::MutexGuard<'_, VecDeque<FrontendEvent>> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A frontend that forwards everything into a queue for a UI thread.
#[derive(Clone)]
pub struct ChannelFrontend {
    queue: Arc<Queue>,
}

/// The UI side of [`ChannelFrontend`]: watch [`AsFd::as_fd`] for
/// readability and call [`FrontendEvents::drain`]. Dropping it drops all
/// queued replies, which answers their requests with code 2.
pub struct FrontendEvents {
    queue: Arc<Queue>,
}

/// Creates a connected frontend and its event queue.
pub fn channel_frontend() -> io::Result<(ChannelFrontend, FrontendEvents)> {
    let wake = rustix::event::eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?;
    let queue = Arc::new(Queue {
        items: Mutex::new(VecDeque::new()),
        wake,
    });
    Ok((
        ChannelFrontend {
            queue: queue.clone(),
        },
        FrontendEvents { queue },
    ))
}

impl ChannelFrontend {
    fn push(&self, event: FrontendEvent) {
        // Without a receiver the event (and its reply) is dropped, which
        // answers the request with code 2.
        if Arc::strong_count(&self.queue) < 2 {
            return;
        }
        lock(&self.queue.items).push_back(event);
        let _ = rustix::io::write(&self.queue.wake, &1u64.to_ne_bytes());
    }
}

impl DialogFrontend for ChannelFrontend {
    fn present(&self, request: DialogRequest, reply: Reply<DialogResponse>) {
        self.push(FrontendEvent::Present {
            request: Box::new(request),
            reply,
        });
    }

    fn close(&self, id: RequestId) {
        self.push(FrontendEvent::Close(id));
    }
}

impl FrontendEvents {
    fn clear(&self) {
        let mut buf = [0u8; 8];
        let _ = rustix::io::read(&self.queue.wake, &mut buf);
    }

    /// Takes everything queued.
    pub fn drain(&self) -> Vec<FrontendEvent> {
        let mut q = lock(&self.queue.items);
        self.clear();
        q.drain(..).collect()
    }

    /// Waits up to `timeout` for the next event.
    pub fn recv_timeout(&self, timeout: Duration) -> Option<FrontendEvent> {
        let deadline = Instant::now() + timeout;
        loop {
            {
                let mut q = lock(&self.queue.items);
                if let Some(e) = q.pop_front() {
                    if q.is_empty() {
                        self.clear();
                    }
                    return Some(e);
                }
            }
            let left = deadline.checked_duration_since(Instant::now())?;
            let ts = rustix::event::Timespec::try_from(left).ok()?;
            let mut fds = [PollFd::new(&self.queue.wake, PollFlags::IN)];
            match rustix::event::poll(&mut fds, Some(&ts)) {
                Ok(_) | Err(rustix::io::Errno::INTR) => {}
                Err(_) => return None,
            }
        }
    }
}

impl AsFd for FrontendEvents {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.queue.wake.as_fd()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parent_windows() {
        assert_eq!(ParentWindow::parse(""), ParentWindow::None);
        assert_eq!(
            ParentWindow::parse("wayland:abc-123"),
            ParentWindow::Wayland("abc-123".into())
        );
        assert_eq!(ParentWindow::parse("x11:1a2b"), ParentWindow::X11(0x1a2b));
        assert_eq!(ParentWindow::parse("x11:0x10"), ParentWindow::X11(0x10));
        assert_eq!(
            ParentWindow::parse("x11:zz"),
            ParentWindow::Other("x11:zz".into())
        );
    }

    fn info() -> RequestInfo {
        RequestInfo {
            id: RequestId(1),
            app_id: String::new(),
            parent_window: ParentWindow::None,
            modal: true,
        }
    }

    #[test]
    fn channel_delivers_and_drops() -> io::Result<()> {
        let (fe, events) = channel_frontend()?;
        let (reply, answer) = crate::oneshot::channel();
        fe.present(DialogRequest::PickColor { info: info() }, reply);
        fe.close(RequestId(1));
        let got = events.drain();
        assert_eq!(got.len(), 2);
        let mut it = got.into_iter();
        if let Some(FrontendEvent::Present { reply, request }) = it.next() {
            assert_eq!(request.info().id, RequestId(1));
            assert!(reply.send(DialogResponse::Color(1.0, 0.0, 0.5)).is_ok());
        } else {
            panic!("expected Present");
        }
        assert!(matches!(
            it.next(),
            Some(FrontendEvent::Close(RequestId(1)))
        ));
        assert_eq!(
            zbus::block_on(answer.recv()),
            Some(DialogResponse::Color(1.0, 0.0, 0.5))
        );
        assert!(events.recv_timeout(Duration::from_millis(5)).is_none());

        // Without the UI side, requests are answered with "other" at once.
        drop(events);
        let (reply, answer) = crate::oneshot::channel();
        fe.present(DialogRequest::PickColor { info: info() }, reply);
        assert_eq!(zbus::block_on(answer.recv()), None);
        Ok(())
    }
}
