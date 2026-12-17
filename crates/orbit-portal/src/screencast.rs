// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `org.freedesktop.impl.portal.ScreenCast`: a program asks for a session,
//! says what it can take, and `Start` lets the user choose what it gets to
//! see. The pictures themselves go over PipeWire.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use zbus::{interface, ObjectServer, OwnedObjectPath, Variant};

use crate::frontend::{DialogRequest, DialogResponse, ShareTarget};
use crate::oneshot;
use crate::service::{empty, Core, CANCELLED, OTHER, SUCCESS};
use crate::values::{fields, opt, put, str_of, u32_of, Options, Results};

const SCREENS: u32 = 1;
const WINDOWS: u32 = 2;
const POINTER_HIDDEN: u32 = 1;
const POINTER_EMBEDDED: u32 = 2;

/// Where a stream can be found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CastInfo {
    /// Node in the PipeWire graph.
    pub node: u32,
    /// Size of the picture.
    pub width: u32,
    /// Size of the picture.
    pub height: u32,
}

/// A stream that runs until it is dropped.
pub trait RunningCast: Send {
    /// Where to find it.
    fn info(&self) -> CastInfo;
}

/// Turns screens and windows into streams.
pub trait ScreenCastSource: Send + Sync + 'static {
    /// Starts a stream. `ended` is called when it stops by itself, for
    /// example because the window was closed.
    fn start(
        &self,
        target: &ShareTarget,
        pointer: bool,
        ended: Box<dyn FnOnce() + Send>,
    ) -> Result<Box<dyn RunningCast>, String>;
}

struct Session {
    types: u32,
    pointer: bool,
    /// The program may start again without a question: 1 as long as it
    /// runs, 2 until the user takes it back. The portal keeps the record.
    persist: u32,
    /// What was chosen the last time, from that record.
    restore: Option<ShareTarget>,
    cast: Option<Box<dyn RunningCast>>,
}

/// The sessions of all programs.
pub(crate) struct Casts {
    source: Option<Arc<dyn ScreenCastSource>>,
    sessions: Arc<Mutex<HashMap<String, Session>>>,
    /// Windows are numbered anew with every login, so a remembered window
    /// only counts within this run.
    run: String,
}

/// Who made a record of a choice, and its layout.
const MEMORY: (&str, u32) = ("PinkStarOS", 1);

impl Casts {
    pub(crate) fn new(source: Option<Arc<dyn ScreenCastSource>>) -> Self {
        Self {
            source,
            sessions: Arc::default(),
            run: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
                .to_string(),
        }
    }

    /// The record of a choice for the portal to keep.
    fn memory(&self, target: &ShareTarget) -> (String, u32, Variant<'static>) {
        let text = match target {
            ShareTarget::Screen(name) => format!("screen:{name}"),
            ShareTarget::Window(id) => format!("window:{}:{id}", self.run),
        };
        (MEMORY.0.to_owned(), MEMORY.1, Variant::from(text))
    }

    fn remembered(&self, data: &Variant<'_>) -> Option<ShareTarget> {
        let parts = fields(data);
        let ours = str_of(parts.first()?)? == MEMORY.0 && u32_of(parts.get(1)?)? == MEMORY.1;
        let text = str_of(parts.get(2).filter(|_| ours)?)?;
        if let Some(name) = text.strip_prefix("screen:") {
            return Some(ShareTarget::Screen(name.to_owned()));
        }
        let (run, id) = text.strip_prefix("window:")?.split_once(':')?;
        (run == self.run).then(|| id.parse().ok().map(ShareTarget::Window))?
    }

