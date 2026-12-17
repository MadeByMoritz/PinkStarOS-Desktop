// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Texts for numbers, durations and clock previews in the user's language.

use orbit_i18n::{mark, tr, trn, Language};

/// `0.64` as "64 %".
pub fn percent(fraction: f64) -> String {
    let p = (fraction.clamp(0.0, 1.0) * 100.0).round();
    format!("{p:.0} %")
}

/// A remaining time like "3 Std. 12 Min." or "45 Min.".
pub fn duration(seconds: u64) -> String {
    let minutes = seconds.div_ceil(60);
    let (h, m) = (minutes / 60, minutes % 60);
    match (h, m) {
        (0, 0) => tr("unter 1 Min.").into(),
        (0, m) => tr!("{m} Min.", m = m),
        (h, 0) => tr!("{h} Std.", h = h),
        (h, m) => tr!("{h} Std. {m} Min.", h = h, m = m),
    }
}

/// Labels for the idle choices; 0 means never.
pub fn minutes(m: u32) -> String {
    match m {
        0 => tr("Nie").into(),
        m if m % 60 == 0 => trn!("{n} Stunde", "{n} Stunden", m / 60),
        m => trn!("{n} Minute", "{n} Minuten", m),
    }
}

/// Labels for the notification duration.
pub fn seconds(s: u32) -> String {
    trn!("{n} Sekunde", "{n} Sekunden", s)
}

/// How the panel clock looks with the given switches.
pub fn clock(hour: u32, minute: u32, second: u32, h24: bool, with_seconds: bool) -> String {
    let (h, suffix) = if h24 {
        (hour % 24, "")
    } else {
        let h12 = match hour % 12 {
            0 => 12,
            h => h,
        };
        (h12, if hour % 24 < 12 { " AM" } else { " PM" })
    };
    let hours = if h24 {
        format!("{h:02}")
    } else {
        h.to_string()
    };
    if with_seconds {
        format!("{hours}:{minute:02}:{second:02}{suffix}")
    } else {
        format!("{hours}:{minute:02}{suffix}")
    }
}

const WEEKDAYS: [&str; 7] = [
    mark("Mo."),
    mark("Di."),
    mark("Mi."),
    mark("Do."),
    mark("Fr."),
    mark("Sa."),
    mark("So."),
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

/// The civil date of a day count since 1970-01-01.
pub fn civil(days: i64) -> (i64, u32, u32) {
    // Howard Hinnant's days_from_civil inverse, in the proleptic Gregorian
    // calendar; exact for every day an i64 second count can reach.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month as u32, day as u32)
}

/// Year, month and day of `local_seconds`.
pub fn ymd(local_seconds: i64) -> (i64, u32, u32) {
    civil(local_seconds.div_euclid(86_400))
}

/// Days from 1970 to a date, `None` for one the calendar does not have.
pub fn days_of(year: i32, month: u32, day: u32) -> Option<i64> {
    // 1 January, give or take a few days for the leap years.
    let start = ((f64::from(year) - 1970.0) * 365.2425) as i64;
    (start - 3..start + 370).find(|d| civil(*d) == (i64::from(year), month, day))
}

/// "Mi., 14. Mai 2025" for local seconds since the epoch.
pub fn date(local_seconds: i64) -> String {
    let days = local_seconds.div_euclid(86_400);
    let weekday = (days + 3).rem_euclid(7) as usize;
    let (year, month, day) = civil(days);
    let wd = WEEKDAYS.get(weekday).copied().unwrap_or_default();
    let mn = MONTHS
        .get(month.saturating_sub(1) as usize)
        .copied()
        .unwrap_or_default();
    tr!(
        "{wochentag}, {tag}. {monat} {jahr}",
        wochentag = tr(wd),
        tag = day,
        monat = tr(mn),
        jahr = year
    )
}

/// The short date of the panel clock: `14.05.2025`.
pub fn short_date(local_seconds: i64) -> String {
    let (year, month, day) = civil(local_seconds.div_euclid(86_400));
    tr!(
        "{tag}.{monat}.{jahr}",
        tag = format!("{day:02}"),
        monat = format!("{month:02}"),
        jahr = year
    )
}

/// Hours, minutes and seconds of local seconds since the epoch.
pub fn time_of_day(local_seconds: i64) -> (u32, u32, u32) {
    let s = local_seconds.rem_euclid(86_400) as u32;
    (s / 3600, s / 60 % 60, s % 60)
}

/// The decimal separator of the user's language.
pub fn decimal(text: &str) -> String {
    match orbit_i18n::language() {
        Language::German => text.replace('.', ","),
        Language::English => text.to_owned(),
    }
}

/// Memory and disk sizes: "7,6 GiB" in German, "7.6 GiB" in English.
pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = n as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    let name = UNITS.get(unit).copied().unwrap_or("B");
    if unit == 0 {
        format!("{n} {name}")
    } else {
        decimal(&format!("{value:.1} {name}"))
    }
}

