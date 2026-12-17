// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! logind through `orbit-system`: the session's Lock signal and locking
//! before suspend.
//!
//! The compositor holds a `sleep` inhibitor in `delay` mode. When logind
//! announces a suspend (`PrepareForSleep(true)`), the lock program starts
//! and the inhibitor is released once the screen is locked, so the machine
//! never wakes up showing the desktop. A missing lock program releases the
//! inhibitor at once: a suspend is never blocked. After waking up
//! (`PrepareForSleep(false)`) the inhibitor is taken again.

use orbit_system::power::{InhibitId, PowerEvent};
use orbit_system::{Bus, Config, Event, System};
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::{Interest, Mode, PostAction};
use tracing::{info, warn};

use crate::state::Comp;

pub struct Logind {
    system: System,
    sleep_delay: Option<InhibitId>,
}

impl Logind {
    /// The machine runs on its battery.
    pub fn on_battery(&self) -> bool {
        self.system.power().state().on_battery
    }

    /// Puts the machine to sleep; only the idle time of the settings asks
    /// for it.
    pub fn suspend(&self) {
        self.system.power().suspend();
    }

    fn take_delay(&mut self) {
        if self.sleep_delay.is_none() {
            self.sleep_delay = Some(self.system.power().inhibit(
                "sleep",
                "PinkStarOS",
                "Bildschirm vor dem Ruhezustand sperren",
                "delay",
            ));
        }
    }
}

/// Connect to logind (system bus only). Without logind nothing happens.
pub fn start(comp: &mut Comp) {
    let config = Config {
        system_bus: Bus::System,
        session_bus: Bus::None,
        power: true,
        backlight: false,
        network: false,
        bluetooth: false,
        audio: None,
        time: false,
        notifications: None,
        tray: None,
        ..Config::default()
    };
    let (system, events) = match System::start(config) {
        Ok(v) => v,
        Err(e) => {
            warn!("logind not available: {e}");
            return;
        }
    };
    let fd = match std::os::fd::AsFd::as_fd(&events).try_clone_to_owned() {
        Ok(fd) => fd,
        Err(e) => {
            warn!("logind not available: {e}");
            return;
        }
    };
    let inserted = comp.lh.insert_source(
        Generic::new(fd, Interest::READ, Mode::Level),
        move |_, _, comp| {
            for event in events.drain() {
                if let Event::Power(power) = event {
                    comp.on_logind(power);
                }
            }
            Ok(PostAction::Continue)
        },
    );
    if let Err(e) = inserted {
        warn!("logind not available: {e}");
        return;
    }
    let mut logind = Logind {
        system,
        sleep_delay: None,
    };
    logind.take_delay();
    comp.logind = Some(logind);
}

/// Let a waiting suspend go on.
pub fn release_sleep_delay(comp: &mut Comp) {
    if let Some(logind) = comp.logind.as_mut() {
        if let Some(id) = logind.sleep_delay.take() {
            logind.system.power().release_inhibit(id);
            info!("suspend may go on");
        }
    }
}

impl Comp {
    fn on_logind(&mut self, event: PowerEvent) {
        match event {
            PowerEvent::Lock => {
                info!("logind asks to lock the session");
                self.start_lock_program();
            }
            PowerEvent::PrepareForSleep(true) => {
                info!("suspend announced");
                if self.lock.is_locked() {
                    release_sleep_delay(self);
                } else {
                    self.idle.sleep_pending = true;
                    self.start_lock_program();
                }
            }
            PowerEvent::PrepareForSleep(false) => {
                info!("resumed from suspend");
                self.idle.sleep_pending = false;
                if let Some(logind) = self.logind.as_mut() {
                    logind.take_delay();
                }
                self.activity();
            }
            // Mains and battery have idle times of their own.
            _ => self.arm_idle_timer(),
        }
    }
}
