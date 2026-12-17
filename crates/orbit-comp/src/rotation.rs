// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Follow the built-in panel without writing transient angles to disk.
use crate::{
    outputs::{HeadChange, Role},
    state::Comp,
};
use orbit_system::{sensor::Sensor, Bus};
use smithay::reexports::calloop::{channel, RegistrationToken};
use tracing::warn;

pub(crate) struct Rotation {
    _sensor: Sensor,
    token: RegistrationToken,
}

impl Comp {
    pub(crate) fn follow_rotation(&mut self) {
        let enabled = self.logind.is_some()
            && self.settings.desktop.display.auto_rotate
            && self.heads.iter().any(|h| {
                h.role == Role::Desktop && orbit_settings::internal_panel(&h.output.name())
            });
        if enabled == self.settings.rotation.is_some() {
            return;
        }
        if let Some(old) = self.settings.rotation.take() {
            self.lh.remove(old.token);
            return;
        }
        let (tx, rx) = channel::channel();
        let sensor = match Sensor::watch(Bus::System, move |angle| {
            let _ = tx.send(angle);
        }) {
            Ok(sensor) => sensor,
            Err(e) => {
                warn!("cannot start orientation monitor: {e}");
                return;
            }
        };
        match self.lh.insert_source(rx, |event, _, comp| {
            if let channel::Event::Msg(angle) = event {
                comp.turn_panel(angle);
            }
        }) {
            Ok(token) => {
                self.settings.rotation = Some(Rotation {
                    _sensor: sensor,
                    token,
                })
            }
            Err(e) => warn!("cannot receive orientation: {e}"),
        }
    }

    fn turn_panel(&mut self, angle: u16) {
        if !self.settings.desktop.display.auto_rotate {
            return;
        }
        let Some(panel) = self
            .heads
            .iter()
            .find(|h| h.role == Role::Desktop && orbit_settings::internal_panel(&h.output.name()))
        else {
            return;
        };
        if panel.rotation == angle {
            return;
        }
        let mut change = HeadChange::new(&panel.output.name());
        change.rotation = Some(angle);
        if let Err(e) = self.apply_outputs(&[change], false) {
            warn!("cannot rotate panel: {e}");
        }
    }
}
