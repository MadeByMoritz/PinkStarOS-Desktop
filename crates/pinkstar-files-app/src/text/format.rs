// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Texts for sizes, dates, counts and permissions.

use std::time::{SystemTime, UNIX_EPOCH};

use pinkstar_files::sys::LocalDateTime;
use pinkstar_i18n::{language, tr, trn, Language};

/// A number with a point as its decimal sign in the way of the language.
fn decimal(text: String) -> String {
    match language() {
        Language::German => text.replace('.', ","),
        Language::English => text,
    }
}

/// Size with decimal units and a German decimal comma: one decimal below
/// 100 units ("1,2 MB", "12,4 GB"), whole numbers above ("184 kB").
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["kB", "MB", "GB", "TB", "PB"];
    if bytes < 1000 {
        return trn!("{n} Byte", "{n} Bytes", bytes);
    }
    let mut v = bytes as f64 / 1000.0;
    let mut unit = 0;
    while v >= 999.95 && unit < UNITS.len() - 1 {
        v /= 1000.0;
        unit += 1;
    }
    if v < 99.95 {
        decimal(format!("{:.1} {}", v, UNITS[unit]))
    } else {
        format!("{v:.0} {}", UNITS[unit])
    }
}

/// Exact byte count with thousands dots, for the properties dialog.
pub fn bytes_exact(bytes: u64) -> String {
    let digits = bytes.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(match language() {
                Language::German => '.',
                Language::English => ',',
            });
        }
        out.push(c);
    }
    format!("{out} Bytes")
}

/// "1,2 MB (1.234.567 Bytes)", or just the bytes below a kilobyte.
pub fn size_long(bytes: u64) -> String {
    if bytes < 1000 {
        size(bytes)
    } else {
        format!("{} ({})", size(bytes), bytes_exact(bytes))
    }
}

/// Seconds since the epoch, negative before 1970.
pub fn unix_secs(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
        Err(e) => -i64::try_from(e.duration().as_secs()).unwrap_or(i64::MAX),
    }
}

/// Days since 1970-01-01 of a civil date (proleptic Gregorian).
fn day_number(year: i32, month: u8, day: u8) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// "Heute, 14:05", "Gestern, 09:12" or "12.03.2003 09:14", relative to
/// `now` (both local times).
pub fn date_relative(t: &LocalDateTime, now: &LocalDateTime) -> String {
    let days = day_number(now.year, now.month, now.day) - day_number(t.year, t.month, t.day);
    match days {
        0 => tr!("Heute, {uhrzeit}", uhrzeit = clock(t)),
        1 => tr!("Gestern, {uhrzeit}", uhrzeit = clock(t)),
        _ => date_full(t),
    }
}

/// "12.03.2003 09:14".
pub fn date_full(t: &LocalDateTime) -> String {
    match language() {
        Language::German => format!("{:02}.{:02}.{:04} {}", t.day, t.month, t.year, clock(t)),
        // Day and month cannot be mixed up this way round.
        Language::English => format!("{:04}-{:02}-{:02} {}", t.year, t.month, t.day, clock(t)),
    }
}

fn clock(t: &LocalDateTime) -> String {
    format!("{:02}:{:02}", t.hour, t.minute)
}

/// Local date of a file time; `None` for times the C library cannot
/// convert.
pub fn local(t: SystemTime) -> Option<LocalDateTime> {
    LocalDateTime::from_unix(unix_secs(t))
}

/// "1 Objekt", "14 Objekte".
pub fn objects(n: usize) -> String {
    trn!("{n} Objekt", "{n} Objekte", n)
}

/// Left part of the status bar: the count, and the selection with its
/// size when there is one.
pub fn status(
    total: usize,
    selected: usize,
    selected_bytes: u64,
    folders_selected: usize,
) -> String {
    let mut s = objects(total);
    if selected > 0 {
        s.push_str(&tr!(", {n} ausgewählt", n = selected));
        // Folder sizes say nothing about their content; only files count.
        if selected > folders_selected {
            s.push_str(&format!(" ({})", size(selected_bytes)));
        }
    }
    s
}

/// What one class of users may do, in words.
pub fn access_words(read: bool, write: bool, exec: bool, dir: bool) -> &'static str {
    match (read, write, exec, dir) {
        (_, _, _, true) if read && write && exec => tr("Inhalt ansehen und ändern"),
        (_, _, _, true) if read && exec => tr("Inhalt ansehen"),
        (_, _, _, true) if read => tr("Nur Namen auflisten"),
        (_, _, _, true) if exec => tr("Nur betreten"),
        (_, _, _, true) => tr("Kein Zugriff"),
        (true, true, _, false) => tr("Lesen und schreiben"),
        (true, false, _, false) => tr("Nur lesen"),
        (false, true, _, false) => tr("Nur schreiben"),
        (false, false, _, false) => tr("Kein Zugriff"),
    }
}