    fn with<R>(&self, f: impl FnOnce(&mut HashMap<String, Session>) -> R) -> R {
        f(&mut self.sessions.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Ends a session. Its stream is dropped outside of the lock, because
    /// that waits for a thread.
    fn end(&self, path: &str) {
        let session = self.with(|s| s.remove(path));
        drop(session);
    }
}

/// Starts the stream on a thread, since it waits for PipeWire.
async fn begin(
    conn: &zbus::Connection,
    casts: &Casts,
    source: &Arc<dyn ScreenCastSource>,
    path: &str,
    target: &ShareTarget,
    pointer: bool,
) -> Result<Box<dyn RunningCast>, String> {
    // Tells the program when the window it watches is gone.
    let ended = {
        let (conn, path) = (conn.clone(), path.to_owned());
        let sessions = Arc::clone(&casts.sessions);
        Box::new(move || {
            let there = sessions
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains_key(&path);
            if there {
                let signal = conn.emit_signal(
                    None::<&str>,
                    path.as_str(),
                    "org.freedesktop.impl.portal.Session",
                    "Closed",
                    &(),
                );
                if let Err(e) = zbus::block_on(signal) {
                    tracing::debug!(error = %e, "Closed not sent");
                }
            }
        })
    };
    let (reply, answer) = oneshot::channel();
    let (source, target) = (Arc::clone(source), target.clone());
    std::thread::Builder::new()
        .name("portal-screencast".into())
        .spawn(move || {
            let _ = reply.send(source.start(&target, pointer, ended));
        })
        .map_err(|e| e.to_string())?;
    answer
        .recv()
        .await
        .unwrap_or_else(|| Err("no answer".into()))
}

/// `org.freedesktop.impl.portal.Session` while a program may share.
struct SessionObject {
    core: Arc<Core>,
    path: OwnedObjectPath,
}

#[interface(name = "org.freedesktop.impl.portal.Session")]
impl SessionObject {
    async fn close(&self, #[zbus(object_server)] server: &ObjectServer) {
        tracing::debug!(session = self.path.as_str(), "screen sharing closed");
        self.core.casts.end(self.path.as_str());
        let _ = server.remove::<SessionObject, _>(self.path.as_ref()).await;
    }

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        1
    }
}

pub(crate) struct ScreenCast {
    pub(crate) core: Arc<Core>,
}

#[interface(name = "org.freedesktop.impl.portal.ScreenCast")]
impl ScreenCast {
    #[zbus(out_args("response", "results"))]
    async fn create_session(
        &self,
        _handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        app_id: String,
        _options: Options,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> (u32, Results) {
        let object = SessionObject {
            core: Arc::clone(&self.core),
            path: session_handle.clone(),
        };
        if let Err(e) = server.at(session_handle.as_ref(), object).await {
            tracing::warn!(error = %e, "cannot export the session object");
            return empty();
        }
        tracing::debug!(
            app_id,
            session = session_handle.as_str(),
            "screen sharing wanted"
        );
        let session = Session {
            types: SCREENS,
            pointer: false,
            persist: 0,
            restore: None,
            cast: None,
        };
        self.core
            .casts
            .with(|s| s.insert(session_handle.as_str().to_owned(), session));
        (SUCCESS, Results::new())
    }

    #[zbus(out_args("response", "results"))]
    async fn select_sources(
        &self,
        _handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        _app_id: String,
        options: Options,
    ) -> (u32, Results) {
        let number = |key| opt(&options, key).and_then(u32_of);
        let casts = &self.core.casts;
        let known = casts.with(|s| match s.get_mut(session_handle.as_str()) {
            Some(session) => {
                let types = number("types").unwrap_or(SCREENS) & (SCREENS | WINDOWS);
                session.types = if types == 0 { SCREENS } else { types };
                // The portal's default is a hidden pointer, but a program
                // that says nothing wanted a mode we do not offer: Chromium
                // asks for nothing when the pointer does not come as
                // metadata. Viewers then have to see it in the picture.
                session.pointer =
                    number("cursor_mode").unwrap_or(POINTER_EMBEDDED) == POINTER_EMBEDDED;
                session.persist = number("persist_mode").unwrap_or(0).min(2);
                session.restore = opt(&options, "restore_data").and_then(|v| casts.remembered(v));
                true
            }
            None => false,
        });
        (if known { SUCCESS } else { OTHER }, Results::new())
    }

    #[allow(clippy::too_many_arguments)]
    #[zbus(out_args("response", "results"))]
    async fn start(
        &self,
        handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        app_id: String,
        parent_window: String,
        _options: Options,
        #[zbus(object_server)] server: &ObjectServer,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> (u32, Results) {
        let casts = &self.core.casts;
        let path = session_handle.as_str().to_owned();
        let wish = casts.with(|s| {
            let s = s.get_mut(&path)?;
            Some((s.types, s.pointer, s.persist, s.restore.take()))
        });
        let Some((types, pointer, persist, restore)) = wish else {
            return empty();
        };
        let Some(source) = casts.source.clone() else {
            return empty();
        };
        // Chosen before: no question, unless it is gone by now.
        let mut chosen = None;
        if let Some(target) = restore {
            if let Ok(cast) = begin(conn, casts, &source, &path, &target, pointer).await {
                chosen = Some((target, cast));
            }
        }
        let (target, cast) = match chosen {
            Some(c) => c,
            None => {
                let request = DialogRequest::ScreenCast {
                    info: self.core.info(app_id, &parent_window, true),
                    screens: types & SCREENS != 0,
                    windows: types & WINDOWS != 0,
                };
                let target = match self.core.ask(server, &handle, request).await {
                    Some(DialogResponse::Share(t)) => t,
                    Some(DialogResponse::Cancelled) => return (CANCELLED, Results::new()),
                    _ => return empty(),
                };
                match begin(conn, casts, &source, &path, &target, pointer).await {
                    Ok(cast) => (target, cast),
                    Err(e) => {
                        tracing::warn!(error = e, "screen sharing failed");
                        return empty();
                    }
                }
            }
        };
        let info = cast.info();
        let kept = casts.with(|s| match s.get_mut(&path) {
            Some(session) => {
                session.cast = Some(cast);
                true
            }
            // Closed in the meantime; the stream ends with this scope.
            None => false,
        });
        if !kept {
            return empty();
        }
        let kind = match target {
            ShareTarget::Screen(_) => SCREENS,
            ShareTarget::Window(_) => WINDOWS,
        };
        let about: HashMap<String, Variant<'_>> = HashMap::from([
            (
                "size".to_owned(),
                Variant::from((info.width as i32, info.height as i32)),
            ),
            ("source_type".to_owned(), Variant::from(kind)),
        ]);
        let mut results = Results::new();
        put(&mut results, "streams", vec![(info.node, about)]);
        if persist > 0 {
            put(&mut results, "persist_mode", persist);
            put(&mut results, "restore_data", casts.memory(&target));
        }
        (SUCCESS, results)
    }

    #[zbus(property)]
    fn available_source_types(&self) -> u32 {
        match self.core.casts.source {
            Some(_) => SCREENS | WINDOWS,
            None => 0,
        }
    }

    #[zbus(property)]
    fn available_cursor_modes(&self) -> u32 {
        POINTER_HIDDEN | POINTER_EMBEDDED
    }

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        4
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_is_remembered_for_as_long_as_it_means_something() {
        let casts = Casts::new(None);
        for target in [ShareTarget::Screen("DP-1".into()), ShareTarget::Window(12)] {
            let data = Variant::from(casts.memory(&target));
            assert_eq!(casts.remembered(&data), Some(target));
        }
        let other = Casts {
            run: "1".into(),
            ..Casts::new(None)
        };
        let window = Variant::from(other.memory(&ShareTarget::Window(12)));
        assert_eq!(casts.remembered(&window), None);
        let foreign = Variant::from(("KDE".to_owned(), 1u32, Variant::from("screen:DP-1")));
        assert_eq!(casts.remembered(&foreign), None);
    }
}
