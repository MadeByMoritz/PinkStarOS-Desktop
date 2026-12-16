// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! A month calendar for picking a date, and the date arithmetic behind it.

use pinkstar_i18n::{mark, tr};
use std::time::Instant;

use crate::anim::Anim;
use crate::app::Cx;
use crate::event::{Keysym, MouseButton, ScrollDelta};
use crate::geom::{Point, Rect, Size};
use crate::painter::{Align, Direction, Fill, Painter};
use crate::widget::{ActionKind, FocusReason, PaintCx, Response, Widget, WidgetEvent};

/// Height of the month header with its arrows.
const HEADER_H: f32 = 28.0;
/// Height of the weekday row.
const WEEKDAYS_H: f32 = 20.0;
const CELL_W: f32 = 32.0;
const CELL_H: f32 = 24.0;
/// Width of the previous and next month buttons in the header.
const ARROW_W: f32 = 28.0;

pub const MONTHS: [&str; 12] = [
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
pub const WEEKDAYS_SHORT: [&str; 7] = [
    mark("Mo"),
    mark("Di"),
    mark("Mi"),
    mark("Do"),
    mark("Fr"),
    mark("Sa"),
    mark("So"),
];

/// A day of the proleptic Gregorian calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date {
    pub year: i32,
    /// 1 to 12.
    pub month: u32,
    /// 1 to 31.
    pub day: u32,
}

impl Date {
    /// A valid date; the day is pulled into the month.
    pub fn new(year: i32, month: u32, day: u32) -> Self {
        let month = month.clamp(1, 12);
        let day = day.clamp(1, days_in_month(year, month));
        Self { year, month, day }
    }

    /// The date `days` days after 1970-01-01.
    pub fn from_days(days: i64) -> Self {
        // Count in 400 year eras starting on 1 March, where leap days fall
        // at the end of a year and the month lengths repeat every 5 months.
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        let year = (yoe + era * 400 + i64::from(month <= 2)) as i32;
        Self { year, month, day }
    }

