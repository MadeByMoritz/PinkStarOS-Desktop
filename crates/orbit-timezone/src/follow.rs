// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Looks for the place at login, after sleeping and now and then, and
//! changes the time zone where clocks show something else.

use std::path::Path;
use std::pin::Pin;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::Duration;

use orbit_i18n::tr;
use orbit_notes::{Note, Notifier};
use orbit_settings::{language, DesktopSettings, Store};
use zbus::export::futures_core::Stream;
use zbus::proxy::MethodFlags;
use zbus::{Connection, MatchRule, MessageStream, OwnedVariant, Variant};

use crate::{place, zones};

const CLOCK: &str = "org.freedesktop.timedate1";
const CLOCK_PATH: &str = "/org/freedesktop/timedate1";
const ZONES: &str = "/usr/share/zoneinfo";
const EVERY: Duration = Duration::from_secs(60 * 60);
/// Without an answer, for example because there is no network yet.
const SOON: Duration = Duration::from_secs(5 * 60);
/// Waking up, the network takes a moment.
const AWAKE: Duration = Duration::from_secs(20);

enum Message {
    Settings,
    Awake,
    Pressed(u32, String),
}

struct Follow {
    conn: Connection,
    notes: Notifier,
    store: Store,
    on: bool,
    /// The notification on screen, and the zone before.
    changed: Option<(u32, String)>,
    /// The question whether to change to this zone, where the user lacks
    /// the right to do it without a password.
    offered: Option<(u32, String)>,
}

fn pretty(zone: &str) -> String {
    zone.replace('_', " ")
}

impl Follow {
    fn wanted(&self) -> bool {
        self.store
            .load::<DesktopSettings>()
            .value
            .time
            .automatic_zone
    }

    fn zone(&self) -> zbus::Result<String> {
        zbus::block_on(async {
            let clock = zbus::Proxy::new(
                &self.conn,
                CLOCK,
                CLOCK_PATH,
                "org.freedesktop.DBus.Properties",
            )
            .await?;
            let value: OwnedVariant = clock.call("Get", &(CLOCK, "Timezone")).await?;
            match &*value {
                Variant::Str(s) => Ok(s.to_string()),
                _ => Err(zbus::Error::InvalidReply),
            }
        })
    }

    /// Sets the zone; with `ask` the user may be asked for the password.
    fn set(&self, zone: &str, ask: bool) -> zbus::Result<()> {
        zbus::block_on(async {
            let clock = zbus::Proxy::new(&self.conn, CLOCK, CLOCK_PATH, CLOCK).await?;
            let flags = if ask {
                MethodFlags::ALLOW_INTERACTIVE_AUTH
            } else {
                MethodFlags::empty()
            };
            let _: Option<()> = clock
                .call_with_flags("SetTimezone", flags, &(zone, ask))
                .await?;
            Ok(())
        })
    }

    /// Returns whether the place was found.
    fn look(&mut self) -> zbus::Result<bool> {
        let Some(place) = place::find()? else {
            tracing::info!("the place is not known");
            return Ok(false);
        };
        // It may have been switched off in the meantime.
        if !self.wanted() {
            return Ok(true);
        }
        let now = self.zone()?;
        let Some(new) = zones::wanted(&place, &now, Path::new(ZONES)) else {
            return Ok(true);
        };
        match self.set(new, false) {
            Err(e) if needs_password(&e) => {
                self.offer(new);
                return Ok(true);
            }
            done => done?,
        }
        tracing::info!(zone = new, "time zone changed");
        language::apply(&self.store);
        let id = self.notes.show(&Note {
            icon: "preferences-system-time",
            title: &tr!("Zeitzone: {zone}", zone = pretty(new)),
            body: tr("Nach dem Standort gestellt. „Rückgängig“ schaltet das auch ab."),
            actions: &[("back", tr("Rückgängig"))],
        });
        self.changed = Some((id, now));
        Ok(true)
    }

