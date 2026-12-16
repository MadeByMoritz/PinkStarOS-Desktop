// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! IPC protocol of the PinkStarOS compositor.
//!
//! Messages are JSON objects, one per line, over a Unix stream socket. The
//! same action strings are used in the key bindings of `compositor.toml`, so
//! the parser lives here and is shared by the compositor and `pinkstarctl`.

mod action;
pub mod client;

pub use action::{quote_word, split_words, Action, Direction, ParseActionError};

use serde::{Deserialize, Serialize};

/// Environment variable that overrides the socket path.
pub const SOCKET_ENV: &str = "PINKSTAR_SOCKET";

/// Default socket location: `$XDG_RUNTIME_DIR/pinkstaros/comp.sock`.
pub fn socket_path() -> Option<std::path::PathBuf> {
    if let Some(path) = std::env::var_os(SOCKET_ENV).filter(|p| !p.is_empty()) {
        return Some(path.into());
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").filter(|p| !p.is_empty())?;
    Some(
        std::path::Path::new(&runtime)
            .join("pinkstaros")
            .join("comp.sock"),
    )
}

/// A request from a client to the compositor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "kebab-case")]
pub enum Request {
    /// Snapshot of outputs, desktops and windows.
    State,
    /// Keep the connection open and receive events.
    Subscribe,
    /// Run an action, written like in the key bindings.
    Action { action: String },
    /// Write a PNG of an output (the first one if `output` is missing).
    Screenshot {
        path: String,
        #[serde(default)]
        output: Option<String>,
        /// Headless only: the frame last presented instead of a fresh one,
        /// for tests that check that the compositor drew on its own.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        presented: bool,
    },
    /// Headless tests only: type a key combination like `Super+Left`;
    /// `Super-down` and `Super-up` only press or release.
    InjectKey { combo: String },
    /// Headless tests only: move the pointer to a position and, with a
    /// `button` ("left", "middle", "right"), click there; "left-down" and
    /// "left-up" (likewise for the others) only press or release, for
    /// drags. `scroll` turns the wheel by that many notches (positive is
    /// down).
    InjectPointer {
        x: f64,
        y: f64,
        #[serde(default)]
        button: Option<String>,
        #[serde(default)]
        scroll: i32,
    },
    /// Headless tests only: plug in or unplug the virtual output `name`
    /// (`HEADLESS-1` to `HEADLESS-9`), like a monitor cable.
    InjectHotplug { name: String },
    /// Frame statistics of the recent bursts of frames (animations, drags,
    /// redrawing clients), oldest first; `reset` empties the list.
    Perf {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reset: bool,
    },
    /// Measuring only: drag a window by (`dx`, `dy`) and back within `ms`
    /// milliseconds, as the mouse would on its title bar, or with `resize`
    /// on its lower right corner.
    BenchDrag {
        window: u64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        resize: bool,
        dx: i32,
        dy: i32,
        ms: u32,
    },
    /// Reload `compositor.toml`.
    Reload,
    /// Leave the compositor cleanly.
    Quit,
}

/// The answer to a [`Request`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Response {
    pub fn ok(data: Option<serde_json::Value>) -> Self {
        Self {
            ok: true,
            data,
            error: None,
        }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            data: None,
            error: Some(message.into()),
        }
    }
}