    /// Days since 1970-01-01.
    pub fn to_days(self) -> i64 {
        let y = i64::from(self.year) - i64::from(self.month <= 2);
        let era = y.div_euclid(400);
        let yoe = y.rem_euclid(400);
        let m = i64::from(self.month);
        let mp = if m > 2 { m - 3 } else { m + 9 };
        let doy = (153 * mp + 2) / 5 + i64::from(self.day) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    /// Day of the week, 0 for Monday to 6 for Sunday.
    pub fn weekday(self) -> u32 {
        // 1970-01-01 was a Thursday.
        (self.to_days() + 3).rem_euclid(7) as u32
    }

    pub fn add_days(self, days: i64) -> Self {
        Self::from_days(self.to_days() + days)
    }

    /// The same day `months` months later, pulled into shorter months.
    pub fn add_months(self, months: i32) -> Self {
        let index = self.year * 12 + self.month as i32 - 1 + months;
        Self::new(
            index.div_euclid(12),
            index.rem_euclid(12) as u32 + 1,
            self.day,
        )
    }

    /// `TT.MM.JJJJ`, as dates are written in German.
    pub fn german(self) -> String {
        format!("{:02}.{:02}.{:04}", self.day, self.month, self.year)
    }

    /// `JJJJ-MM-TT`.
    pub fn iso(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

pub fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The 42 days a month page shows: from the Monday on or before the first
/// to six full weeks later.
pub fn month_grid(year: i32, month: u32) -> [Date; 42] {
    let first = Date::new(year, month, 1);
    let start = first.add_days(-i64::from(first.weekday()));
    std::array::from_fn(|i| start.add_days(i as i64))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hot {
    Prev,
    Next,
    Day(usize),
}

/// A month page with the weeks starting on Monday.
///
/// Arrows move the selection by a day or a week, Page Up and Page Down by
/// a month, Home and End jump to the start and end of the month. A change
/// reports [`ActionKind::ValueChanged`] with the days since 1970-01-01
/// ([`Date::to_days`]); Enter and a double click report
/// [`ActionKind::Activated`] with the same number.
#[derive(Debug, Clone)]
pub struct Calendar {
    selected: Date,
    /// The month on show, as its first day.
    shown: Date,
    today: Option<Date>,
    hot: Option<Hot>,
    hover: Anim,
}

impl Calendar {
    pub fn new(selected: Date) -> Self {
        Self {
            selected,
            shown: Date::new(selected.year, selected.month, 1),
            today: None,
            hot: None,
            hover: Anim::new(0.0),
        }
    }

    /// Mark today's date with a ring.
    pub fn today(mut self, today: Date) -> Self {
        self.today = Some(today);
        self
    }

    pub fn set_today(&mut self, cx: &mut Cx<'_>, today: Option<Date>) {
        if self.today != today {
            self.today = today;
            cx.request_paint();
        }
    }

    pub fn date(&self) -> Date {
        self.selected
    }

    pub fn shown_month(&self) -> (i32, u32) {
        (self.shown.year, self.shown.month)
    }

    /// Select a date without reporting it.
    pub fn set_date(&mut self, cx: &mut Cx<'_>, date: Date) {
        self.selected = date;
        self.shown = Date::new(date.year, date.month, 1);
        cx.request_paint();
    }

    fn choose(&mut self, cx: &mut Cx<'_>, date: Date) {
        let changed = date != self.selected;
        self.set_date(cx, date);
        if changed {
            cx.emit(ActionKind::ValueChanged(date.to_days() as f64));
        }
    }

    fn turn(&mut self, cx: &mut Cx<'_>, months: i32) {
        self.shown = self.shown.add_months(months);
        cx.request_paint();
    }

    fn header(r: Rect) -> Rect {
        Rect::new(r.x, r.y, r.w, HEADER_H)
    }

    fn cell_w(r: Rect) -> f32 {
        (r.w / 7.0).floor()
    }

    fn cell(r: Rect, i: usize) -> Rect {
        let w = Self::cell_w(r);
        let x0 = r.x + ((r.w - 7.0 * w) / 2.0).round();
        let y0 = r.y + HEADER_H + WEEKDAYS_H;
        let h = ((r.h - HEADER_H - WEEKDAYS_H) / 6.0).floor().max(1.0);
        Rect::new(x0 + (i % 7) as f32 * w, y0 + (i / 7) as f32 * h, w, h)
    }

    fn hit(&self, r: Rect, pos: Point) -> Option<Hot> {
        let h = Self::header(r);
        if h.contains(pos) {
            if pos.x < h.x + ARROW_W {
                return Some(Hot::Prev);
            }
            if pos.x >= h.right() - ARROW_W {
                return Some(Hot::Next);
            }
            return None;
        }
        (0..42)
            .find(|&i| Self::cell(r, i).contains(pos))
            .map(Hot::Day)
    }
}

impl Widget for Calendar {
    fn measure(&mut self, _cx: &mut Cx<'_>, avail: Size) -> Size {
        Size::new(
            (7.0 * CELL_W).min(avail.w),
            HEADER_H + WEEKDAYS_H + 6.0 * CELL_H,
        )
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme();
        let (pal, m, fonts) = (&theme.palette, &theme.metrics, &theme.fonts);
        let r = cx.rect;
        let hover = self.hover.value(cx.now);
        let header = Self::header(r);
        p.fill_gradient(header, &theme.chrome_stops());
        p.etched_h(header.x, header.bottom() - 2.0, header.w);
        let title = format!(
            "{} {}",
            tr(MONTHS[(self.shown.month - 1) as usize]),
            self.shown.year
        );
        let text = if cx.disabled {
            pal.text_disabled
        } else {
            pal.text
        };
        p.text(header, &title, fonts.ui_bold, text, Align::Center);
        for (hot, dir, ar) in [
            (
                Hot::Prev,
                Direction::Left,
                Rect::new(header.x, header.y, ARROW_W, HEADER_H - 2.0),
            ),
            (
                Hot::Next,
                Direction::Right,
                Rect::new(header.right() - ARROW_W, header.y, ARROW_W, HEADER_H - 2.0),
            ),
        ] {
            if self.hot == Some(hot) && !cx.disabled {
                p.round_rect(
                    ar.inflate(-3.0),
                    m.radius,
                    Fill::Solid(pal.hover.fade(hover)),
                );
            }
            p.arrow(
                ar,
                dir,
                4.0,
                if cx.disabled {
                    pal.text_disabled
                } else {
                    pal.text_dim
                },
            );
        }
        for (i, name) in WEEKDAYS_SHORT.iter().enumerate() {
            let c = Self::cell(r, i);
            let wr = Rect::new(c.x, r.y + HEADER_H, c.w, WEEKDAYS_H);
            let color = if i >= 5 {
                pal.pink.mix(pal.text_dim, 0.4)
            } else {
                pal.text_dim
            };
            p.text(wr, tr(name), fonts.small, color, Align::Center);
        }
        let look = theme.row_selection(cx.focused, cx.window_active);
        let days = month_grid(self.shown.year, self.shown.month);
        for (i, d) in days.iter().enumerate() {
            let c = Self::cell(r, i);
            let inner = c.inflate(-1.0);
            let own = d.month == self.shown.month;
            let selected = *d == self.selected;
            if selected {
                p.row_selection(inner, m.radius, &look, false, false);
            } else if self.hot == Some(Hot::Day(i)) && !cx.disabled {
                p.round_rect(inner, m.radius, Fill::Solid(pal.hover.fade(hover)));
            }
            if self.today == Some(*d) {
                p.outline(inner, m.radius, pal.pink);
            }
            let color = if cx.disabled || !own {
                pal.text_disabled
            } else if selected {
                look.text
            } else if i % 7 >= 5 {
                pal.text.mix(pal.pink_light, 0.35)
            } else {
                pal.text
            };
            p.text(c, &d.day.to_string(), fonts.ui, color, Align::Center);
            if selected && cx.focused && cx.focus_visible {
                p.focus_ring(inner, m.radius);
            }
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        match event {
            WidgetEvent::PointerMove(pos) => {
                let hot = self.hit(cx.rect(), pos);
                if hot != self.hot {
                    self.hot = hot;
                    if self.hover.set(1.0, cx.now(), cx.theme().fast()) {
                        cx.animate();
                    }
                    cx.request_paint();
                }
                Response::Handled
            }
            WidgetEvent::PointerLeave => {
                self.hot = None;
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                clicks,
                ..
            } => {
                let id = cx.id();
                cx.focus(id, FocusReason::Pointer);
                match self.hit(cx.rect(), pos) {
                    Some(Hot::Prev) => self.turn(cx, -1),
                    Some(Hot::Next) => self.turn(cx, 1),
                    Some(Hot::Day(i)) => {
                        let d = month_grid(self.shown.year, self.shown.month)[i];
                        self.choose(cx, d);
                        if clicks == 2 {
                            cx.emit(ActionKind::Activated(d.to_days().max(0) as usize));
                        }
                    }
                    None => {}
                }
                Response::Handled
            }
            WidgetEvent::Scroll { delta, .. } => {
                let dy = match delta {
                    ScrollDelta::Lines { y, .. } => y,
                    ScrollDelta::Pixels { y, .. } => y / 24.0,
                };
                if dy.abs() >= 0.5 {
                    self.turn(cx, dy.signum() as i32);
                }
                Response::Handled
            }
            WidgetEvent::Key(k) if k.pressed && !k.mods.ctrl && !k.mods.alt => {
                let s = self.selected;
                let target = match k.keysym {
                    Keysym::LEFT => s.add_days(-1),
                    Keysym::RIGHT => s.add_days(1),
                    Keysym::UP => s.add_days(-7),
                    Keysym::DOWN => s.add_days(7),
                    Keysym::PAGE_UP => s.add_months(-1),
                    Keysym::PAGE_DOWN => s.add_months(1),
                    Keysym::HOME => Date::new(s.year, s.month, 1),
                    Keysym::END => Date::new(s.year, s.month, 31),
                    k2 if k2.is_enter() => {
                        cx.emit(ActionKind::Activated(s.to_days().max(0) as usize));
                        return Response::Handled;
                    }
                    _ => return Response::Ignored,
                };
                self.choose(cx, target);
                Response::Handled
            }
            WidgetEvent::FocusIn(_) | WidgetEvent::FocusOut => {
                cx.request_paint();
                Response::Handled
            }
            _ => Response::Ignored,
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn animate(&mut self, cx: &mut Cx<'_>, now: Instant) -> bool {
        cx.request_paint();
        self.hover.running(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Modifiers;
    use crate::widgets::testkit::{app_with, click, key, kinds, Clock};

    #[test]
    fn days_round_trip_over_four_centuries() {
        for days in (-150_000..150_000).step_by(97) {
            assert_eq!(Date::from_days(days).to_days(), days);
        }
        assert_eq!(Date::from_days(0), Date::new(1970, 1, 1));
        assert_eq!(Date::new(2000, 2, 29).add_days(1), Date::new(2000, 3, 1));
        assert_eq!(Date::new(2026, 12, 15).weekday(), 1);
        assert_eq!(Date::new(2024, 1, 31).add_months(1), Date::new(2024, 2, 29));
        assert_eq!(
            Date::new(2026, 1, 15).add_months(-1),
            Date::new(2025, 12, 15)
        );
        assert_eq!(days_in_month(1900, 2), 28);
        assert_eq!(Date::new(2003, 3, 9).german(), "09.03.2003");
    }

    #[test]
    fn month_pages_start_on_monday() {
        let g = month_grid(2026, 12);
        assert_eq!(g[0], Date::new(2026, 11, 30));
        assert_eq!(g[1], Date::new(2026, 12, 1));
        assert!(g.iter().step_by(7).all(|d| d.weekday() == 0));
    }

    #[test]
    fn keys_and_clicks_pick_dates() {
        let start = Date::new(2026, 12, 15);
        let (mut app, id) = app_with(Calendar::new(start), Size::new(224.0, 212.0));
        let mut t = Clock::new();
        let r = app.rect(id).unwrap_or_else(|| panic!("rect"));
        // The 1st sits in the second cell of the first week.
        click(&mut app, Calendar::cell(r, 1).center(), t.tick());
        key(&mut app, Keysym::DOWN, Modifiers::NONE, t.tick());
        key(&mut app, Keysym::PAGE_DOWN, Modifiers::NONE, t.tick());
        let days: Vec<_> = [
            Date::new(2026, 12, 1),
            Date::new(2026, 12, 8),
            Date::new(2027, 1, 8),
        ]
        .iter()
        .map(|d| ActionKind::ValueChanged(d.to_days() as f64))
        .collect();
        assert_eq!(kinds(&mut app), days);
        click(&mut app, Point::new(r.x + 5.0, r.y + 5.0), t.tick());
        let cal = app.widget::<Calendar>(id).unwrap_or_else(|| panic!("cal"));
        assert_eq!(cal.shown_month(), (2026, 12));
        assert_eq!(cal.date(), Date::new(2027, 1, 8));
    }
}
