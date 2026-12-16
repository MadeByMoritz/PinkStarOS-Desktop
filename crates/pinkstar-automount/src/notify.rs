// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Notifications through `org.freedesktop.Notifications`.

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
        let actions: Vec<&str> = note.actions.iter().flat_map(|(k, l)| [*k, *l]).collect();
        let hints: HashMap<&str, Variant<'_>> = HashMap::new();
        let body = (
            "PinkStarOS",
            0u32,
            note.icon,
            note.title,
            note.body,
            actions,
            hints,
            SHOWN_MS,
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
        let rule = MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(NAME)
            .member("ActionInvoked")
            .build()?;
        let mut stream = zbus::block_on(MessageStream::for_match_rule(rule, &self.conn, None))?;
        std::thread::Builder::new()
            .name("automount-actions".into())
            .spawn(move || loop {
                let next = zbus::block_on(std::future::poll_fn(|cx| {
                    std::pin::Pin::new(&mut stream).poll_next(cx)
                }));
                let Some(Ok(message)) = next else {
                    return;
                };
                if let Ok((id, key)) = message.body().deserialize::<(u32, String)>() {
                    if !f(id, key) {
                        return;
                    }
                }
            })
            .map(|_| ())
            .map_err(zbus::Error::from)
    }
}
