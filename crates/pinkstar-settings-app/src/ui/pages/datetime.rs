// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The clock, the time zone, time synchronisation and the clock format.

use std::rc::Rc;

use pinkstar_kit::widgets::{
    Button, Column, Label, LabelStyle, ListView, Switch, TextField, VecModel, VecRow,
};
use pinkstar_kit::{Action, ActionKind, App, WidgetId};
use pinkstar_settings::DesktopSettings;
use pinkstar_system::time::{TimeState, TimeZone};

use super::{
    list_current, list_height, select_row, set_disabled, set_on, set_rows, set_text, Ctx, Page,
};
use crate::catalog::fold;
use crate::model::format;
use crate::ui::form::Builder;

const ZONE_ROWS: usize = 6;

/// The zones whose name, remark or country code contain `query`, as
/// indices into `zones`.
pub fn filter_zones(zones: &[TimeZone], query: &str) -> Vec<usize> {
    let q = fold(query.trim()).replace(' ', "_");
    zones
        .iter()
        .enumerate()
        .filter(|(_, z)| {
            q.is_empty()
                || fold(&z.name).contains(&q)
                || fold(&z.comment).replace(' ', "_").contains(&q)
                || z.country_codes.iter().any(|c| fold(c) == q)
        })
        .map(|(i, _)| i)
        .collect()
}

/// `America/New_York` as "America/New York".
pub fn zone_label(name: &str) -> String {
    name.replace('_', " ")
}

fn rows(zones: &[TimeZone], shown: &[usize]) -> Vec<VecRow> {
    shown
        .iter()
        .filter_map(|&i| zones.get(i))
        .map(|z| VecRow::new(&[zone_label(&z.name), z.comment.clone()]))
        .collect()
}

fn sync_text(t: &TimeState) -> &'static str {
    if !t.can_ntp {
        "Auf diesem System ist kein Zeitabgleich eingerichtet."
    } else if t.ntp && t.ntp_synchronized {
        "Die Uhr ist mit Zeitservern im Internet abgeglichen."
    } else if t.ntp {
        "Die Uhr ist noch nicht abgeglichen."
    } else {
        "Die Uhr läuft ohne Abgleich."
    }
}

#[derive(Default)]
pub struct DateTime {
    zones: Option<Rc<[TimeZone]>>,
    /// Indices into `zones` of the listed zones.
    shown: Vec<usize>,
    time: Option<WidgetId>,
    date: Option<WidgetId>,
    ntp: Option<WidgetId>,
    sync: Option<WidgetId>,
    h24: Option<WidgetId>,
    zone: Option<WidgetId>,
    filter: Option<WidgetId>,
    apply: Option<WidgetId>,
    list: Option<WidgetId>,
    available: bool,
}

impl DateTime {
    fn show_clock(&self, app: &mut App, cx: &Ctx<'_>) {
        let now = cx.backend.local_now();
        let h24 = cx.load::<DesktopSettings>().panel.clock_24h;
        let (h, m, s) = format::time_of_day(now);
        if let Some(id) = self.time {
            set_text(app, id, &format::clock(h, m, s, h24, true));
        }
        if let Some(id) = self.date {
            set_text(app, id, &format::date(now));
        }
    }

    fn zone_text(cx: &Ctx<'_>) -> String {
        let t = &cx.backend.snap.time;
        if t.timezone.is_empty() {
            return "Unbekannt".into();
        }
        format!(
            "{} ({})",
            zone_label(&t.timezone),
            format::utc_offset(cx.backend.utc_offset())
        )
    }

    fn selected_zone(&self, app: &App) -> Option<String> {
        let zones = self.zones.as_ref()?;
        let row = self.list.and_then(|l| list_current(app, l))?;
        let i = *self.shown.get(row)?;
        zones.get(i).map(|z| z.name.clone())
    }

    fn update_apply(&self, app: &mut App, cx: &Ctx<'_>) {
        let differs = self
            .selected_zone(app)
            .is_some_and(|z| z != cx.backend.snap.time.timezone);
        if let Some(id) = self.apply {
            set_disabled(app, id, !(self.available && differs));
        }
    }

    fn apply_filter(&mut self, app: &mut App, cx: &Ctx<'_>, query: &str) {
        let (Some(zones), Some(list)) = (self.zones.clone(), self.list) else {
            return;
        };
        self.shown = filter_zones(&zones, query);
        set_rows(app, list, rows(&zones, &self.shown));
        let current = &cx.backend.snap.time.timezone;
        let row = self
            .shown
            .iter()
            .position(|&i| zones.get(i).is_some_and(|z| &z.name == current));
        select_row(app, list, row.or((!self.shown.is_empty()).then_some(0)));
        self.update_apply(app, cx);
    }

    fn set_zone(&mut self, app: &mut App, cx: &mut Ctx<'_>) {
        if let Some(zone) = self.selected_zone(app) {
            if zone != cx.backend.snap.time.timezone {
                let now = cx.backend.set_timezone(&zone);
                cx.changed(now);
            }
        }
    }
}

impl Page for DateTime {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let t = cx.backend.snap.time.clone();
        *self = DateTime {
            available: t.timedate.is_available(),
            ..DateTime::default()
        };
        let s = b.section(page, "Uhr");
        let row = b.row(s, "time.now");
        self.time = Some(b.add(row, Label::new("").style(LabelStyle::Heading)));
        self.date = Some(b.add(row, Label::new("").style(LabelStyle::Dim)));
        self.show_clock(b.app, cx);

