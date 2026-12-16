// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `[night]` of `desktop.toml`: warmer colours in the evening.

use pinkstar_i18n::mark;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NightMode {
    #[default]
    Off,
    /// Between two times of the day.
    Schedule,
    Always,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Night {
    pub mode: NightMode,
    /// `HH:MM` in local time.
    pub from: String,
    pub until: String,
    /// Colour temperature in Kelvin; daylight has 6500.
    pub temperature: u32,
}

impl Default for Night {
    fn default() -> Self {
        Self {
            mode: NightMode::Off,
            from: "20:00".into(),
            until: "07:00".into(),
            temperature: 3800,
        }
    }
}

pub const DAYLIGHT: u32 = 6500;
pub const TEMPERATURES: std::ops::RangeInclusive<u32> = 1800..=6400;
const DAY: u32 = 24 * 60;
/// Minutes the colours take to change, so that nobody notices.
const GLIDE: u32 = 30;

/// Minutes since midnight of an `HH:MM`.
pub fn minutes(text: &str) -> Option<u32> {
    let (h, m) = text.trim().split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

pub fn time_text(minutes: u32) -> String {
    format!("{:02}:{:02}", minutes / 60 % 24, minutes % 60)
}

impl Night {
    pub(crate) fn validate(&mut self, notes: &mut Vec<String>) {
        let usual = Self::default();
        for (value, usual, name) in [
            (&mut self.from, usual.from, "from"),
            (&mut self.until, usual.until, "until"),
        ] {
            if minutes(value).is_none() {
                notes.push(format!(
                    "[night] {name} = \"{value}\" is no time, using {usual}"
                ));
                *value = usual;
            }
        }
        if !TEMPERATURES.contains(&self.temperature) {
            let near = self
                .temperature
                .clamp(*TEMPERATURES.start(), *TEMPERATURES.end());
            notes.push(format!(
                "[night] temperature = {} is out of range, using {near}",
                self.temperature
            ));
            self.temperature = near;
        }
    }

    /// The temperature to show `now` minutes after midnight.
    pub fn at(&self, now: u32) -> u32 {
        let strength = match self.mode {
            NightMode::Off => 0.0,
            NightMode::Always => 1.0,
            NightMode::Schedule => self.strength(now),
        };
        let warm = f64::from(self.temperature);
        let day = f64::from(DAYLIGHT);
        (day + (warm - day) * strength).round() as u32
    }

    /// From 0 by day to 1 at night, gliding after `from` and before `until`.
    fn strength(&self, now: u32) -> f64 {
        let (Some(from), Some(until)) = (minutes(&self.from), minutes(&self.until)) else {
            return 0.0;
        };
        let length = (until + DAY - from) % DAY;
        let gone = (now + DAY - from) % DAY;
        if length == 0 || gone >= length {
            return 0.0;
        }
        let glide = GLIDE.min(length / 2).max(1);
        let part = |m: u32| (f64::from(m) / f64::from(glide)).min(1.0);
        part(gone).min(part(length - gone))
    }
}

/// How much of red, green and blue light of a temperature has, each up to 1
/// (after Tanner Helland's fit to the black body table).
pub fn colour(temperature: u32) -> [f64; 3] {
    if temperature >= DAYLIGHT {
        return [1.0; 3];
    }
    let t = f64::from(temperature.max(1000)) / 100.0;
    let green = 99.470_802_586_1 * t.ln() - 161.119_568_166_1;
    let blue = if t <= 19.0 {
        0.0
    } else {
        138.517_731_223_1 * (t - 10.0).ln() - 305.044_792_730_7
    };
    [
        1.0,
        (green / 255.0).clamp(0.0, 1.0),
        (blue / 255.0).clamp(0.0, 1.0),
    ]
}

pub(crate) const NIGHT_DOCS: &[(&str, &str)] = &[
    (
        "mode",
        mark("Wärmere Farben: \"off\", \"schedule\" (von \"from\" bis \"until\"), \"always\"."),
    ),
    (
        "from",
        mark("Beginn und Ende als Uhrzeit, z. B. \"20:00\"."),
    ),
    (
        "temperature",
        mark("Farbtemperatur in Kelvin, 1800 (sehr warm) bis 6400 (kaum)."),
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn night(from: &str, until: &str) -> Night {
        Night {
            mode: NightMode::Schedule,
            from: from.into(),
            until: until.into(),
            temperature: 3500,
        }
    }

    #[test]
    fn the_night_goes_past_midnight() {
        let n = night("20:00", "07:00");
        let at = |t: &str| n.at(minutes(t).unwrap_or_default());
        assert_eq!(at("19:59"), 6500);
        assert_eq!(at("20:15"), 5000);
        assert_eq!(at("20:30"), 3500);
        assert_eq!(at("00:00"), 3500);
        assert_eq!(at("06:45"), 5000);
        assert_eq!(at("07:00"), 6500);
        assert_eq!(at("12:00"), 6500);
        assert_eq!(night("08:00", "08:00").at(480), 6500);
    }

    #[test]
    fn the_mode_decides() {
        let mut n = night("20:00", "07:00");
        n.mode = NightMode::Always;
        assert_eq!(n.at(720), 3500);
        n.mode = NightMode::Off;
        assert_eq!(n.at(0), 6500);
    }

    #[test]
    fn warm_light_has_less_blue() {
        assert_eq!(colour(6500), [1.0; 3]);
        let [r, g, b] = colour(3500);
        assert!(r > g && g > b && b > 0.3, "{g} {b}");
        assert!(colour(1800)[2] < 0.05);
    }

    #[test]
    fn nonsense_times_are_replaced() {
        let mut n = night("25:00", "x");
        n.temperature = 9000;
        let mut notes = Vec::new();
        n.validate(&mut notes);
        assert_eq!(notes.len(), 3);
        assert_eq!((n.from.as_str(), n.temperature), ("20:00", 6400));
        assert_eq!(time_text(425), "07:05");
    }
}
