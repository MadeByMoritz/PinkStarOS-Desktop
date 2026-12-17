// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The clock, the time zone, time synchronisation and the clock format.

use orbit_i18n::{mark, tr};
use std::rc::Rc;

use orbit_kit::widgets::{
    Button, Column, ComboBox, Label, LabelStyle, ListView, SpinBox, Switch, TextField, VecModel,
    VecRow,
};
use orbit_kit::{Action, ActionKind, App, WidgetId};
use orbit_settings::{DesktopSettings, Language, WeekStart};
use orbit_system::time::{TimeState, TimeZone};

use super::{
    list_current, list_height, select_row, set_choice, set_disabled, set_hidden, set_on, set_rows,
    set_text, Ctx, Page,
};
use crate::backend::{Done, Job};
use crate::catalog::fold;
use crate::model::format;
use crate::model::locale::{self, REGIONS};
use crate::ui::form::Builder;

const ZONE_ROWS: usize = 6;

const WEEK_STARTS: [WeekStart; 3] = [WeekStart::Monday, WeekStart::Saturday, WeekStart::Sunday];

/// The languages of the desktop. Their own names are not translated, so
/// everyone finds theirs.
const LANGUAGES: [(Language, &str); 3] = [
    (Language::System, mark("Wie das System")),
    (Language::De, "Deutsch"),
    (Language::En, "English"),
];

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
        tr("Auf diesem System ist kein Zeitabgleich eingerichtet.")
    } else if t.ntp && t.ntp_synchronized {
        tr("Die Uhr ist mit Zeitservern im Internet abgeglichen.")
    } else if t.ntp {
        tr("Die Uhr ist noch nicht abgeglichen.")
    } else {
        tr("Die Uhr läuft ohne Abgleich.")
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
    /// The time zone follows the place.
    follows: Option<WidgetId>,
    automatic: bool,
    filter: Option<WidgetId>,
    apply: Option<WidgetId>,
    list: Option<WidgetId>,
    available: bool,
    /// Day, month, year, hour and minute for setting the clock.
    fields: Vec<WidgetId>,
    set_clock: Option<WidgetId>,
    week: Option<WidgetId>,
    language: Option<WidgetId>,
    formats: Option<WidgetId>,
    locale_note: Option<WidgetId>,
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

    /// The clock is set by hand only while nothing else sets it.
    fn show_fields(&self, app: &mut App, ntp: bool) {
        for id in self.fields.iter().copied().chain(self.set_clock) {
            set_disabled(app, id, ntp || !self.available);
        }
    }

    fn set_by_hand(&self, app: &App, cx: &mut Ctx<'_>) {
        let values: Vec<i64> = self
            .fields
            .iter()
            .filter_map(|id| app.widget::<SpinBox>(*id))
            .map(|s| s.value().round() as i64)
            .collect();
        let [d, m, y, h, min] = values[..] else {
            return;
        };
        let Some(days) = format::days_of(y as i32, m as u32, d as u32) else {
            cx.note(tr("Diesen Tag gibt es nicht."));
            return;
        };
        let now = cx.backend.set_clock(days * 86_400 + h * 3600 + min * 60);
        cx.changed(now);
    }

    /// The zone is chosen by hand only while it does not follow the place.
    fn show_automatic(&mut self, app: &mut App, cx: &Ctx<'_>) {
        self.automatic =
            cx.load::<DesktopSettings>().time.automatic_zone && orbit_timezone::available();
        if let Some(id) = self.follows {
            set_on(app, id, self.automatic);
        }
        for id in [self.filter, self.list].into_iter().flatten() {
            set_disabled(app, id, self.automatic);
        }
        self.update_apply(app, cx);
    }

    fn zone_text(cx: &Ctx<'_>) -> String {
        let t = &cx.backend.snap.time;
        if t.timezone.is_empty() {
            return tr("Unbekannt").into();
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
            set_disabled(app, id, self.automatic || !(self.available && differs));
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

impl DateTime {
    fn inline(app: &mut App, id: Option<WidgetId>, text: &str) {
        if let Some(id) = id {
            set_text(app, id, text);
            set_hidden(app, id, text.is_empty());
        }
    }

    fn build_locale(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let s = b.section(page, tr("Sprache und Region"));
        let row = b.row(s, "locale.language");
        let current = cx.load::<DesktopSettings>().locale.language;
        let names: Vec<&str> = LANGUAGES.iter().map(|l| tr(l.1)).collect();
        let index = LANGUAGES.iter().position(|l| l.0 == current).unwrap_or(0);
        self.language = Some(b.add(row, ComboBox::new(&names).selected(index).width(240.0)));
        b.hint(
            row,
            tr("Gilt sofort für alle Programme von PinkStarOS. Fremde Programme folgen der Sprache des Systems, die mit umgestellt wird."),
        );

        let row = b.row(s, "locale.formats");
        let regions: Vec<String> = REGIONS
            .iter()
            .map(|(code, name)| format!("{} ({code})", tr(name)))
            .collect();
        let formats = b.add(row, ComboBox::new(&regions).width(240.0));
        self.formats = Some(formats);
        b.hint(
            row,
            tr("Schreibweise von Datum, Zahlen, Währung und Maßen in fremden Programmen."),
        );
        let note = b.hint(row, "");
        set_hidden(b.app, note, true);
        self.locale_note = Some(note);
        self.show_locale(b.app, cx);
        if !cx.backend.snap.locale_loaded {
            cx.out.jobs.push(Job::LoadLocale);
        }
    }

    /// Shows the formats the system uses; without the locale service the
    /// choice is greyed out.
    fn show_locale(&self, app: &mut App, cx: &Ctx<'_>) {
        let state = &cx.backend.snap.locale;
        if let Some(id) = self.formats {
            set_disabled(app, id, !state.available);
            let index = locale::formats_code(&state.entries).and_then(locale::region_index);
            set_choice(app, id, index);
        }
        if cx.backend.snap.locale_loaded && !state.available {
            Self::inline(
                app,
                self.locale_note,
                tr("Der Sprachdienst des Systems antwortet nicht; fremde Programme behalten ihre Sprache und ihre Formate."),
            );
        }
    }

    /// Sends new assignments to the system, unless a locale is missing.
    fn set_system(
        &self,
        app: &mut App,
        cx: &mut Ctx<'_>,
        language: Option<&str>,
        formats: Option<&str>,
    ) {
        let state = &cx.backend.snap.locale;
        if !state.available {
            return;
        }
        for code in language.iter().chain(formats.iter()) {
            let name = locale::locale_name(code);
            if !cx.backend.has_locale(&name) {
                Self::inline(
                    app,
                    self.locale_note,
                    &tr!(
                        "{name} ist auf diesem System nicht eingerichtet; fremde Programme bleiben unverändert.",
                        name = name
                    ),
                );
                return;
            }
        }
        let entries = locale::assign(&state.entries, language, formats);
        if entries != state.entries {
            cx.out.jobs.push(Job::SetLocale(entries));
        }
    }

    fn set_language(&mut self, app: &mut App, cx: &mut Ctx<'_>, language: Language) {
        Self::inline(app, self.locale_note, "");
        self.set_system(app, cx, locale::system_locale(language), None);
        // Last: this rebuilds the window in the new language.
        cx.save_desktop(|d| d.locale.language = language);
    }

    fn set_formats(&mut self, app: &mut App, cx: &mut Ctx<'_>, code: &str) {
        Self::inline(app, self.locale_note, "");
        self.set_system(app, cx, None, Some(code));
    }
}

impl Page for DateTime {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let t = cx.backend.snap.time.clone();
        *self = DateTime {
            available: t.timedate.is_available(),
            ..DateTime::default()
        };
        let s = b.section(page, tr("Uhr"));
        let row = b.row(s, "time.now");
        self.time = Some(b.add(row, Label::new("").style(LabelStyle::Heading)));
        self.date = Some(b.add(row, Label::new("").style(LabelStyle::Dim)));
        self.show_clock(b.app, cx);

        let row = b.row(s, "time.ntp");
        let ntp = b.add(row, Switch::new("").on(t.ntp));
        set_disabled(b.app, ntp, !(self.available && t.can_ntp));
        self.ntp = Some(ntp);
        self.sync = Some(b.hint(row, sync_text(&t)));

        let row = b.row(s, "time.set");
        let line = b.line(row);
        let (y, m, d) = format::ymd(cx.backend.local_now());
        let y = i32::try_from(y).unwrap_or(2000);
        let (h, min, _) = format::time_of_day(cx.backend.local_now());
        for (low, high, value, width) in [
            (1.0, 31.0, f64::from(d), 64.0),
            (1.0, 12.0, f64::from(m), 64.0),
            (2000.0, 2099.0, f64::from(y), 84.0),
            (0.0, 23.0, f64::from(h), 64.0),
            (0.0, 59.0, f64::from(min), 64.0),
        ] {
            let id = b.add(line, SpinBox::new(low, high, value));
            b.app.update_props(id, |p| {
                p.min.w = width;
                p.max.w = width;
            });
            self.fields.push(id);
        }
        self.set_clock = Some(b.add(line, Button::new(tr("Stellen"))));
        b.hint(
            row,
            tr("Tag, Monat, Jahr, Stunde und Minute. Geht nur, solange die Uhr nicht automatisch gestellt wird."),
        );
        self.show_fields(b.app, t.ntp);

        let row = b.row(s, "time.week");
        let days = [tr("Montag"), tr("Samstag"), tr("Sonntag")];
        let start = cx.load::<DesktopSettings>().panel.week_starts;
        let at = WEEK_STARTS.iter().position(|w| *w == start);
        self.week = Some(b.add(
            row,
            ComboBox::new(&days).selected(at.unwrap_or(0)).width(240.0),
        ));

        let row = b.row(s, "time.24h");
        let h24 = cx.load::<DesktopSettings>().panel.clock_24h;
        self.h24 = Some(b.add(row, Switch::new("").on(h24)));
        b.hint(row, tr("Gilt auch für die Uhr in der Leiste."));

        self.build_locale(b, page, cx);

        let s = b.section(page, tr("Zeitzone"));
        let row = b.row(s, "time.zone_auto");
        let follows = b.add(row, Switch::new(""));
        set_disabled(b.app, follows, !orbit_timezone::available());
        self.follows = Some(follows);
        b.hint(
            row,
            if orbit_timezone::available() {
                tr("Stellt die Zeitzone auf Reisen um. Dafür schickt GeoClue die WLAN-Netze in der Nähe an einen Ortungsdienst im Internet. Nahe einer Grenze oder mit VPN kann es danebenliegen.")
            } else {
                tr("Dafür fehlt das Paket geoclue-2.0.")
            },
        );

        let row = b.row(s, "time.zone");
        self.zone = Some(b.add(row, Label::new(&Self::zone_text(cx))));
        if !self.available {
            b.hint(
                row,
                tr("Der Zeitdienst des Systems antwortet nicht, deshalb lässt sich die Zeitzone nicht ändern."),
            );
            return;
        }
        let zones = cx.backend.zones();
        let line = b.line(row);
        self.filter = Some(
            b.add(
                line,
                TextField::new("")
                    .placeholder(tr("Stadt oder Region"))
                    .width(240.0),
            ),
        );
        self.apply = Some(b.add(line, Button::new(tr("Übernehmen"))));
        let list = b.add(
            row,
            ListView::new(VecModel::new(Vec::new()))
                .columns(vec![
                    Column::new(tr("Zeitzone"), 208.0),
                    Column::new(tr("Bemerkung"), 168.0),
                ])
                .placeholder(tr("Keine passende Zeitzone.")),
        );
        list_height(b.app, list, ZONE_ROWS, true);
        self.list = Some(list);
        self.zones = Some(zones);
        self.apply_filter(b.app, cx, "");
        b.hint(
            row,
            tr("Gilt für alle Benutzer dieses Rechners. Wer kein Administrator ist, braucht dafür das Passwort von einem."),
        );
        self.show_automatic(b.app, cx);
    }

    fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let src = Some(a.source);
        match &a.kind {
            ActionKind::Toggled(on) if src == self.ntp => {
                let now = cx.backend.set_ntp(*on);
                cx.changed(now);
            }
            ActionKind::Toggled(on) if src == self.follows => {
                cx.save::<DesktopSettings>(|d| d.time.automatic_zone = *on);
                self.show_automatic(app, cx);
            }
            ActionKind::Clicked if src == self.set_clock => self.set_by_hand(app, cx),
            ActionKind::Selected(Some(i)) if src == self.week => {
                if let Some(day) = WEEK_STARTS.get(*i) {
                    cx.save::<DesktopSettings>(|d| d.panel.week_starts = *day);
                }
            }
            ActionKind::Toggled(on) if src == self.h24 => {
                cx.save::<DesktopSettings>(|d| d.panel.clock_24h = *on);
                self.show_clock(app, cx);
            }
            ActionKind::Selected(Some(i)) if src == self.language => {
                if let Some(&(language, _)) = LANGUAGES.get(*i) {
                    self.set_language(app, cx, language);
                }
            }
            ActionKind::Selected(Some(i)) if src == self.formats => {
                if let Some(&(code, _)) = REGIONS.get(*i) {
                    self.set_formats(app, cx, code);
                }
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

    fn done(&mut self, app: &mut App, cx: &mut Ctx<'_>, done: &Done) {
        if let Done::LocaleSet(result) = done {
            match result {
                Ok(_) => Self::inline(
                    app,
                    self.locale_note,
                    tr("Fremde Programme übernehmen die Änderung bei der nächsten Anmeldung."),
                ),
                Err(e) => Self::inline(app, self.locale_note, e),
            }
            self.show_locale(app, cx);
        }
    }

    fn refresh(&mut self, app: &mut App, cx: &mut Ctx<'_>) {
        let t = cx.backend.snap.time.clone();
        if t.timedate.is_available() != self.available {
            cx.out.rebuild = true;
            return;
        }
        self.show_locale(app, cx);
        if let Some(id) = self.ntp {
            set_on(app, id, t.ntp);
        }
        self.show_fields(app, t.ntp);
        if let Some(id) = self.sync {
            set_text(app, id, sync_text(&t));
        }
        if let Some(id) = self.zone {
            set_text(app, id, &Self::zone_text(cx));
        }
        self.show_automatic(app, cx);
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
