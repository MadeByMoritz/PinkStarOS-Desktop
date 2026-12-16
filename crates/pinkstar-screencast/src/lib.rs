// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Screens and windows of the desktop as PipeWire video streams, for
//! programs that share or record the screen.
//!
//! [`start`] runs a thread with its own connection to the compositor and
//! to PipeWire. The compositor renders every changed picture directly into
//! a buffer of the stream: a GPU buffer where the receiving program can
//! take one, shared memory otherwise. A picture that does not change costs
//! nothing.

mod format;
mod stream;
mod wl;

use std::sync::mpsc;
use std::time::Duration;

/// What is shared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// A screen by its connector, such as `eDP-1`.
    Screen(String),
    /// A window by its number in the compositor.
    Window(u64),
}

/// How a program finds the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Info {
    /// Node in the PipeWire graph.
    pub node: u32,
    pub width: u32,
    pub height: u32,
}

/// A running stream; dropping it ends the stream.
pub struct Cast {
    pub info: Info,
    stop: pipewire::channel::Sender<()>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Cast {
    /// Whether the stream still runs. It ends by itself when its window
    /// closes or its screen is unplugged.
    pub fn running(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }
}

impl Drop for Cast {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// PipeWire answers within this time or not at all.
const START: Duration = Duration::from_secs(5);

/// Starts sharing `source`, with the pointer in the picture if `cursor`.
/// `ended` is called when the stream stops by itself.
pub fn start(
    source: Source,
    cursor: bool,
    ended: impl FnOnce() + Send + 'static,
) -> Result<Cast, String> {
    let (stop, stopped) = pipewire::channel::channel();
    let (tell, told) = mpsc::channel();
    let thread = std::thread::Builder::new()
        .name("pinkstar-screencast".into())
        .spawn(move || {
            let failed = tell.clone();
            match stream::run(&source, cursor, stopped, tell) {
                Ok(stream::End::Asked) => {}
                Ok(stream::End::Gone) => ended(),
                Err(e) => {
                    tracing::warn!("screen sharing ended: {e}");
                    // Nobody listens any more once the stream has started.
                    let _ = failed.send(Err(e));
                    ended();
                }
            }
        })
        .map_err(|e| e.to_string())?;
    match told.recv_timeout(START) {
        Ok(Ok(info)) => Ok(Cast {
            info,
            stop,
            thread: Some(thread),
        }),
        Ok(Err(e)) => Err(e),
        Err(_) => {
            let _ = stop.send(());
            Err("PipeWire did not answer".into())
        }
    }
}