/// Events sent to subscribed clients.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "kebab-case")]
pub enum Event {
    Focus {
        window: Option<u64>,
    },
    Desktop {
        output: String,
        desktop: u8,
    },
    /// A new window; `info` is its full state.
    WindowOpened {
        window: u64,
        info: WindowInfo,
    },
    WindowClosed {
        window: u64,
    },
    /// Any change of title, state, geometry, desktop or focus.
    WindowChanged {
        window: u64,
        info: WindowInfo,
    },
    /// A desktop switched between the free layout and tiling.
    Tiling {
        output: String,
        desktop: u8,
        tiling: bool,
    },
    OutputAdded {
        output: String,
    },
    OutputRemoved {
        output: String,
    },
    ConfigReloaded {
        warnings: Vec<String>,
    },
    /// Emitted by the `emit <name>` action, for shell components.
    Custom {
        name: String,
    },
    /// The session is locked: only the lock program's surfaces are shown.
    Locked,
    /// The lock program unlocked the session.
    Unlocked,
    /// The lock program ended without unlocking. The screen stays locked
    /// and black until a new lock program unlocks it.
    LockClientGone,
    /// Locking was asked for but could not start (e.g. the lock program
    /// is not installed). The session is NOT locked.
    LockFailed {
        reason: String,
    },
    /// A screenshot was saved (and put on the clipboard).
    ScreenshotSaved {
        path: String,
    },
    /// Screens went off (idle or `screen-off`) or came back on.
    ScreenPower {
        on: bool,
    },
}

/// State snapshot returned by [`Request::State`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StateData {
    pub outputs: Vec<OutputInfo>,
    pub windows: Vec<WindowInfo>,
    pub focused: Option<u64>,
    /// The session is locked.
    #[serde(default)]
    pub locked: bool,
    /// Name of the Wayland socket (`WAYLAND_DISPLAY`).
    #[serde(default)]
    pub wayland_display: String,
    /// X display number of XWayland once it runs (`DISPLAY=:<n>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xwayland_display: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutputInfo {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub scale: f64,
    pub refresh_mhz: i32,
    pub active_desktop: u8,
    pub desktops: Vec<DesktopInfo>,
    /// The screen is on (not blanked by idle or `screen-off`).
    #[serde(default = "powered_default")]
    pub powered: bool,
}

fn powered_default() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesktopInfo {
    pub index: u8,
    pub windows: Vec<u64>,
    /// Tiling is on; otherwise windows float freely.
    pub tiling: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub id: u64,
    pub title: String,
    pub app_id: String,
    pub output: String,
    pub desktop: u8,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub floating: bool,
    pub fullscreen: bool,
    pub maximized: bool,
    pub minimized: bool,
    pub focused: bool,
    pub keep_above: bool,
    /// Opacity of the content (terminals), 1.0 for others.
    pub opacity: f32,
    /// The window asked for attention.
    pub urgent: bool,
    pub server_decorations: bool,
    /// X11 window running through XWayland.
    pub xwayland: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_round_trip() {
        let requests = [
            Request::State,
            Request::Subscribe,
            Request::Action {
                action: "desktop 2".into(),
            },
            Request::Screenshot {
                path: "/tmp/x.png".into(),
                output: None,
                presented: false,
            },
            Request::Reload,
            Request::Quit,
        ];
        for request in requests {
            let line = serde_json::to_string(&request).unwrap_or_default();
            assert!(!line.contains('\n'));
            let back: Request = serde_json::from_str(&line).unwrap_or(Request::Quit);
            assert_eq!(back, request);
        }
    }

    #[test]
    fn request_wire_format() {
        let r: Result<Request, _> =
            serde_json::from_str(r#"{"cmd":"action","action":"focus left"}"#);
        assert_eq!(
            r.ok(),
            Some(Request::Action {
                action: "focus left".into()
            })
        );
        let r: Result<Request, _> = serde_json::from_str(r#"{"cmd":"screenshot","path":"a.png"}"#);
        assert!(r.is_ok());
        let r: Result<Request, _> = serde_json::from_str(r#"{"cmd":"bogus"}"#);
        assert!(r.is_err());
    }

    #[test]
    fn event_wire_format() {
        let e = Event::Desktop {
            output: "A".into(),
            desktop: 3,
        };
        assert_eq!(
            serde_json::to_string(&e).ok().as_deref(),
            Some(r#"{"event":"desktop","output":"A","desktop":3}"#)
        );
    }

    #[test]
    fn response_omits_empty_fields() {
        assert_eq!(
            serde_json::to_string(&Response::ok(None)).ok().as_deref(),
            Some(r#"{"ok":true}"#)
        );
    }
}
