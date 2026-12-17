// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Notifications through `org.freedesktop.Notifications`, for programs
//! that run in the background and have no window.

use std::collections::HashMap;

use zbus::export::futures_core::Stream;
use zbus::{Connection, MatchRule, MessageStream, Variant};

const NAME: &str = "org.freedesktop.Notifications";
/// Long enough to look up from the socket and reach for the mouse.
const SHOWN_MS: i32 = 12_000;
const PATH: &str = "/org/freedesktop/Notifications";

/// The session bus with the notification server on it.
#[derive(Clone)]
pub struct Notifier {
    conn: Connection,
}

/// What a notification shows.
pub struct Note<'a> {
    pub icon: &'a str,
    pub title: &'a str,
    pub body: &'a str,
    /// Key and label of every button; `default` is a click on the rest.
    pub actions: &'a [(&'a str, &'a str)],
}

impl Notifier {
    pub fn connect() -> zbus::Result<Self> {
        Ok(Self {
            conn: zbus::block_on(Connection::session())?,
        })
    }

    /// Shows a notification and returns its id. Without a server nobody sees it, which is no reason to stop.
    pub fn show(&self, note: &Note<'_>) -> u32 {
        self.replace(0, note)
    }

    /// Shows a question that stays until it is answered or closed.
    pub fn ask(&self, note: &Note<'_>) -> u32 {
        self.send(0, note, 0)
    }

    /// Shows it in the place of the notification `old`.
    pub fn replace(&self, old: u32, note: &Note<'_>) -> u32 {
        self.send(old, note, SHOWN_MS)
    }

    fn send(&self, old: u32, note: &Note<'_>, shown_ms: i32) -> u32 {
        let actions: Vec<&str> = note.actions.iter().flat_map(|(k, l)| [*k, *l]).collect();
        let hints: HashMap<&str, Variant<'_>> = HashMap::new();
        let body = (
            "PinkStarOS",
            old,
            note.icon,
            note.title,
            note.body,
            actions,
            hints,
            shown_ms,
        );
        let sent = zbus::block_on(async {
            let reply = self
                .conn
                .call_method(Some(NAME), PATH, Some(NAME), "Notify", &body)
                .await?;
            reply.body().deserialize::<u32>()
        });
        sent.unwrap_or_else(|e| {
            tracing::warn!(error = %e, "notification not shown");
            0
        })
    }

    pub fn close(&self, id: u32) {
        let sent = zbus::block_on(self.conn.call_method(
            Some(NAME),
            PATH,
            Some(NAME),
            "CloseNotification",
            &(id,),
        ));
        if let Err(e) = sent {
            tracing::debug!(error = %e, "notification not closed");
        }
    }

    /// Calls `f` with id and key of every button the user presses, on a
    /// thread of its own, until it returns false.
    pub fn on_action(&self, f: impl Fn(u32, String) -> bool + Send + 'static) -> zbus::Result<()> {
        self.follow("ActionInvoked", move |m| {
            match m.body().deserialize::<(u32, String)>() {
                Ok((id, key)) => f(id, key),
                Err(_) => true,
            }
        })
    }

    /// The same with the id of every notification that is gone, also after
    /// a button was pressed.
    pub fn on_closed(&self, f: impl Fn(u32) -> bool + Send + 'static) -> zbus::Result<()> {
        self.follow("NotificationClosed", move |m| {
            match m.body().deserialize::<(u32, u32)>() {
                Ok((id, _)) => f(id),
                Err(_) => true,
            }
        })
    }

    fn follow(
        &self,
        signal: &'static str,
        f: impl Fn(&zbus::Message) -> bool + Send + 'static,
    ) -> zbus::Result<()> {
        let rule = MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(NAME)
            .member(signal)
            .build()?;
        let mut stream = zbus::block_on(MessageStream::for_match_rule(rule, &self.conn, None))?;
        std::thread::Builder::new()
            .name("orbit-notes".into())
            .spawn(move || loop {
                let next = zbus::block_on(std::future::poll_fn(|cx| {
                    std::pin::Pin::new(&mut stream).poll_next(cx)
                }));
                let Some(Ok(message)) = next else {
                    return;
                };
                if !f(&message) {
                    return;
                }
            })
            .map(|_| ())
            .map_err(zbus::Error::from)
    }
}
