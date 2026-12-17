// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The settings that make the desktop easier to see, hear and use,
//! gathered in one place. Text size, pointer size, animations and key
//! repeat are the same values the other pages change; nothing is stored
//! twice.

use orbit_i18n::{mark, tr};
use orbit_kit::widgets::{ComboBox, Switch};
use orbit_kit::{Action, ActionKind, App, WidgetId};
use orbit_settings::access::{Access, ColourFilter};
use orbit_settings::{DesktopSettings, InputSettings};

use super::mouse::{cursor_index, CURSOR_SIZES};
use super::{Ctx, Page};
use crate::ui::form::Builder;
use crate::ui::theme::{font_scale_index, FONT_SCALES};

/// Repeats per second when key repeat is switched back on.
const DEFAULT_REPEAT_RATE: u32 = 25;

const ZOOMS: [f64; 7] = [1.0, 1.25, 1.5, 2.0, 3.0, 4.0, 8.0];

const FILTERS: [(ColourFilter, &str); 6] = [
    (ColourFilter::None, mark("Aus")),
    (ColourFilter::Grey, mark("Graustufen")),
    (ColourFilter::Inverted, mark("Umgekehrt")),
    (ColourFilter::Protanopia, mark("Rotschwäche")),
    (ColourFilter::Deuteranopia, mark("Grünschwäche")),
    (ColourFilter::Tritanopia, mark("Blauschwäche")),
];

/// Times a key has to be held or is ignored, in milliseconds.
const DELAYS: [u32; 6] = [0, 100, 200, 300, 500, 1000];

/// A switch of `[accessibility]` with its place there.
type Field = fn(&mut Access) -> &mut bool;

#[derive(Default)]
pub struct Accessibility {
    font: Option<WidgetId>,
    cursor: Option<WidgetId>,
    motion: Option<WidgetId>,
    repeat: Option<WidgetId>,
    zoom: Option<WidgetId>,
    filter: Option<WidgetId>,
    slow: Option<WidgetId>,
    bounce: Option<WidgetId>,
    switches: Vec<(WidgetId, Field)>,
    /// The rate to restore when repeat is switched on again.
    last_rate: u32,
}

fn closest<T: Copy>(values: &[T], far: impl Fn(T) -> f64) -> usize {
    values
        .iter()
        .enumerate()
        .min_by(|a, b| far(*a.1).total_cmp(&far(*b.1)))
        .map_or(0, |(i, _)| i)
}

fn delay_index(ms: u32) -> usize {
    closest(&DELAYS, |d| f64::from(d.abs_diff(ms)))
}

fn zoom_index(zoom: f64) -> usize {
    closest(&ZOOMS, |z| (z - zoom).abs())
}

impl Accessibility {
    fn switch(
        &mut self,
        b: &mut Builder<'_>,
        section: WidgetId,
        key: &'static str,
        now: &Access,
        field: Field,
        hint: &str,
    ) {
        let row = b.row(section, key);
        let on = *field(&mut now.clone());
        let id = b.add(row, Switch::new("").on(on));
        b.hint(row, hint);
        self.switches.push((id, field));
    }
}

impl Page for Accessibility {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let desktop = cx.load::<DesktopSettings>();
        let (look, now) = (desktop.appearance, desktop.accessibility);
        let keyboard = cx.load::<InputSettings>().keyboard;
        self.switches.clear();
        self.last_rate = if keyboard.repeat_rate > 0 {
            keyboard.repeat_rate
        } else {
            DEFAULT_REPEAT_RATE
        };

        let s = b.section(page, tr("Sehen"));
        let row = b.row(s, "a11y.font");
        let sizes: Vec<&str> = FONT_SCALES.iter().map(|f| tr(f.1)).collect();
        self.font = Some(b.add(
            row,
            ComboBox::new(&sizes).selected(font_scale_index(look.font_scale)),
        ));
        b.hint(
            row,
            tr("Vergrößert die Schrift in allen Programmen von PinkStarOS."),
        );

        let row = b.row(s, "a11y.cursor");
        let cursors: Vec<String> = CURSOR_SIZES
            .iter()
            .map(|(px, name)| tr!("{name} ({n} px)", name = tr(name), n = px))
            .collect();
        let current = cursor_index(cx.backend.cursor_size());
        self.cursor = Some(b.add(row, ComboBox::new(&cursors).selected(current).width(200.0)));

        self.switch(
            b,
            s,
            "a11y.contrast",
            &now,
            |a| &mut a.high_contrast,
            tr("Weiße Schrift auf Schwarz, mit hellen Rändern um alles Bedienbare."),
        );

        let row = b.row(s, "a11y.zoom");
        let zooms: Vec<String> = ZOOMS
            .iter()
            .map(|z| match *z {
                z if z <= 1.0 => tr("Aus").to_owned(),
                z => format!("{} %", (z * 100.0).round()),
            })
            .collect();
        self.zoom = Some(b.add(row, ComboBox::new(&zooms).selected(zoom_index(now.zoom))));
        b.hint(
            row,
            tr("Vergrößert alles um den Zeiger. Jederzeit: Super und Plus, Minus oder 0."),
        );

        let row = b.row(s, "a11y.filter");
        let filters = FILTERS.map(|(_, name)| tr(name));
        let chosen = FILTERS.iter().position(|(f, _)| *f == now.colour_filter);
        self.filter = Some(
            b.add(
                row,
                ComboBox::new(&filters)
                    .selected(chosen.unwrap_or(0))
                    .width(200.0),
            ),
        );