    /// Asks once, not again every hour.
    fn offer(&mut self, zone: &str) {
        if self.offered.as_ref().is_some_and(|(_, z)| z == zone) {
            return;
        }
        language::apply(&self.store);
        let id = self.notes.ask(&Note {
            icon: "preferences-system-time",
            title: &tr!("Zeitzone: {zone}?", zone = pretty(zone)),
            body: tr("Hier gilt eine andere Zeit als eingestellt."),
            actions: &[("change", tr("Umstellen"))],
        });
        self.offered = Some((id, zone.to_owned()));
    }

    fn pressed(&mut self, id: u32, key: &str) {
        let offer = self.offered.as_ref().filter(|(shown, _)| *shown == id);
        match (key, offer) {
            ("change", Some((_, zone))) => {
                if let Err(e) = self.set(zone, true) {
                    tracing::warn!(error = %e, "time zone not changed");
                }
            }
            ("back", None) => self.back(id),
            _ => {}
        }
    }

    fn back(&mut self, id: u32) {
        let Some((_, zone)) = self.changed.take_if(|(shown, _)| *shown == id) else {
            return;
        };
        // First the setting, or the next look would change it again.
        let off = |d: &mut DesktopSettings| d.time.automatic_zone = false;
        if let Err(e) = self.store.update::<DesktopSettings>(off) {
            tracing::warn!(error = %e, "the setting is not saved");
        }
        if let Err(e) = self.set(&zone, true) {
            tracing::warn!(error = %e, "time zone not changed back");
        }
    }
}

/// Whether the change only failed because nobody was asked.
fn needs_password(e: &zbus::Error) -> bool {
    use zbus::fdo::Error as E;
    matches!(e, zbus::Error::FDO(e)
        if matches!(**e, E::AccessDenied(_) | E::InteractiveAuthorizationRequired(_)))
}

/// Tells when the machine wakes up.
fn watch_sleep(conn: &Connection, tx: Sender<Message>) -> zbus::Result<()> {
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.login1.Manager")
        .member("PrepareForSleep")
        .path("/org/freedesktop/login1")
        .build()?;
    let mut stream = zbus::block_on(MessageStream::for_match_rule(rule, conn, None))?;
    std::thread::Builder::new()
        .name("timezone-sleep".into())
        .spawn(move || loop {
            let next = zbus::block_on(std::future::poll_fn(|cx| {
                Pin::new(&mut stream).poll_next(cx)
            }));
            let Some(Ok(m)) = next else {
                return;
            };
            let awake = m.body().deserialize::<bool>().is_ok_and(|sleeps| !sleeps);
            if awake && tx.send(Message::Awake).is_err() {
                return;
            }
        })
        .map(|_| ())
        .map_err(zbus::Error::from)
}

/// Runs until the session ends.
pub fn run(store: Store) -> Result<(), Box<dyn std::error::Error>> {
    let (tx, rx) = mpsc::channel();
    let conn = zbus::block_on(Connection::system())?;
    let notes = Notifier::connect()?;
    let pressed = tx.clone();
    notes.on_action(move |id, key| pressed.send(Message::Pressed(id, key)).is_ok())?;
    let settings = tx.clone();
    store.follow(move || settings.send(Message::Settings).is_ok())?;
    watch_sleep(&conn, tx)?;
    let mut me = Follow {
        conn,
        notes,
        store,
        on: false,
        changed: None,
        offered: None,
    };
    let mut again = EVERY;
    let mut next = Some(Message::Settings);
    loop {
        match next {
            Some(Message::Pressed(id, key)) => me.pressed(id, &key),
            Some(Message::Settings) if me.wanted() == me.on => {}
            Some(Message::Awake) if !me.on => {}
            other => {
                if matches!(other, Some(Message::Awake)) {
                    std::thread::sleep(AWAKE);
                }
                me.on = me.wanted();
                if me.on {
                    let found = me.look().unwrap_or_else(|e| {
                        tracing::warn!(error = %e, "the time zone stays");
                        false
                    });
                    again = if found { EVERY } else { SOON };
                }
            }
        }
        next = if me.on {
            match rx.recv_timeout(again) {
                Ok(m) => Some(m),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
        } else {
            match rx.recv() {
                Ok(m) => Some(m),
                Err(_) => return Ok(()),
            }
        };
    }
}
