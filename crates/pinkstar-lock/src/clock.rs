// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Local time for the big clock: broken-down time, German formatting and
//! the delay until the next full minute, so the clock wakes once a minute.

use pinkstar_i18n::mark;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const WEEKDAYS: [&str; 7] = [
    mark("Sonntag"),
    mark("Montag"),
    mark("Dienstag"),
    mark("Mittwoch"),
    mark("Donnerstag"),
    mark("Freitag"),
    mark("Samstag"),
];
const MONTHS: [&str; 12] = [
    mark("Januar"),
    mark("Februar"),
    mark("März"),
    mark("April"),
    mark("Mai"),
    mark("Juni"),
    mark("Juli"),
    mark("August"),
    mark("September"),
    mark("Oktober"),
    mark("November"),
    mark("Dezember"),
];
/// The timer fires this long after the full minute, so a timer that wakes
/// a little early never shows the old minute.
const SLACK: Duration = Duration::from_millis(20);

/// A broken-down local time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime {
    pub year: i32,
    /// 1 to 12.
    pub month: u8,
    pub day: u8,
    /// 0 is Sunday.
    pub weekday: u8,
    pub hour: u8,
    pub minute: u8,
}

impl LocalTime {
    /// The current local time in the zone of the process.
    pub fn now() -> Option<Self> {
        let secs = i64::try_from(since_epoch().as_secs()).ok()?;
        Self::at(secs)
    }

    /// Unix seconds as local time.
    pub fn at(secs: i64) -> Option<Self> {
        let t: libc::time_t = secs;
        // SAFETY: `tm` is plain old data for which all zero bytes are valid.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: both pointers point to live values of the right type;
        // localtime_r writes only into the `tm` it is given.
        let res = unsafe { libc::localtime_r(&t, &mut tm) };
        if res.is_null() {
            return None;
        }
        Some(Self {
            year: tm.tm_year.checked_add(1900)?,
            month: u8::try_from(tm.tm_mon + 1).ok()?,
            day: u8::try_from(tm.tm_mday).ok()?,
            weekday: u8::try_from(tm.tm_wday).ok()?,
            hour: u8::try_from(tm.tm_hour).ok()?,
            minute: u8::try_from(tm.tm_min).ok()?,
        })
    }

    /// `14:05`.
    pub fn time_text(&self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }

    /// `Dienstag, 15. Dezember 2026`.
    pub fn date_text(&self) -> String {
        let day = WEEKDAYS
            .get(usize::from(self.weekday))
            .copied()
            .unwrap_or("");
        let month = MONTHS
            .get(usize::from(self.month).wrapping_sub(1))
            .copied()
            .unwrap_or("");
        if pinkstar_i18n::language() == pinkstar_i18n::Language::English {
            return format!(
                "{}, {} {} {}",
                pinkstar_i18n::tr(day),
                self.day,
                pinkstar_i18n::tr(month),
                self.year
            );
        }
        format!("{day}, {}. {month} {}", self.day, self.year)
    }
}

fn since_epoch() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

/// Time from `now` (since the epoch) until just after the next full
/// minute. Zones are whole minutes off UTC, so this is the same in local
/// time.
pub fn until_next_minute(now: Duration) -> Duration {
    let period: u128 = 60_000_000_000;
    let left = period - now.as_nanos() % period;
    Duration::from_nanos(u64::try_from(left).unwrap_or(0)) + SLACK
}

/// [`until_next_minute`] for the current time.
pub fn next_tick() -> Duration {
    until_next_minute(since_epoch())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_time_and_date_in_german() {
        let t = LocalTime {
            year: 2026,
            month: 12,
            day: 15,
            weekday: 2,
            hour: 9,
            minute: 5,
        };
        assert_eq!(t.time_text(), "09:05");
        assert_eq!(t.date_text(), "Dienstag, 15. Dezember 2026");
        let m = LocalTime {
            month: 3,
            weekday: 0,
            ..t
        };
        assert_eq!(m.date_text(), "Sonntag, 15. März 2026");
    }

    #[test]
    fn broken_months_do_not_panic() {
        let t = LocalTime {
            year: 2026,
            month: 0,
            day: 1,
            weekday: 9,
            hour: 0,
            minute: 0,
        };
        assert_eq!(t.date_text(), ", 1.  2026");
    }

    #[test]
    fn waits_until_just_after_the_minute() {
        let d = until_next_minute(Duration::from_secs(120) + Duration::from_millis(500));
        assert_eq!(d, Duration::from_millis(59_500) + SLACK);
        let exact = until_next_minute(Duration::from_secs(180));
        assert_eq!(exact, Duration::from_secs(60) + SLACK);
    }

    #[test]
    fn reads_the_local_clock() {
        let t = LocalTime::at(0).unwrap_or_else(|| panic!("localtime"));
        assert!(t.year == 1969 || t.year == 1970);
        assert!(LocalTime::now().is_some());
    }
}
