// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! What the panel shows: its optional parts and the clock. Every switch
//! here is a setting the panel reads from `desktop.toml` and follows while
//! it runs, so the real panel at the edge of the screen is the preview.

use orbit_i18n::tr;
use orbit_kit::widgets::{ComboBox, SpinBox, Switch};
use orbit_kit::{Action, ActionKind, App, WidgetId};
use orbit_settings::{DesktopSettings, Desktops, Panel as PanelSettings, PanelPosition};

use super::{Ctx, Page};
use crate::ui::form::Builder;

/// A switch of the page and the setting behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Option_ {
    Search,
    Desktops,
    Titles,
    Clock24h,
    Seconds,
    Date,
    Battery,
    Hide,
}

impl Option_ {
    pub const ALL: [Option_; 8] = [
        Option_::Hide,
        Option_::Search,
        Option_::Desktops,
        Option_::Titles,
        Option_::Clock24h,
        Option_::Seconds,
        Option_::Date,
        Option_::Battery,
    ];

    /// The catalog key of the row.
    pub fn key(self) -> &'static str {
        match self {
            Option_::Search => "panel.search",
            Option_::Desktops => "panel.desktops",
            Option_::Titles => "panel.titles",
            Option_::Clock24h => "clock.24h",
            Option_::Seconds => "clock.seconds",
            Option_::Date => "clock.date",
            Option_::Battery => "panel.battery",
            Option_::Hide => "panel.hide",
        }
    }

    pub fn get(self, p: &PanelSettings) -> bool {
        match self {
            Option_::Search => p.show_search,
            Option_::Desktops => p.show_desktops,
            Option_::Titles => p.task_titles,
            Option_::Clock24h => p.clock_24h,
            Option_::Seconds => p.clock_seconds,
            Option_::Date => p.clock_date,
            Option_::Battery => p.battery_percent,
            Option_::Hide => p.auto_hide,
        }
    }

    pub fn set(self, p: &mut PanelSettings, on: bool) {
        match self {
            Option_::Search => p.show_search = on,
            Option_::Desktops => p.show_desktops = on,
            Option_::Titles => p.task_titles = on,
            Option_::Clock24h => p.clock_24h = on,
            Option_::Seconds => p.clock_seconds = on,
            Option_::Date => p.clock_date = on,
            Option_::Battery => p.battery_percent = on,
            Option_::Hide => p.auto_hide = on,
        }
    }

    fn hint(self) -> Option<&'static str> {
        match self {
            Option_::Search => Some(tr(
                "Das Feld neben dem Startknopf; ohne es sucht das Startmenü weiterhin beim Tippen.",
            )),
            Option_::Desktops => Some(tr(
                "Die Felder rechts vom Startknopf. Super+1 bis Super+9 wechseln auch ohne sie.",
            )),
            Option_::Titles => Some(tr("Ohne Titel zeigt die Fensterliste nur die Symbole.")),
            Option_::Date => Some(tr("Das Datum steht unter der Uhrzeit.")),
            Option_::Hide => Some(tr(
                "Die Leiste kommt, wenn der Zeiger an ihren Rand stößt. Das schont OLED-Bildschirme.",
            )),
            Option_::Clock24h | Option_::Seconds | Option_::Battery => None,
        }
    }
}

#[derive(Default)]
pub struct Panel {
    switches: Vec<(Option_, WidgetId)>,
    position: Option<WidgetId>,
    count: Option<WidgetId>,
    zoom: Option<WidgetId>,
}

impl Page for Panel {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let settings = cx.load::<DesktopSettings>();
        let p = settings.panel;
        self.switches.clear();
        let bar = b.section(page, tr("Leiste"));
        let row = b.row(bar, "panel.position");
        let scale_row = b.row(bar, "panel.scale");
        let labels: Vec<String> = (24..=64)
            .map(|h| format!("{} %", (h * 100 + 18) / 36))
            .collect();
        let names: Vec<&str> = labels.iter().map(String::as_str).collect();
        self.zoom = Some(b.add(
            scale_row,
            ComboBox::new(&names).selected((p.height - 24) as usize),
        ));
        let place = usize::from(p.position == PanelPosition::Top);
        let places = ComboBox::new(&[tr("Unten"), tr("Oben")]).selected(place);
        self.position = Some(b.add(row, places));
        let desktops = b.section(page, tr("Desktops"));
        let row = b.row(desktops, "desktops.count");
        let (least, most) = (*Desktops::COUNTS.start(), *Desktops::COUNTS.end());
        self.count = Some(b.add(
            row,
            SpinBox::new(
                f64::from(least),
                f64::from(most),
                f64::from(settings.desktops.count),
            ),
        ));
        b.hint(
            row,
            tr("Gilt für jeden Bildschirm. Fenster von wegfallenden Desktops kommen auf den letzten."),
        );
        let clock = b.section(page, tr("Uhr"));
        for option in Option_::ALL {
            let section = match option {
                Option_::Hide
                | Option_::Search
                | Option_::Desktops
                | Option_::Titles
                | Option_::Battery => bar,
                Option_::Clock24h | Option_::Seconds | Option_::Date => clock,
            };
            let row = b.row(section, option.key());
            let switch = b.add(row, Switch::new("").on(option.get(&p)));
            if let Some(hint) = option.hint() {
                b.hint(row, hint);
            }
            self.switches.push((option, switch));
        }
        b.hint(page, tr("Änderungen erscheinen sofort in der Leiste."));
    }

    fn action(&mut self, _app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        if let (ActionKind::Selected(Some(i)), true) = (&a.kind, Some(a.source) == self.position) {
            let position = if *i == 1 {
                PanelPosition::Top
            } else {
                PanelPosition::Bottom
            };
            cx.save::<DesktopSettings>(|d| d.panel.position = position);
            return true;
        }
        if let (ActionKind::ValueChanged(v), true) = (&a.kind, Some(a.source) == self.count) {
            let count = v.round() as u32;
            cx.save::<DesktopSettings>(|d| d.desktops.count = count);
        }
        if let (ActionKind::Selected(Some(i)), true) = (&a.kind, Some(a.source) == self.zoom) {
            cx.save::<DesktopSettings>(|d| d.panel.height = 24 + *i as u32);
            return true;
        }
        let ActionKind::Toggled(on) = a.kind else {
            return false;
        };
        let Some(&(option, _)) = self.switches.iter().find(|(_, id)| *id == a.source) else {
            return false;
        };
        cx.save::<DesktopSettings>(|d| option.set(&mut d.panel, on));
        true
    }

    fn refresh(&mut self, _app: &mut App, _cx: &mut Ctx<'_>) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_switch_reads_and_writes_its_own_setting() {
        for option in Option_::ALL {
            let mut p = PanelSettings::default();
            let before = option.get(&p);
            option.set(&mut p, !before);
            assert_eq!(option.get(&p), !before, "{option:?}");
            // Nothing else moved.
            for other in Option_::ALL.into_iter().filter(|o| *o != option) {
                assert_eq!(
                    other.get(&p),
                    other.get(&PanelSettings::default()),
                    "{option:?} changed {other:?}"
                );
            }
            assert!(crate::catalog::setting(option.key()).is_some());
        }
    }
}
