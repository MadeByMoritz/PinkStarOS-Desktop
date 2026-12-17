// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `org.freedesktop.impl.portal.ScreenCast`: a program asks for a session,
//! says what it can take, and `Start` lets the user choose what it gets to
//! see. The pictures themselves go over PipeWire.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use zbus::{interface, message::Header, ObjectServer, OwnedObjectPath, Variant};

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

const DESKTOP: &str = "org.freedesktop.portal.Desktop";
const DBUS: &str = "org.freedesktop.DBus";

/// Subscribe before publishing the backend so even an early exit is seen.
pub(crate) async fn owner_changes(conn: &zbus::Connection) -> zbus::Result<zbus::MessageStream> {
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(DBUS)
        .interface(DBUS)
        .member("NameOwnerChanged")
        .arg(0, DESKTOP)
        .build()?;
    zbus::MessageStream::for_match_rule(rule, conn, None).await
}

pub(crate) async fn watch_owner(
    conn: zbus::Connection,
    core: Arc<Core>,
    mut changes: zbus::MessageStream,
) {
    use zbus::export::futures_core::Stream;
    while let Some(Ok(msg)) =
        std::future::poll_fn(|cx| std::pin::Pin::new(&mut changes).poll_next(cx)).await
    {
        let Ok((name, old, _)) = msg.body().deserialize::<(String, String, String)>() else {
            continue;
        };
        if name != DESKTOP || old.is_empty() {
            continue;
        }
        let ended = core.casts.with(|sessions| {
            sessions
                .iter()
                .filter(|(_, s)| s.grant.owner == old)
                .map(|(path, s)| (path.clone(), s.grant.clone()))
                .collect::<Vec<_>>()
        });
        for (path, grant) in ended {
            core.casts.end(conn.object_server(), &path, &grant).await;
        }
    }
}

/// Only the desktop portal can vouch for the app ID and for a stored
/// permission. Bind all later calls to its unique bus connection.
async fn portal_sender(conn: &zbus::Connection, header: &Header<'_>) -> Option<String> {
    let caller = header.sender()?.as_str();
    let reply = conn
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetNameOwner",
            &DESKTOP,
        )
        .await
        .ok()?;
    let owner = reply.body().deserialize::<String>().ok()?;
    (owner == caller).then_some(owner)
}

#[derive(PartialEq)]
enum Phase {
    Created,
    Selected,
    Started,
}

struct Grant {
    owner: String,
    app: String,
}

impl Grant {
    fn accepts(&self, header: &Header<'_>, app: &str) -> bool {
        self.app == app && header.sender().is_some_and(|s| s.as_str() == self.owner)
    }
}

struct Session {
    grant: Arc<Grant>,
    phase: Phase,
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
    async fn end(&self, server: &ObjectServer, path: &str, grant: &Arc<Grant>) {
        let session = self.with(|s| {
            if s.get(path)
                .is_some_and(|entry| Arc::ptr_eq(&entry.grant, grant))
            {
                s.remove(path)
            } else {
                None
            }
        });
        if session.is_some() {
            drop(session);
            let _ = server.remove::<SessionObject, _>(path).await;
        }
    }
}

