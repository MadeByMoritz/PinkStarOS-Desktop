// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Warmer colours in the evening, through the colour tables of the graphics
//! card: free of cost, and neither screenshots nor displays elsewhere see
//! them.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use orbit_settings::access::ColourFilter;
use orbit_settings::night::{colour, NightMode, DAYLIGHT};
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::RegistrationToken;
use tracing::{debug, warn};

use crate::backend::Backend;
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

/// One table each for red, green and blue with `size` steps.
pub fn tables(temperature: u32, size: usize) -> [Vec<u16>; 3] {
    let last = size.saturating_sub(1).max(1) as f64;
    colour(temperature).map(|part| {
        (0..size)
            .map(|i| (i as f64 / last * part * f64::from(u16::MAX)).round() as u16)
            .collect()
    })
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
            let shown = |size| {
                let mut all = tables(temperature, size);
                if filter == ColourFilter::Inverted {
                    // Light for dark, whatever the colour of the evening.
                    all.iter_mut().for_each(|t| t.reverse());
                }
                all
            };
            data.set_colours(shown, filter.matrix());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daylight_changes_nothing() {
        let [r, g, b] = tables(DAYLIGHT, 256);
        assert_eq!((r[0], r[255]), (0, u16::MAX));
        assert_eq!((&r, &g), (&g, &b));
        assert_eq!(r[128], (128.0f64 / 255.0 * 65535.0).round() as u16);
    }

    #[test]
    fn warm_tables_rise_less_for_blue() {
        let [r, g, b] = tables(3000, 1024);
        assert_eq!(r[1023], u16::MAX);
        assert!(g[1023] < r[1023] && b[1023] < g[1023]);
        assert!(b.windows(2).all(|w| w[0] <= w[1]));
    }
}
