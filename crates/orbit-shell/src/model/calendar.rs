// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The month view of the clock popup: weeks starting on Monday with ISO
//! week numbers, like German wall calendars.

use orbit_i18n::mark;

/// Days since 1970-01-01 of a proleptic Gregorian date.
pub fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Date of a day count since 1970-01-01.
pub fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = (yoe + era * 400 + i64::from(month <= 2)) as i32;
    (year, month, day)
}

/// Weekday of a date, 0 is Monday.
pub fn weekday(year: i32, month: u32, day: u32) -> u32 {
    // 1970-01-01 was a Thursday.
    (days_from_civil(year, month, day) + 3).rem_euclid(7) as u32
}

pub fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// ISO 8601 week number: week 1 holds the first Thursday of the year.
pub fn iso_week(year: i32, month: u32, day: u32) -> u32 {
    let days = days_from_civil(year, month, day);
    // The Thursday of the same week decides the year the week belongs to.
    let thursday = days - i64::from(weekday(year, month, day)) + 3;
    let (ty, _, _) = civil_from_days(thursday);
    let jan1 = days_from_civil(ty, 1, 1);
    ((thursday - jan1) / 7 + 1) as u32
}

/// One cell of the month view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DayCell {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    /// Belongs to the month shown (not a neighbour month filler).
    pub current: bool,
    pub today: bool,
    /// Saturday or Sunday.
    pub weekend: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Week {
    pub number: u32,
    pub days: [DayCell; 7],
}

/// Six weeks around a month, so the popup keeps its size from month to
/// month.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonthGrid {
    pub year: i32,
    pub month: u32,
    pub weeks: Vec<Week>,
    /// Days between Monday and the first column.
    shift: u32,
}

impl MonthGrid {
    pub fn new(year: i32, month: u32, today: Option<(i32, u32, u32)>) -> MonthGrid {
        Self::starting(year, month, today, 0)
    }

    /// With weeks that start `shift` days after Monday.
    pub fn starting(
        year: i32,
        month: u32,
        today: Option<(i32, u32, u32)>,
        shift: u32,
    ) -> MonthGrid {
        let first = days_from_civil(year, month, 1);
        let start = first - i64::from((weekday(year, month, 1) + 7 - shift) % 7);
        let weeks = (0..6)
            .map(|w| {
                let days = std::array::from_fn(|d| {
                    let n = start + w * 7 + d as i64;
                    let (y, m, dd) = civil_from_days(n);
                    DayCell {
                        year: y,
                        month: m,
                        day: dd,
                        current: m == month && y == year,
                        today: today == Some((y, m, dd)),
                        weekend: weekday(y, m, dd) >= 5,
                    }
                });
                // The number is that of the Monday in the row.
                let monday = i64::from((7 - shift) % 7);
                let (y, m, d) = civil_from_days(start + w * 7 + monday);
                Week {
                    number: iso_week(y, m, d),
                    days,
                }
            })
            .collect();
        MonthGrid {
            year,
            month,
            weeks,
            shift,
        }
    }

    /// The grid of the previous (`-1`) or next (`1`) month.
    pub fn step(&self, delta: i32, today: Option<(i32, u32, u32)>) -> MonthGrid {
        let index = self.year * 12 + self.month as i32 - 1 + delta;
        MonthGrid::starting(
            index.div_euclid(12),
            (index.rem_euclid(12) + 1) as u32,
            today,
            self.shift,
        )
    }

    /// Short names over the columns, with whether the day is a weekend.
    pub fn weekdays(&self) -> [(&'static str, bool); 7] {
        std::array::from_fn(|i| {
            let d = (i + self.shift as usize) % 7;
            (WEEKDAY_SHORT[d], d >= 5)
        })
    }

    /// `Dezember 2026`.
    pub fn title(&self) -> String {
        format!("{} {}", super::clock::month_name(self.month), self.year)
    }
}

/// Column headers, Monday first.
pub const WEEKDAY_SHORT: [&str; 7] = [
    mark("Mo"),
    mark("Di"),
    mark("Mi"),
    mark("Do"),
    mark("Fr"),
    mark("Sa"),
    mark("So"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_round_trip() {
        for n in [-1_000_000, -1, 0, 1, 10_000, 20_437, 1_000_000] {
            let (y, m, d) = civil_from_days(n);
            assert_eq!(days_from_civil(y, m, d), n);
        }
        assert_eq!(civil_from_days(0), (1970, 1, 1));
    }

    #[test]
    fn weekdays_and_lengths() {
        assert_eq!(weekday(2026, 12, 15), 1); // Tuesday
        assert_eq!(weekday(2024, 2, 29), 3); // Thursday
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2100, 2), 28);
        assert_eq!(days_in_month(2000, 2), 29);
        assert_eq!(days_in_month(2026, 4), 30);
    }

    #[test]
    fn iso_weeks_at_year_edges() {
        assert_eq!(iso_week(2026, 12, 15), 51);
        assert_eq!(iso_week(2021, 1, 3), 53); // belongs to 2020
        assert_eq!(iso_week(2024, 12, 30), 1); // belongs to 2025
        assert_eq!(iso_week(2026, 1, 1), 1);
        assert_eq!(iso_week(2020, 12, 31), 53);
    }

    #[test]
    fn month_grid_starts_on_monday_and_marks_today() {
        let g = MonthGrid::new(2026, 12, Some((2026, 12, 15)));
        assert_eq!(g.weeks.len(), 6);
        let first = g.weeks[0].days[0];
        assert_eq!((first.year, first.month, first.day), (2026, 11, 30));
        assert!(!first.current);
        assert_eq!(g.weeks[0].number, 49);
        let today: Vec<_> = g
            .weeks
            .iter()
            .flat_map(|w| w.days.iter())
            .filter(|d| d.today)
            .collect();
        assert_eq!(today.len(), 1);
        assert_eq!(today[0].day, 15);
        assert!(g.weeks[0].days[6].weekend);
        assert_eq!(g.title(), "Dezember 2026");
    }

    #[test]
    fn stepping_wraps_years() {
        let g = MonthGrid::new(2026, 12, None);
        let n = g.step(1, None);
        assert_eq!((n.year, n.month), (2027, 1));
        let p = MonthGrid::new(2026, 1, None).step(-1, None);
        assert_eq!((p.year, p.month), (2025, 12));
    }

    #[test]
    fn weeks_can_start_on_sunday() {
        let g = MonthGrid::starting(2026, 12, None, 6);
        // 1 December 2026 is a Tuesday: Sunday and Monday come before it.
        assert_eq!(g.weeks[0].days[0].day, 29);
        assert_eq!(g.weeks[0].days[2].day, 1);
        assert_eq!(g.weeks[0].number, 49);
        assert!(g.weeks[0].days[0].weekend && !g.weeks[0].days[1].weekend);
        assert_eq!(g.weekdays()[0], ("So", true));
        assert_eq!(g.step(1, None).weekdays()[0].0, "So");
    }
}