        let row = b.row(s, "time.ntp");
        let ntp = b.add(row, Switch::new("").on(t.ntp));
        set_disabled(b.app, ntp, !(self.available && t.can_ntp));
        self.ntp = Some(ntp);
        self.sync = Some(b.hint(row, sync_text(&t)));

        let row = b.row(s, "time.24h");
        let h24 = cx.load::<DesktopSettings>().panel.clock_24h;
        self.h24 = Some(b.add(row, Switch::new("").on(h24)));
        b.hint(row, "Gilt auch für die Uhr in der Leiste.");

        let s = b.section(page, "Zeitzone");
        let row = b.row(s, "time.zone");
        self.zone = Some(b.add(row, Label::new(&Self::zone_text(cx))));
        if !self.available {
            b.hint(
                row,
                "Der Zeitdienst des Systems antwortet nicht, deshalb lässt sich die Zeitzone nicht ändern.",
            );
            return;
        }
        let zones = cx.backend.zones();
        let line = b.line(row);
        self.filter = Some(
            b.add(
                line,
                TextField::new("")
                    .placeholder("Stadt oder Region")
                    .width(240.0),
            ),
        );
        self.apply = Some(b.add(line, Button::new("Übernehmen")));
        let list = b.add(
            row,
            ListView::new(VecModel::new(Vec::new()))
                .columns(vec![
                    Column::new("Zeitzone", 224.0),
                    Column::new("Bemerkung", 192.0),
                ])
                .placeholder("Keine passende Zeitzone."),
        );
        list_height(b.app, list, ZONE_ROWS, true);
        self.list = Some(list);
        self.zones = Some(zones);
        self.apply_filter(b.app, cx, "");
        b.hint(
            row,
            "Das Ändern der Zeitzone fragt nach dem Passwort eines Administrators.",
        );
    }

    fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let src = Some(a.source);
        match &a.kind {
            ActionKind::Toggled(on) if src == self.ntp => {
                let now = cx.backend.set_ntp(*on);
                cx.changed(now);
            }
            ActionKind::Toggled(on) if src == self.h24 => {
                cx.save::<DesktopSettings>(|d| d.panel.clock_24h = *on);
                self.show_clock(app, cx);
            }
            ActionKind::TextChanged(q) if src == self.filter => {
                let q = q.clone();
                self.apply_filter(app, cx, &q);
            }
            ActionKind::Submitted(_) if src == self.filter => self.set_zone(app, cx),
            ActionKind::Selected(_) if src == self.list => self.update_apply(app, cx),
            ActionKind::Activated(_) if src == self.list => self.set_zone(app, cx),
            ActionKind::Clicked if src == self.apply => self.set_zone(app, cx),
            _ => return false,
        }
        true
    }

    fn refresh(&mut self, app: &mut App, cx: &mut Ctx<'_>) {
        let t = cx.backend.snap.time.clone();
        if t.timedate.is_available() != self.available {
            cx.out.rebuild = true;
            return;
        }
        if let Some(id) = self.ntp {
            set_on(app, id, t.ntp);
        }
        if let Some(id) = self.sync {
            set_text(app, id, sync_text(&t));
        }
        if let Some(id) = self.zone {
            set_text(app, id, &Self::zone_text(cx));
        }
        self.update_apply(app, cx);
        self.show_clock(app, cx);
    }

    fn ticks(&self) -> bool {
        true
    }

    fn tick(&mut self, app: &mut App, cx: &mut Ctx<'_>) {
        self.show_clock(app, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zone(name: &str, cc: &str, comment: &str) -> TimeZone {
        TimeZone {
            name: name.into(),
            country_codes: vec![cc.into()],
            coordinates: String::new(),
            comment: comment.into(),
        }
    }

    #[test]
    fn zones_are_found_by_name_remark_and_country() {
        let zones = [
            zone("Europe/Berlin", "DE", "most of Germany"),
            zone("America/New_York", "US", "Eastern (most areas)"),
            zone("Europe/Zurich", "CH", ""),
        ];
        assert_eq!(filter_zones(&zones, ""), vec![0, 1, 2]);
        assert_eq!(filter_zones(&zones, "berlin"), vec![0]);
        assert_eq!(filter_zones(&zones, "new york"), vec![1]);
        assert_eq!(filter_zones(&zones, "eastern"), vec![1]);
        assert_eq!(filter_zones(&zones, "ch"), vec![2]);
        assert_eq!(filter_zones(&zones, "europe"), vec![0, 2]);
    }

    #[test]
    fn zone_names_read_without_underscores() {
        assert_eq!(zone_label("America/New_York"), "America/New York");
    }

    #[test]
    fn sync_state_is_explained() {
        let mut t = TimeState {
            can_ntp: true,
            ntp: true,
            ntp_synchronized: true,
            ..TimeState::default()
        };
        assert!(sync_text(&t).contains("abgeglichen"));
        t.ntp = false;
        assert_eq!(sync_text(&t), "Die Uhr läuft ohne Abgleich.");
        t.can_ntp = false;
        assert!(sync_text(&t).contains("kein Zeitabgleich"));
    }
}
