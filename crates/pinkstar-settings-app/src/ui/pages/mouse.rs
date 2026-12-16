// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Pointer speed, scroll direction, tapping and the size of the pointer.

use pinkstar_i18n::{mark, tr};
use pinkstar_kit::widgets::{ComboBox, Label, LabelStyle, Slider, Switch};
use pinkstar_kit::{Action, ActionKind, App, WidgetId};
use pinkstar_settings::{InputSettings, TouchpadScroll};

use super::{min_width, Ctx, Page};
use crate::ui::form::Builder;
use crate::ui::widgets::testarea::{TestArea, Texts};

/// Pointer sizes offered, in logical pixels; Xcursor themes ship these.
pub const CURSOR_SIZES: [(u32, &str); 4] = [
    (24, mark("Normal")),
    (32, mark("Groß")),
    (48, mark("Sehr groß")),
    (64, mark("Riesig")),
];

/// The ways two fingers scroll, under their names.
const SCROLLING: [(TouchpadScroll, &str); 2] = [
    (TouchpadScroll::PinkStarOS, mark("PinkStarOS Style")),
    (TouchpadScroll::Classic, mark("Klassisch")),
];

/// Index of the offered size closest to `size`.
pub fn cursor_index(size: u32) -> usize {
    CURSOR_SIZES
        .iter()
        .enumerate()
        .min_by_key(|(_, (s, _))| s.abs_diff(size))
        .map_or(0, |(i, _)| i)
}

/// Steps of the speed slider; libinput takes -1 to 1.
const SPEED_STEP: f64 = 0.1;

#[derive(Default)]
pub struct Mouse {
    speed: Option<WidgetId>,
    natural: Option<WidgetId>,
    touchpad: Option<WidgetId>,
    tap: Option<WidgetId>,
    cursor: Option<WidgetId>,
}

impl Page for Mouse {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let p = cx.load::<InputSettings>().pointer;
        let s = b.section(page, tr("Maus und Touchpad"));
        let row = b.row(s, "mouse.speed");
        let line = b.line(row);
        b.add(line, Label::new(tr("Langsam")).style(LabelStyle::Dim));
        let speed = b.add(line, Slider::new(-1.0, 1.0, p.speed).step(SPEED_STEP));
        min_width(b.app, speed, 240.0);
        b.add(line, Label::new(tr("Schnell")).style(LabelStyle::Dim));
        self.speed = Some(speed);

        let row = b.row(s, "mouse.touchpad_scroll");
        let names = SCROLLING.map(|(_, name)| tr(name));
        let current = SCROLLING
            .iter()
            .position(|(way, _)| *way == p.touchpad_scroll)
            .unwrap_or(0);
        self.touchpad = Some(b.add(row, ComboBox::new(&names).selected(current).width(200.0)));
        b.hint(
            row,
            tr("PinkStarOS Style: Finger nach oben geht auf der Seite nach unten, wie unter Windows 11 und am Handy. Klassisch: genau andersherum."),
        );

        let row = b.row(s, "mouse.natural");
        self.natural = Some(b.add(row, Switch::new("").on(p.natural_scroll)));
        b.hint(row, tr("Dreht die Richtung des Mausrads um."));

        let row = b.row(s, "mouse.tap");
        self.tap = Some(b.add(row, Switch::new("").on(p.tap_to_click)));
        b.hint(row, tr("Ein kurzes Tippen auf das Touchpad klickt."));

        let row = b.row(s, "mouse.test");
        b.add(
            row,
            TestArea::new(Texts(
                [
                    tr("Hier klicken, doppelklicken und scrollen"),
                    tr("Linksklick"),
                    tr("Doppelklick"),
                    tr("Mittelklick"),
                    tr("Rechtsklick"),
                    tr("Nach oben gescrollt"),
                    tr("Nach unten gescrollt"),
                ]
                .map(str::to_owned),
            )),
        );

        let s = b.section(page, tr("Mauszeiger"));
        let row = b.row(s, "mouse.cursor_size");
        let sizes: Vec<String> = CURSOR_SIZES
            .iter()
            .map(|(px, name)| tr!("{name} ({n} px)", name = tr(name), n = px))
            .collect();
        let current = cursor_index(cx.backend.cursor_size());
        self.cursor = Some(b.add(row, ComboBox::new(&sizes).selected(current).width(200.0)));
        b.hint(
            row,
            tr("Gilt sofort für den Desktop; laufende Programme übernehmen die Größe beim nächsten Start."),
        );
    }

    fn action(&mut self, _app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let src = Some(a.source);
        match &a.kind {
            ActionKind::ValueChanged(v) if src == self.speed => {
                let v = (v / SPEED_STEP).round() * SPEED_STEP;
                cx.save::<InputSettings>(|s| s.pointer.speed = v);
            }
            ActionKind::Toggled(on) if src == self.natural => {
                cx.save::<InputSettings>(|s| s.pointer.natural_scroll = *on);
            }
            ActionKind::Selected(Some(i)) if src == self.touchpad => {
                if let Some(&(way, _)) = SCROLLING.get(*i) {
                    cx.save::<InputSettings>(|s| s.pointer.touchpad_scroll = way);
                }
            }
            ActionKind::Selected(Some(i)) if src == self.cursor => {
                if let Some(&(size, _)) = CURSOR_SIZES.get(*i) {
                    let result = cx.backend.set_cursor_size(size);
                    cx.fail(result);
                }
            }
            ActionKind::Toggled(on) if src == self.tap => {
                cx.save::<InputSettings>(|s| s.pointer.tap_to_click = *on);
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
    fn cursor_sizes_snap_to_the_nearest_choice() {
        assert_eq!(cursor_index(24), 0);
        assert_eq!(cursor_index(30), 1);
        assert_eq!(cursor_index(40), 1);
        assert_eq!(cursor_index(200), 3);
        assert_eq!(cursor_index(0), 0);
    }
}