/// A UTC offset like "UTC+2" or "UTC+5:30".
pub fn utc_offset(seconds: i32) -> String {
    let sign = if seconds < 0 { '-' } else { '+' };
    let s = seconds.unsigned_abs();
    let (h, m) = (s / 3600, s / 60 % 60);
    if m == 0 {
        format!("UTC{sign}{h}")
    } else {
        format!("UTC{sign}{h}:{m:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentages() {
        assert_eq!(percent(0.64), "64 %");
        assert_eq!(percent(1.3), "100 %");
        assert_eq!(percent(-0.1), "0 %");
    }

    #[test]
    fn durations() {
        assert_eq!(duration(0), "unter 1 Min.");
        assert_eq!(duration(59), "1 Min.");
        assert_eq!(duration(45 * 60), "45 Min.");
        assert_eq!(duration(3 * 3600), "3 Std.");
        assert_eq!(duration(3 * 3600 + 12 * 60), "3 Std. 12 Min.");
    }

    #[test]
    fn idle_labels() {
        assert_eq!(minutes(0), "Nie");
        assert_eq!(minutes(1), "1 Minute");
        assert_eq!(minutes(5), "5 Minuten");
        assert_eq!(minutes(60), "1 Stunde");
        assert_eq!(minutes(120), "2 Stunden");
        assert_eq!(seconds(1), "1 Sekunde");
        assert_eq!(seconds(10), "10 Sekunden");
    }

    #[test]
    fn clock_previews() {
        assert_eq!(clock(14, 5, 9, true, false), "14:05");
        assert_eq!(clock(9, 5, 9, true, true), "09:05:09");
        assert_eq!(clock(14, 5, 9, false, false), "2:05 PM");
        assert_eq!(clock(0, 30, 0, false, false), "12:30 AM");
        assert_eq!(clock(12, 0, 7, false, true), "12:00:07 PM");
    }

    #[test]
    fn dates() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(19_000), (2022, 1, 8));
        assert_eq!(civil(-1), (1969, 12, 31));
        // 2025-05-14 was a Wednesday.
        assert_eq!(date(20_222 * 86_400 + 3600), "Mi., 14. Mai 2025");
        assert_eq!(short_date(20_222 * 86_400 + 3600), "14.05.2025");
        assert_eq!(time_of_day(3600 * 13 + 60 * 7 + 5), (13, 7, 5));
        assert_eq!(time_of_day(-1), (23, 59, 59));
    }

    #[test]
    fn sizes() {
        assert_eq!(bytes(512), "512 B");
        assert_eq!(bytes(1536), "1,5 KiB");
        assert_eq!(bytes(8_160_000_000), "7,6 GiB");
    }

    #[test]
    fn offsets() {
        assert_eq!(utc_offset(7200), "UTC+2");
        assert_eq!(utc_offset(-18_000), "UTC-5");
        assert_eq!(utc_offset(19_800), "UTC+5:30");
    }

    #[test]
    fn dates_and_days_belong_together() {
        assert_eq!(days_of(1970, 1, 1), Some(0));
        assert_eq!(days_of(2026, 12, 17), Some(20_804));
        assert_eq!(
            days_of(2028, 2, 29).map(|d| ymd(d * 86_400)),
            Some((2028, 2, 29))
        );
        assert_eq!(days_of(2026, 2, 29), None);
        for year in 2000..2100 {
            assert!(days_of(year, 1, 1).is_some() && days_of(year, 12, 31).is_some());
        }
    }
}
