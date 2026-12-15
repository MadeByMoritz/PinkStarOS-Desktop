// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Where the panel sits, how tall it is and what its clock shows.

use pinkstar_i18n::tr;
use pinkstar_kit::layout::Axis;
use pinkstar_kit::widgets::{Label, LabelStyle, Radio, RadioGroup, Slider, Switch};
use pinkstar_kit::{Action, ActionKind, App, WidgetId};
use pinkstar_settings::{DesktopSettings, PanelPosition};

use super::{min_width, set_text, Ctx, Page};
use crate::backend::Backend;
use crate::model::format;
use crate::ui::form::Builder;
use crate::ui::widgets::preview::{Look, PanelPreview};

const HEIGHT_MIN: f64 = 24.0;
const HEIGHT_MAX: f64 = 64.0;
/// Heights stay on the 4 px grid.
const HEIGHT_STEP: f64 = 4.0;

#[derive(Default)]
pub struct Panel {
    preview: Option<WidgetId>,
    position: Option<WidgetId>,
    height: Option<WidgetId>,
    height_label: Option<WidgetId>,
    h24: Option<WidgetId>,
    seconds: Option<WidgetId>,
    date: Option<WidgetId>,
}

fn look(p: &pinkstar_settings::Panel, backend: &Backend) -> Look {
    let now = backend.local_now();
    let (h, m, s) = format::time_of_day(now);
    Look {
        top: p.position == PanelPosition::Top,
        height: p.height,
        time: format::clock(h, m, s, p.clock_24h, p.clock_seconds),
        date: p.clock_date.then(|| format::short_date(now)),
    }
}

fn px(h: u32) -> String {
    format!("{h} px")
}

impl Panel {
    fn update_preview(&self, app: &mut App, cx: &Ctx<'_>) {
        let l = look(&cx.load::<DesktopSettings>().panel, cx.backend);
        if let Some(id) = self.preview {
            app.with_widget::<PanelPreview, _>(id, |w, c| w.set(c, l));
        }
    }
}

impl Page for Panel {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let p = cx.load::<DesktopSettings>().panel;
        let s = b.section(page, tr("Leiste"));
        self.preview = Some(b.add(s, PanelPreview::new(look(&p, cx.backend))));

        let row = b.row(s, "panel.position");
        let group = b.add(row, RadioGroup::new(Axis::Vertical));
        let top = p.position == PanelPosition::Top;
        b.add(group, Radio::new(tr("Unten")).checked(!top));
        b.add(group, Radio::new(tr("Oben")).checked(top));
        b.app
            .with_widget::<RadioGroup, _>(group, |w, c| w.select(c, Some(usize::from(top))));
        self.position = Some(group);

        let row = b.row(s, "panel.height");
        let line = b.line(row);
        let slider = b.add(
            line,
            Slider::new(HEIGHT_MIN, HEIGHT_MAX, f64::from(p.height)).step(HEIGHT_STEP),
        );
        min_width(b.app, slider, 240.0);
        self.height = Some(slider);
        self.height_label = Some(b.add(line, Label::new(&px(p.height)).style(LabelStyle::Dim)));

        let s = b.section(page, tr("Uhr"));
        let row = b.row(s, "clock.24h");
        self.h24 = Some(b.add(row, Switch::new("").on(p.clock_24h)));
        let row = b.row(s, "clock.seconds");
        self.seconds = Some(b.add(row, Switch::new("").on(p.clock_seconds)));
        let row = b.row(s, "clock.date");
        self.date = Some(b.add(row, Switch::new("").on(p.clock_date)));
    }

    fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let src = Some(a.source);
        match &a.kind {
            ActionKind::Selected(Some(i)) if src == self.position => {
                let pos = if *i == 1 {
                    PanelPosition::Top
                } else {
                    PanelPosition::Bottom
                };
                cx.save::<DesktopSettings>(|d| d.panel.position = pos);
            }
            ActionKind::ValueChanged(v) if src == self.height => {
                let h = v.round().clamp(HEIGHT_MIN, HEIGHT_MAX) as u32;
                cx.save::<DesktopSettings>(|d| d.panel.height = h);
                if let Some(id) = self.height_label {
                    set_text(app, id, &px(h));
                }
            }
            ActionKind::Toggled(on) if src == self.h24 => {
                cx.save::<DesktopSettings>(|d| d.panel.clock_24h = *on);
            }
            ActionKind::Toggled(on) if src == self.seconds => {
                cx.save::<DesktopSettings>(|d| d.panel.clock_seconds = *on);
            }
            ActionKind::Toggled(on) if src == self.date => {
                cx.save::<DesktopSettings>(|d| d.panel.clock_date = *on);
            }
            _ => return false,
        }
        self.update_preview(app, cx);
        true
    }

    fn refresh(&mut self, _app: &mut App, _cx: &mut Ctx<'_>) {}

    fn ticks(&self) -> bool {
        true
    }

    fn tick(&mut self, app: &mut App, cx: &mut Ctx<'_>) {
        self.update_preview(app, cx);
    }
}
