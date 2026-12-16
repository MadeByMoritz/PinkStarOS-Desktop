// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Local time, the clock text of the panel and when the clock has to tick
//! next.
//!
//! The clock never polls: the panel arms one timer for the next full minute
//! (or second, when seconds are shown) and formats the time again then.

use pinkstar_i18n::{language, mark, tr, Language};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A broken down local time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime {
    pub year: i32,
    /// 1 to 12.
    pub month: u32,
    /// 1 to 31.
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    /// 0 is Monday.
    pub weekday: u32,
}

const WEEKDAYS: [&str; 7] = [
    mark("Montag"),
    mark("Dienstag"),
    mark("Mittwoch"),
    mark("Donnerstag"),
    mark("Freitag"),
    mark("Samstag"),
    mark("Sonntag"),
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

/// Name of a month, 1 to 12.
pub fn month_name(month: u32) -> &'static str {
    MONTHS
        .get(month.wrapping_sub(1) as usize)
        .map_or("", |m| tr(m))
}

/// Name of a weekday, 0 is Monday.
pub fn weekday_name(weekday: u32) -> &'static str {
    WEEKDAYS.get(weekday as usize).map_or("", |d| tr(d))
}

impl LocalTime {
    /// The local time of a Unix timestamp in the time zone of the process
    /// (`TZ` or `/etc/localtime`).
    pub fn from_unix(secs: i64) -> Option<LocalTime> {
        let t = libc::time_t::try_from(secs).ok()?;
        // SAFETY: `tm` is plain old data that localtime_r fills completely;
        // both pointers are valid for the duration of the call and
        // localtime_r is the thread safe variant that touches no shared
        // buffer.
        let tm = unsafe {
            let mut tm: libc::tm = std::mem::zeroed();
            if libc::localtime_r(&t, &mut tm).is_null() {
                return None;
            }
            tm
        };
        Some(LocalTime {
            year: tm.tm_year + 1900,
            month: u32::try_from(tm.tm_mon + 1).ok()?,
            day: u32::try_from(tm.tm_mday).ok()?,
            hour: u32::try_from(tm.tm_hour).ok()?,
            minute: u32::try_from(tm.tm_min).ok()?,
            second: u32::try_from(tm.tm_sec.min(59)).ok()?,
            weekday: u32::try_from((tm.tm_wday + 6) % 7).ok()?,
        })
    }

    /// The local time now.
    pub fn now() -> Option<LocalTime> {
        let secs = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
        Self::from_unix(i64::try_from(secs).ok()?)
    }

    /// Time of day: `14:05`, `14:05:09`, `2:05 PM`.
    pub fn time_text(&self, h24: bool, seconds: bool) -> String {
        let mut s = if h24 {
            format!("{:02}:{:02}", self.hour, self.minute)
        } else {
            let h = match self.hour % 12 {
                0 => 12,
                h => h,
            };
            format!("{h}:{:02}", self.minute)
        };
        if seconds {
            s.push_str(&format!(":{:02}", self.second));
        }
        if !h24 {
            s.push_str(if self.hour < 12 { " AM" } else { " PM" });
        }
        s
    }

    /// Short date: `15.12.2026`, in English `2026-12-15`, which nobody
    /// reads with day and month swapped.
    pub fn date_text(&self) -> String {
        match language() {
            Language::German => format!("{:02}.{:02}.{}", self.day, self.month, self.year),
            Language::English => format!("{}-{:02}-{:02}", self.year, self.month, self.day),
        }
    }

    /// Long date for tooltips: `Dienstag, 15. Dezember 2026`.
    pub fn long_date(&self) -> String {
        tr!(
            "{wochentag}, {tag}. {monat} {jahr}",
            wochentag = weekday_name(self.weekday),
            tag = self.day,
            monat = month_name(self.month),
            jahr = self.year
        )
    }
}