/// Remaining time of a job in words ("noch 3 Minuten").
pub fn remaining(secs: u64) -> String {
    match secs {
        0..=4 => tr("gleich fertig").to_owned(),
        5..=59 => tr!("noch {n} Sekunden", n = secs),
        60..=3599 => trn!("noch {n} Minute", "noch {n} Minuten", secs / 60),
        _ => tr!(
            "noch {h} Std. {m} Min.",
            h = secs / 3600,
            m = (secs % 3600) / 60
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(year: i32, month: u8, day: u8, hour: u8, minute: u8) -> LocalDateTime {
        LocalDateTime {
            year,
            month,
            day,
            hour,
            minute,
            second: 0,
        }
    }

    #[test]
    fn sizes_use_decimal_units_and_a_comma() {
        assert_eq!(size(0), "0 Bytes");
        assert_eq!(size(1), "1 Byte");
        assert_eq!(size(999), "999 Bytes");
        assert_eq!(size(1000), "1,0 kB");
        assert_eq!(size(184_320), "184 kB");
        assert_eq!(size(1_234_567), "1,2 MB");
        assert_eq!(size(12_400_000_000), "12,4 GB");
        assert_eq!(size(999_999), "1,0 MB");
        assert_eq!(size(u64::MAX), "18447 PB");
    }

    #[test]
    fn exact_bytes_group_thousands() {
        assert_eq!(bytes_exact(0), "0 Bytes");
        assert_eq!(bytes_exact(999), "999 Bytes");
        assert_eq!(bytes_exact(1_234_567), "1.234.567 Bytes");
        assert_eq!(size_long(1_234_567), "1,2 MB (1.234.567 Bytes)");
        assert_eq!(size_long(12), "12 Bytes");
    }

    #[test]
    fn dates_name_today_and_yesterday() {
        let now = at(2003, 3, 1, 10, 0);
        assert_eq!(date_relative(&at(2003, 3, 1, 9, 5), &now), "Heute, 09:05");
        // Across a month and a leap day boundary.
        assert_eq!(
            date_relative(&at(2003, 2, 28, 23, 59), &now),
            "Gestern, 23:59"
        );
        let leap = at(2004, 3, 1, 8, 0);
        assert_eq!(
            date_relative(&at(2004, 2, 29, 7, 1), &leap),
            "Gestern, 07:01"
        );
        assert_eq!(
            date_relative(&at(2004, 2, 28, 7, 1), &leap),
            "28.02.2004 07:01"
        );
        assert_eq!(date_full(&at(1999, 12, 31, 0, 0)), "31.12.1999 00:00");
    }

    #[test]
    fn day_numbers_match_the_epoch() {
        assert_eq!(day_number(1970, 1, 1), 0);
        assert_eq!(day_number(2000, 3, 1), 11_017);
        assert_eq!(day_number(1969, 12, 31), -1);
    }

    #[test]
    fn unix_seconds_work_both_ways() {
        let t = UNIX_EPOCH + std::time::Duration::from_secs(90);
        assert_eq!(unix_secs(t), 90);
        let before = UNIX_EPOCH - std::time::Duration::from_secs(5);
        assert_eq!(unix_secs(before), -5);
    }

    #[test]
    fn status_counts_and_sizes() {
        assert_eq!(status(1, 0, 0, 0), "1 Objekt");
        assert_eq!(
            status(14, 3, 1_400_000, 0),
            "14 Objekte, 3 ausgewählt (1,4 MB)"
        );
        assert_eq!(status(14, 2, 0, 2), "14 Objekte, 2 ausgewählt");
    }

    #[test]
    fn access_in_words() {
        assert_eq!(
            access_words(true, true, false, false),
            "Lesen und schreiben"
        );
        assert_eq!(access_words(true, false, true, false), "Nur lesen");
        assert_eq!(access_words(false, false, false, false), "Kein Zugriff");
        assert_eq!(
            access_words(true, true, true, true),
            "Inhalt ansehen und ändern"
        );
        assert_eq!(access_words(true, false, true, true), "Inhalt ansehen");
        assert_eq!(access_words(false, false, true, true), "Nur betreten");
    }

    #[test]
    fn remaining_time_reads_naturally() {
        assert_eq!(remaining(2), "gleich fertig");
        assert_eq!(remaining(30), "noch 30 Sekunden");
        assert_eq!(remaining(61), "noch 1 Minute");
        assert_eq!(remaining(600), "noch 10 Minuten");
        assert_eq!(remaining(3_720), "noch 1 Std. 2 Min.");
    }
}
