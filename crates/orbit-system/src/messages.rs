// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Messages of the desktop itself, sent to whatever notification service
//! runs (`org.freedesktop.Notifications`).

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use zbus::Variant;

use crate::{dbus, event::lock, runtime::Ctx, ActionId, Error};

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const TRIES: u32 = 5;
const PAUSE: Duration = Duration::from_secs(2);

/// A message for the user.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Message {
    /// Icon name of the theme.
    pub icon: String,
    /// One line.
    pub title: String,
    /// The details.
    pub body: String,
    /// Shows in spite of do not disturb and stays until it is read.
    pub critical: bool,
}

/// Sends messages. Each has a key: a new message with the same key takes
/// the place of the old one.
#[derive(Clone)]
pub struct Messages {
    ctx: Ctx,
    shown: Arc<Mutex<HashMap<String, u32>>>,
}

impl Messages {
    pub(crate) fn new(ctx: &Ctx) -> Self {
        Self {
            ctx: ctx.clone(),
            shown: Arc::default(),
        }
    }

    /// Shows a message.
    pub fn show(&self, key: &str, message: Message) -> ActionId {
        let rt = self.ctx.rt().clone();
        let (conn, shown, key) = (self.ctx.session(), self.shown.clone(), key.to_owned());
        self.ctx.action("message", async move {
            let conn = conn.ok_or(Error::Unavailable)?;
            let old = lock(&shown).get(&key).copied().unwrap_or(0);
            let urgency: u8 = if message.critical { 2 } else { 1 };
            let hints = HashMap::from([("urgency", Variant::from(urgency))]);
            let body = (
                "PinkStarOS",
                old,
                message.icon,
                message.title,
                message.body,
                Vec::<String>::new(),
                hints,
                -1i32,
            );
            // At the start of a session the service may not be there yet.
            let mut tries = 1;
            let id: u32 = loop {
                match dbus::call(&conn, NAME, PATH, NAME, "Notify", &body).await {
                    Ok(id) => break id,
                    Err(e) if tries == TRIES => return Err(e.into()),
                    Err(_) => tries += 1,
                }
                rt.sleep(PAUSE).await;
            };
            lock(&shown).insert(key, id);
            Ok(())
        })
    }

    /// Takes a message back, if it is still there.
    pub fn close(&self, key: &str) {
        let Some(id) = lock(&self.shown).remove(key) else {
            return;
        };
        let conn = self.ctx.session();
        self.ctx.action("close-message", async move {
            let conn = conn.ok_or(Error::Unavailable)?;
            // The user may have closed it already, which is fine.
            let args = (id,);
            let gone = dbus::call::<_, ()>(&conn, NAME, PATH, NAME, "CloseNotification", &args);
            let _ = gone.await;
            Ok(())
        });
    }
}