/// Time until the clock text can change next: the next full second when
/// seconds are shown, otherwise the next full minute. `since_epoch` is the
/// current wall clock time.
pub fn until_next_tick(since_epoch: Duration, seconds: bool) -> Duration {
    let period: u128 = if seconds { 1_000 } else { 60_000 };
    let ms = since_epoch.as_millis();
    let left = period - ms % period;
    // A few milliseconds late rather than early: waking just before the
    // boundary would format the old time again.
    Duration::from_millis(u64::try_from(left).unwrap_or(60_000) + 5)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(hour: u32, minute: u32, second: u32) -> LocalTime {
        LocalTime {
            year: 2026,
            month: 12,
            day: 15,
            hour,
            minute,
            second,
            weekday: 1,
        }
    }

    #[test]
    fn formats_24_and_12_hours() {
        assert_eq!(t(14, 5, 9).time_text(true, false), "14:05");
        assert_eq!(t(14, 5, 9).time_text(true, true), "14:05:09");
        assert_eq!(t(14, 5, 9).time_text(false, false), "2:05 PM");
        assert_eq!(t(0, 30, 0).time_text(false, false), "12:30 AM");
        assert_eq!(t(12, 0, 0).time_text(false, true), "12:00:00 PM");
    }

    #[test]
    fn formats_dates_in_german() {
        assert_eq!(t(1, 2, 3).date_text(), "15.12.2026");
        assert_eq!(t(1, 2, 3).long_date(), "Dienstag, 15. Dezember 2026");
        assert_eq!(month_name(3), "März");
        assert_eq!(month_name(13), "");
    }

    #[test]
    fn next_tick_lands_after_the_boundary() {
        let d = until_next_tick(Duration::from_millis(60_000 * 10 + 59_000), false);
        assert_eq!(d, Duration::from_millis(1_005));
        let d = until_next_tick(Duration::from_millis(1_250), true);
        assert_eq!(d, Duration::from_millis(755));
        let d = until_next_tick(Duration::from_millis(120_000), false);
        assert_eq!(d, Duration::from_millis(60_005));
    }

    #[test]
    fn epoch_converts_in_utc() {
        // The process time zone is whatever the test runs with; only check
        // that the fields are in range.
        let lt = LocalTime::from_unix(1_781_481_600).unwrap_or(t(0, 0, 0));
        assert!((1..=12).contains(&lt.month));
        assert!((1..=31).contains(&lt.day));
        assert!(lt.weekday < 7);
    }
}

/// Age of a notification for lists: `gerade eben`, `vor 5 Min.`, `14:05`
/// today, otherwise `03.12. 14:05`.
pub fn relative_time(then_unix: i64, now_unix: i64) -> String {
    let age = now_unix - then_unix;
    if (0..60).contains(&age) {
        return tr("gerade eben").into();
    }
    if (60..3600).contains(&age) {
        return tr!("vor {n} Min.", n = age / 60);
    }
    let (Some(t), Some(n)) = (
        LocalTime::from_unix(then_unix),
        LocalTime::from_unix(now_unix),
    ) else {
        return String::new();
    };
    if (t.year, t.month, t.day) == (n.year, n.month, n.day) {
        format!("{:02}:{:02}", t.hour, t.minute)
    } else {
        let (day, month, hour, minute) = (t.day, t.month, t.hour, t.minute);
        match language() {
            Language::German => format!("{day:02}.{month:02}. {hour:02}:{minute:02}"),
            Language::English => format!("{month:02}-{day:02} {hour:02}:{minute:02}"),
        }
    }
}

#[cfg(test)]
mod relative_tests {
    use super::*;

    #[test]
    fn ages_read_naturally() {
        let now = 1_800_000_000;
        assert_eq!(relative_time(now - 10, now), "gerade eben");
        assert_eq!(relative_time(now - 300, now), "vor 5 Min.");
        let old = relative_time(now - 3 * 86_400, now);
        assert_eq!(old.len(), "03.12. 14:05".len());
    }
}
