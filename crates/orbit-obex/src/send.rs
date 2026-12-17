// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Sends files to one device and tells about it in a single notification.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use orbit_i18n::tr;
use orbit_notes::{Note, Notifier};
use zbus::{Connection, OwnedObjectPath, Variant};

use crate::{cancel, devices, progress, Progress, Props, NAME, PATH};

const EVERY: Duration = Duration::from_millis(500);

/// Why it ended before all files were through.
#[derive(Debug)]
enum Stop {
    /// The user pressed the button.
    Cancelled,
    /// No connection to the device.
    Unreachable(zbus::Error),
    /// The device took part of it at best: declined, full or out of reach.
    Refused,
}

struct Sending<'a> {
    conn: Connection,
    notes: &'a Notifier,
    note: u32,
    cancelled: &'a Receiver<u32>,
    device: String,
}

impl Sending<'_> {
    fn tell(&mut self, icon: &str, title: &str, body: &str, running: bool) {
        let cancel = [("cancel", tr("Abbrechen"))];
        self.note = self.notes.replace(
            self.note,
            &Note {
                icon,
                title,
                body,
                actions: if running { &cancel } else { &[] },
            },
        );
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.try_iter().any(|id| id == self.note)
    }

    fn connect(&self, address: &str) -> zbus::Result<OwnedObjectPath> {
        let options = HashMap::from([("Target", Variant::from("opp"))]);
        zbus::block_on(async {
            let reply = self
                .conn
                .call_method(
                    Some(NAME),
                    PATH,
                    Some("org.bluez.obex.Client1"),
                    "CreateSession",
                    &(address, options),
                )
                .await?;
            reply.body().deserialize()
        })
    }

    fn file(&mut self, session: &str, file: &Path, title: &str) -> Result<(), Stop> {
        let size = std::fs::metadata(file).map_or(0, |m| m.len());
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let sent: zbus::Result<(OwnedObjectPath, Props)> = zbus::block_on(async {
            let reply = self
                .conn
                .call_method(
                    Some(NAME),
                    session,
                    Some("org.bluez.obex.ObjectPush1"),
                    "SendFile",
                    &(file.to_string_lossy(),),
                )
                .await?;
            reply.body().deserialize()
        });
        let transfer = sent.map_err(Stop::Unreachable)?.0;
        let mut through = 0;
        let mut shown = None;
        loop {
            let now = progress(&self.conn, transfer.as_str());
            match now {
                Progress::Done => return Ok(()),
                Progress::Failed => return Err(Stop::Refused),
                // It is forgotten right after the last byte.
                Progress::Gone if size > 0 && through >= size => return Ok(()),
                Progress::Gone => return Err(Stop::Refused),
                Progress::Running(n) => through = n,
                Progress::Waiting => {}
            }
            if self.is_cancelled() {
                cancel(&self.conn, transfer.as_str());
                return Err(Stop::Cancelled);
            }
            let percent = through.saturating_mul(100).checked_div(size);
            if shown != Some(percent) {
                shown = Some(percent);
                let body = match percent.filter(|_| now != Progress::Waiting) {
                    Some(p) => format!("{name}, {} %", p.min(100)),
                    None => tr!("{name}, wartet auf das Gerät", name = name),
                };
                self.tell("bluetooth", title, &body, true);
            }
            std::thread::sleep(EVERY);
        }
    }

    fn all(&mut self, address: &str, files: &[PathBuf]) -> Result<(), Stop> {
        let title = tr!("Wird an „{gerät}“ gesendet", gerät = self.device);
        self.tell("bluetooth", &title, tr("Verbindung wird aufgebaut …"), true);
        let session = self.connect(address).map_err(Stop::Unreachable)?;
        for file in files {
            if self.is_cancelled() {
                return Err(Stop::Cancelled);
            }
            self.file(session.as_str(), file, &title)?;
        }
        Ok(())
    }
}

/// Sends the files one after the other. Returns whether all arrived.
pub fn send(address: &str, files: &[PathBuf]) -> zbus::Result<bool> {
    let notes = Notifier::connect()?;
    let (tx, cancelled) = mpsc::channel();
    notes.on_action(move |id, key| key != "cancel" || tx.send(id).is_ok())?;
    let mut s = Sending {
        conn: zbus::block_on(Connection::session())?,
        notes: &notes,
        note: 0,
        cancelled: &cancelled,
        device: devices::name_of(address),
    };
    let result = s.all(address, files);
    let device = s.device.clone();
    match &result {
        Ok(()) => {
            let body = match files {
                [one] => one
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                more => tr!("{anzahl} Dateien", anzahl = more.len()),
            };
            let title = tr!("An „{gerät}“ gesendet", gerät = device);
            s.tell("bluetooth", &title, &body, false);
        }
        Err(Stop::Cancelled) => s.tell("bluetooth", tr("Senden abgebrochen"), &device, false),
        Err(Stop::Unreachable(e)) => {
            tracing::warn!(error = %e, "not sent");
            let title = tr!("„{gerät}“ ist nicht erreichbar", gerät = device);
            let missing = matches!(e, zbus::Error::MethodError(name, _, _)
                if name.as_str().ends_with(".ServiceUnknown"));
            let body = if missing {
                tr("Dafür fehlt das Paket bluez-obexd.")
            } else {
                tr("Das Gerät muss eingeschaltet, in der Nähe und bereit für Dateien sein.")
            };
            s.tell("dialog-warning", &title, body, false);
        }
        Err(Stop::Refused) => {
            let title = tr!("„{gerät}“ hat nicht alles angenommen", gerät = device);
            let body = tr("Abgelehnt, kein Platz oder die Verbindung ist abgerissen.");
            s.tell("dialog-warning", &title, body, false);
        }
    }
    Ok(result.is_ok())
}