/// Starts the stream on a thread, since it waits for PipeWire.
async fn begin(
    conn: &zbus::Connection,
    casts: &Casts,
    source: &Arc<dyn ScreenCastSource>,
    path: &str,
    target: &ShareTarget,
    grant: &Arc<Grant>,
    pointer: bool,
) -> Result<Box<dyn RunningCast>, String> {
    // Tells the program when the window it watches is gone.
    let ended = {
        let (conn, path) = (conn.clone(), path.to_owned());
        let sessions = Arc::clone(&casts.sessions);
        let grant = Arc::clone(grant);
        Box::new(move || {
            let there = sessions
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&path)
                .is_some_and(|s| Arc::ptr_eq(&s.grant, &grant));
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
    grant: Arc<Grant>,
    core: Arc<Core>,
    path: OwnedObjectPath,
}

#[interface(name = "org.freedesktop.impl.portal.Session")]
impl SessionObject {
    async fn close(
        &self,
        #[zbus(object_server)] server: &ObjectServer,
        #[zbus(header)] header: Header<'_>,
    ) {
        if !self.grant.accepts(&header, &self.grant.app) {
            return;
        }
        tracing::debug!(session = self.path.as_str(), "screen sharing closed");
        self.core
            .casts
            .end(server, self.path.as_str(), &self.grant)
            .await;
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
    #[allow(clippy::too_many_arguments)]
    async fn create_session(
        &self,
        _handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        app_id: String,
        _options: Options,
        #[zbus(object_server)] server: &ObjectServer,
        #[zbus(connection)] conn: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> (u32, Results) {
        let Some(owner) = portal_sender(conn, &header).await else {
            return empty();
        };
        let grant = Arc::new(Grant {
            owner,
            app: app_id.clone(),
        });
        let object = SessionObject {
            grant: grant.clone(),
            core: Arc::clone(&self.core),
            path: session_handle.clone(),
        };
        if !matches!(server.at(session_handle.as_ref(), object).await, Ok(None)) {
            tracing::warn!("cannot export a new session object");
            return empty();
        }
        tracing::debug!(
            app_id,
            session = session_handle.as_str(),
            "screen sharing wanted"
        );
        let session = Session {
            grant: grant.clone(),
            phase: Phase::Created,
            types: SCREENS,
            pointer: false,
            persist: 0,
            restore: None,
            cast: None,
        };
        self.core
            .casts
            .with(|s| s.insert(session_handle.as_str().to_owned(), session));
        // Close the race between the owner check and session insertion.
        if portal_sender(conn, &header).await.is_none() {
            self.core
                .casts
                .end(server, session_handle.as_str(), &grant)
                .await;
            return empty();
        }
        (SUCCESS, Results::new())
    }

    #[zbus(out_args("response", "results"))]
    async fn select_sources(
        &self,
        _handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        app_id: String,
        #[zbus(header)] header: Header<'_>,
        options: Options,
    ) -> (u32, Results) {
        let number = |key| opt(&options, key).and_then(u32_of);
        let casts = &self.core.casts;
        let known = casts.with(|s| match s.get_mut(session_handle.as_str()) {
            Some(session)
                if session.phase == Phase::Created && session.grant.accepts(&header, &app_id) =>
            {
                session.phase = Phase::Selected;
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
            _ => false,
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
        #[zbus(header)] header: Header<'_>,
        _options: Options,
        #[zbus(object_server)] server: &ObjectServer,
        #[zbus(connection)] conn: &zbus::Connection,
    ) -> (u32, Results) {
        let casts = &self.core.casts;
        let path = session_handle.as_str().to_owned();
        let wish = casts.with(|s| {
            let s = s.get_mut(&path)?;
            if s.phase != Phase::Selected || !s.grant.accepts(&header, &app_id) {
                return None;
            }
            s.phase = Phase::Started;
            Some((
                s.types,
                s.pointer,
                s.persist,
                s.restore.take(),
                s.grant.clone(),
            ))
        });
        let Some((types, pointer, persist, restore, grant)) = wish else {
            return empty();
        };
        let Some(source) = casts.source.clone() else {
            return empty();
        };
        // Chosen before: no question, unless it is gone by now.
        let mut chosen = None;
        if let Some(target) = restore {
            if let Ok(cast) = begin(conn, casts, &source, &path, &target, &grant, pointer).await {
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
                match begin(conn, casts, &source, &path, &target, &grant, pointer).await {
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
            Some(session) if Arc::ptr_eq(&session.grant, &grant) => {
                session.cast = Some(cast);
                true
            }
            // Closed in the meantime; the stream ends with this scope.
            _ => false,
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
