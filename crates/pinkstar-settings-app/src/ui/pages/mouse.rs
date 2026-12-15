// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Pointer speed, scroll direction and tapping.

use pinkstar_kit::widgets::{Label, LabelStyle, Slider, Switch};
use pinkstar_kit::{Action, ActionKind, App, WidgetId};
use pinkstar_settings::InputSettings;

use super::{min_width, Ctx, Page};
use crate::ui::form::Builder;

/// Steps of the speed slider; libinput takes -1 to 1.
const SPEED_STEP: f64 = 0.1;

#[derive(Default)]
pub struct Mouse {
    speed: Option<WidgetId>,
    natural: Option<WidgetId>,
    tap: Option<WidgetId>,
}

impl Page for Mouse {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let p = cx.load::<InputSettings>().pointer;
        let s = b.section(page, "Maus und Touchpad");
        let row = b.row(s, "mouse.speed");
        let line = b.line(row);
        b.add(line, Label::new("Langsam").style(LabelStyle::Dim));
        let speed = b.add(line, Slider::new(-1.0, 1.0, p.speed).step(SPEED_STEP));
        min_width(b.app, speed, 240.0);
        b.add(line, Label::new("Schnell").style(LabelStyle::Dim));
        self.speed = Some(speed);

        let row = b.row(s, "mouse.natural");
        self.natural = Some(b.add(row, Switch::new("").on(p.natural_scroll)));
        b.hint(
            row,
            "Der Inhalt folgt den Fingern wie auf einem Touchscreen.",
        );

        let row = b.row(s, "mouse.tap");
        self.tap = Some(b.add(row, Switch::new("").on(p.tap_to_click)));
        b.hint(row, "Ein kurzes Tippen auf das Touchpad klickt.");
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
            ActionKind::Toggled(on) if src == self.tap => {
                cx.save::<InputSettings>(|s| s.pointer.tap_to_click = *on);
            }
            _ => return false,
        }
        true
    }

    fn refresh(&mut self, _app: &mut App, _cx: &mut Ctx<'_>) {}
}