        self.switch(
            b,
            s,
            "a11y.reader",
            &now,
            |a| &mut a.screen_reader,
            tr("Liest vor, was gerade gewählt ist, und neue Meldungen. Für Programme anderer Hersteller startet Orca (Paket orca)."),
        );

        let row = b.row(s, "a11y.motion");
        self.motion = Some(b.add(row, Switch::new("").on(!look.animations)));
        b.hint(
            row,
            tr("Schaltet die Animationen von Fenstern, Menüs und Schaltern ab."),
        );

        let s = b.section(page, tr("Hören"));
        self.switch(
            b,
            s,
            "a11y.flash",
            &now,
            |a| &mut a.flash,
            tr("Der Bildschirm leuchtet kurz auf, wenn eine Meldung kommt oder ein Programm läutet."),
        );

        let s = b.section(page, tr("Tippen"));
        self.switch(
            b,
            s,
            "a11y.sticky",
            &now,
            |a| &mut a.sticky_keys,
            tr("Umschalt, Strg, Alt und Super gelten nach dem Antippen für die nächste Taste. Zweimal antippen hält sie fest."),
        );
        let delays: Vec<String> = DELAYS
            .iter()
            .map(|ms| match ms {
                0 => tr("Aus").to_owned(),
                ms => format!("{ms} ms"),
            })
            .collect();
        let row = b.row(s, "a11y.slow");
        self.slow = Some(b.add(
            row,
            ComboBox::new(&delays).selected(delay_index(now.slow_keys_ms)),
        ));
        b.hint(
            row,
            tr("So lange muss eine Taste gehalten werden, damit sie zählt."),
        );
        let row = b.row(s, "a11y.bounce");
        self.bounce = Some(b.add(
            row,
            ComboBox::new(&delays).selected(delay_index(now.bounce_keys_ms)),
        ));
        b.hint(
            row,
            tr("Dieselbe Taste zählt in dieser Zeit nicht noch einmal."),
        );
        let row = b.row(s, "a11y.repeat");
        self.repeat = Some(b.add(row, Switch::new("").on(keyboard.repeat_rate > 0)));
        b.hint(
            row,
            tr("Ausgeschaltet schreibt eine gehaltene Taste ihr Zeichen nur einmal. Verzögerung und Geschwindigkeit stehen unter „Tastatur und Tastenkürzel“."),
        );
        self.switch(
            b,
            s,
            "a11y.osk",
            &now,
            |a| &mut a.screen_keyboard,
            tr("Zeigt eine Tastatur am unteren Rand, zum Tippen mit Maus oder Finger."),
        );

        let s = b.section(page, tr("Zeigen"));
        self.switch(
            b,
            s,
            "a11y.mousekeys",
            &now,
            |a| &mut a.mouse_keys,
            tr("Der Ziffernblock bewegt den Zeiger, 5 klickt."),
        );
    }

    fn action(&mut self, _app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let src = Some(a.source);
        match &a.kind {
            ActionKind::Selected(Some(i)) if src == self.font => {
                if let Some(&(f, _)) = FONT_SCALES.get(*i) {
                    cx.save_desktop(|d| d.appearance.font_scale = f);
                }
            }
            ActionKind::Selected(Some(i)) if src == self.cursor => {
                if let Some(&(size, _)) = CURSOR_SIZES.get(*i) {
                    let result = cx.backend.set_cursor_size(size);
                    cx.fail(result);
                }
            }
            ActionKind::Selected(Some(i)) if src == self.zoom => {
                if let Some(&zoom) = ZOOMS.get(*i) {
                    cx.save_desktop(|d| d.accessibility.zoom = zoom);
                }
            }
            ActionKind::Selected(Some(i)) if src == self.filter => {
                if let Some(&(filter, _)) = FILTERS.get(*i) {
                    cx.save_desktop(|d| d.accessibility.colour_filter = filter);
                }
            }
            ActionKind::Selected(Some(i)) if src == self.slow => {
                let ms = DELAYS.get(*i).copied().unwrap_or(0);
                cx.save_desktop(|d| d.accessibility.slow_keys_ms = ms);
            }
            ActionKind::Selected(Some(i)) if src == self.bounce => {
                let ms = DELAYS.get(*i).copied().unwrap_or(0);
                cx.save_desktop(|d| d.accessibility.bounce_keys_ms = ms);
            }
            ActionKind::Toggled(on) if src == self.motion => {
                let animations = !*on;
                cx.save_desktop(|d| d.appearance.animations = animations);
            }
            ActionKind::Toggled(on) if src == self.repeat => {
                let rate = if *on { self.last_rate } else { 0 };
                cx.save::<InputSettings>(|s| s.keyboard.repeat_rate = rate);
            }
            ActionKind::Toggled(on) => {
                let Some((_, field)) = self.switches.iter().find(|(id, _)| *id == a.source) else {
                    return false;
                };
                cx.save_desktop(|d| *field(&mut d.accessibility) = *on);
            }
            _ => return false,
        }
        true
    }

    fn refresh(&mut self, _app: &mut App, _cx: &mut Ctx<'_>) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_of_the_file_show_as_the_nearest_choice() {
        assert_eq!(delay_index(0), 0);
        assert_eq!(delay_index(260), 3);
        assert_eq!(zoom_index(1.0), 0);
        assert_eq!(zoom_index(12.0), ZOOMS.len() - 1);
    }
}
