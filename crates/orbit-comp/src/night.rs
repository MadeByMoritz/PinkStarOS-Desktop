// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Warmer colours in the evening, through the colour tables of the graphics
//! card: free of cost, and neither screenshots nor displays elsewhere see
//! them.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use orbit_settings::night::{colour, NightMode, DAYLIGHT};
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::RegistrationToken;
use tracing::{debug, warn};

use crate::backend::Backend;
use crate::colour::screen::Screen;
use crate::state::Comp;

/// How often the colours follow the clock.
const STEP: Duration = Duration::from_secs(30);

pub struct NightLight {
    /// What the screens show now, in Kelvin.
    pub temperature: u32,
    timer: Option<RegistrationToken>,
}

impl Default for NightLight {
    fn default() -> Self {
        Self {
            temperature: DAYLIGHT,
            timer: None,
        }
    }
}

/// Minutes since midnight, local time.
fn minute_of_the_day() -> u32 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let Ok(t) = libc::time_t::try_from(now) else {
        return 0;
    };
    // SAFETY: `tm` is plain data that localtime_r fills; both pointers are
    // valid for the call.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return 0;
        }
        tm
    };
    (tm.tm_hour * 60 + tm.tm_min).max(0) as u32
}

impl Comp {
    /// Shows the colours the settings want at this time, and goes on doing
    /// so while they follow the clock.
    pub fn follow_night(&mut self) {
        let night = &self.settings.desktop.night;
        let temperature = night.at(minute_of_the_day());
        let scheduled = night.mode == NightMode::Schedule;
        if temperature != self.night.temperature {
            debug!(temperature, "colours of the screens");
            self.night.temperature = temperature;
            self.apply_night();
        }
        if !scheduled {
            if let Some(token) = self.night.timer.take() {
                self.lh.remove(token);
            }
        } else if self.night.timer.is_none() {
            let timer = self
                .lh
                .insert_source(Timer::from_duration(STEP), |_, _, comp| {
                    comp.follow_night();
                    TimeoutAction::ToDuration(STEP)
                });
            match timer {
                Ok(token) => self.night.timer = Some(token),
                Err(e) => warn!("the colours do not follow the clock: {e}"),
            }
        }
    }

    /// Gives every screen the colours of now, such as one just plugged in.
    pub fn apply_night(&mut self) {
        let temperature = self.night.temperature;
        let filter = self.settings.desktop.accessibility.colour_filter;
        if let Backend::Udev(data) = &mut self.backend {
            let usual = Screen::default();
            let light = colour(temperature);
            let screens = &self.colours_of;
            let of = |name: &str| screens.get(name).unwrap_or(&usual);
            data.set_colours(
                |name, size| of(name).tables(light, filter, size),
                // The matrix works on the numbers of ordinary pictures.
                |name| filter.matrix().filter(|_| !of(name).hdr()),
            );
        }
    }
}
