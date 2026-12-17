// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Arrangement, mode, scale and role of the outputs. Changes take effect with
//! "Anwenden" and go back by themselves unless they are kept within
//! [`CONFIRM_SECONDS`], so a broken setup cannot lock anyone out.

use orbit_i18n::{mark, tr, trn};
use orbit_kit::layout::{CrossAlign, Flex};
use orbit_kit::widgets::{Button, ButtonKind, ComboBox, Label, LabelStyle, Slider, Switch};
use orbit_kit::{Action, ActionKind, App, WidgetId};
use orbit_settings::night::{self, Night, NightMode, TEMPERATURES};
use orbit_settings::DesktopSettings;

use super::colour::ColourControls;
use super::{min_width, set_choice, set_disabled, set_hidden, set_on, set_text, Ctx, Page};
use crate::backend::Done;
use crate::model::display::{self, Output, ROTATIONS, SCALES};
use crate::ui::form::Builder;
use crate::ui::widgets::arrangement::Arrangement;

pub const CONFIRM_SECONDS: u32 = 15;
/// Seconds after which the screens are compared with what was wished.
const CHECK_AFTER: u32 = 3;

const WIDE: f32 = 300.0;
const NARROW: f32 = 160.0;

pub fn countdown_text(seconds: u32) -> String {
    trn!(
        "Die neue Einstellung wird in {n} Sekunde zurückgenommen, wenn sie nicht behalten wird.",
        "Die neue Einstellung wird in {n} Sekunden zurückgenommen, wenn sie nicht behalten wird.",
        seconds
    )
}

fn output_title(o: &Output) -> String {
    if o.description.contains(&o.name) {
        o.description.clone()
    } else {
        format!("{} ({})", o.description, o.name)
    }
}

fn size_label((width, height): (i32, i32)) -> String {
    format!("{width} × {height}")
}

/// The confirmation line after "Anwenden".
#[derive(Debug, Clone, Copy)]
struct Confirm {
    line: WidgetId,
    label: WidgetId,
    keep: WidgetId,
    revert: WidgetId,
}

/// The controls for the chosen output.
#[derive(Debug, Clone, Copy)]
struct Controls {
    arrangement: WidgetId,
    /// Which output is being set up.
    choice: WidgetId,
    enabled: WidgetId,
    mirror: WidgetId,
    scale: WidgetId,
    mode: WidgetId,
    refresh: WidgetId,
    rotation: WidgetId,
    auto_rotate: WidgetId,
    primary: WidgetId,
    /// The line with "Anwenden"; the question takes its place.
    buttons: WidgetId,
    apply: WidgetId,
    discard: WidgetId,
}

/// A change on probation.
#[derive(Debug, Clone)]
struct Pending {
    seconds: u32,
    /// The outputs to go back to.
    before: Vec<Output>,
}

#[derive(Default)]
pub struct Display {
    /// What is in effect.
    saved: Vec<Output>,
    /// What the page shows, with unapplied changes.
    draft: Vec<Output>,
    selected: usize,
    automatic: bool,
    controls: Option<Controls>,
    confirm: Option<Confirm>,
    pending: Option<Pending>,
    colours: Option<ColourControls>,
    night: Option<NightControls>,
}

/// The controls for warmer colours in the evening.
#[derive(Debug, Clone, Copy)]
struct NightControls {
    mode: WidgetId,
    from: WidgetId,
    until: WidgetId,
    warmth: WidgetId,
}

const NIGHT_MODES: [(NightMode, &str); 3] = [
    (NightMode::Off, mark("Aus")),
    (NightMode::Schedule, mark("Nach Uhrzeit")),
    (NightMode::Always, mark("Immer")),
];

/// Times are offered in steps of so many minutes.
/// The time at a place among them.
pub(super) fn time_at(index: usize) -> String {
    night::time_text(index as u32 * TIME_STEP)
}

const TIME_STEP: u32 = 30;

/// The times of a day on offer.
pub(super) fn times() -> Vec<String> {
    (0..24 * 60 / TIME_STEP)
        .map(|i| night::time_text(i * TIME_STEP))
        .collect()
}

/// The place of an `HH:MM` among them.
pub(super) fn time_index(text: &str) -> usize {
    (night::minutes(text).unwrap_or(0) / TIME_STEP) as usize
}

impl NightControls {
    fn build(b: &mut Builder<'_>, page: WidgetId, night: &Night) -> Self {
        let s = b.section(page, tr("Nachtmodus"));
        let row = b.row(s, "night.mode");
        let names = NIGHT_MODES.map(|(_, n)| tr(n));
        let chosen = NIGHT_MODES.iter().position(|(m, _)| *m == night.mode);
        let combo = ComboBox::new(&names).selected(chosen.unwrap_or(0));
        let mode = b.add(row, combo.width(NARROW));
        b.hint(
            row,
            tr("Wärmere Farben am Abend schonen die Augen. Bildschirmfotos und übertragene Bilder bleiben unverändert."),
        );
        let row = b.row(s, "night.times");
        let line = b.line(row);
        let times = times();
        b.add(line, Label::new(tr("von")));
        let from = ComboBox::new(&times).selected(time_index(&night.from));
        let from = b.add(line, from.width(96.0));
        b.add(line, Label::new(tr("bis")));
        let until = ComboBox::new(&times).selected(time_index(&night.until));
        let until = b.add(line, until.width(96.0));
        let row = b.row(s, "night.warmth");
        let line = b.line(row);
        b.add(line, Label::new(tr("Wenig")).style(LabelStyle::Dim));
        let (low, high) = (*TEMPERATURES.start(), *TEMPERATURES.end());
        let value = f64::from(high + low - night.temperature);
        let slider = Slider::new(f64::from(low), f64::from(high), value).step(100.0);
        let warmth = b.add(line, slider);
        min_width(b.app, warmth, 240.0);
        b.add(line, Label::new(tr("Viel")).style(LabelStyle::Dim));
        let me = Self {
            mode,
            from,
            until,
            warmth,
        };
        me.show(b.app, night);
        me
    }

    fn show(&self, app: &mut App, night: &Night) {
        let scheduled = night.mode == NightMode::Schedule;
        set_disabled(app, self.from, !scheduled);
        set_disabled(app, self.until, !scheduled);
        set_disabled(app, self.warmth, night.mode == NightMode::Off);
    }

    /// Whether the action was for one of these.
    fn action(&self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let src = a.source;
        match &a.kind {
            ActionKind::Selected(Some(i)) if src == self.mode => {
                if let Some((mode, _)) = NIGHT_MODES.get(*i) {
                    cx.save::<DesktopSettings>(|s| s.night.mode = *mode);
                }
            }
            ActionKind::Selected(Some(i)) if src == self.from => {
                cx.save::<DesktopSettings>(|s| s.night.from = time_at(*i));
            }
            ActionKind::Selected(Some(i)) if src == self.until => {
                cx.save::<DesktopSettings>(|s| s.night.until = time_at(*i));
            }
            ActionKind::ValueChanged(v) if src == self.warmth => {
                let (low, high) = (*TEMPERATURES.start(), *TEMPERATURES.end());
                let kelvin = high + low - (v.round() as u32).clamp(low, high);
                cx.save::<DesktopSettings>(|s| s.night.temperature = kelvin);
            }
            _ => return false,
        }
        let night = cx.load::<DesktopSettings>().night;
        self.show(app, &night);
        true
    }
}

/// Whether the screens are as `wished`; ones that came or went since do not
/// count.
fn in_effect(actual: &[Output], wished: &[Output]) -> bool {
    wished.iter().all(|w| {
        actual
            .iter()
            .find(|a| a.name == w.name)
            .is_none_or(|a| a.fulfils(w))
    })
}

fn set_items(app: &mut App, id: WidgetId, items: &[String], selected: Option<usize>) {
    app.with_widget::<ComboBox, _>(id, |w, cx| {
        if w.items() != items || w.selection() != selected {
            w.set_items(cx, items, selected);
        }
    });
}

impl Display {
    /// Takes over what the screens now do with colours; everything else of
    /// the draft stays.
    fn read_colours(&mut self, app: &mut App, cx: &mut Ctx<'_>) {
        cx.backend.refresh_outputs();
        for now in &cx.backend.snap.outputs {
            let both = self.saved.iter_mut().chain(&mut self.draft);
            for o in both.filter(|o| o.name == now.name) {
                o.colours = now.colours.clone();
            }
        }
        self.show(app);
    }

    /// Indices of the outputs the arrangement shows.
    fn desktop(&self) -> Vec<usize> {
        (0..self.draft.len())
            .filter(|&i| self.draft[i].on_desktop())
            .collect()
    }

    fn show(&self, app: &mut App) {
        let (Some(o), Some(c)) = (self.draft.get(self.selected), self.controls) else {
            return;
        };
        if let Some(colours) = self.colours {
            colours.show(app, o);
        }
        let waiting = self.pending.is_some();
        set_choice(app, c.choice, Some(self.selected));
        set_on(app, c.enabled, o.enabled);
        set_disabled(
            app,
            c.enabled,
            waiting || (o.enabled && !display::can_switch_off(&self.draft, self.selected)),
        );
        let sources = display::mirror_sources(&self.draft, self.selected);
        let mut labels = vec![tr("Eigenes Bild").to_owned()];
        labels.extend(sources.iter().map(|s| {
            let title = self.draft.iter().find(|o| &o.name == s).map(output_title);
            tr!("Wie {bildschirm}", bildschirm = title.unwrap_or_default())
        }));
        let chosen = match &o.mirror {
            None => Some(0),
            Some(m) => sources.iter().position(|s| s == m).map(|i| i + 1),
        };
        set_items(app, c.mirror, &labels, chosen);
        set_disabled(app, c.mirror, waiting || !o.enabled || labels.len() < 2);
        set_choice(app, c.scale, Some(display::scale_index(o.scale)));
        set_disabled(app, c.scale, waiting || !o.on_desktop());
        let sizes = o.sizes();
        let labels: Vec<String> = sizes.iter().map(|s| size_label(*s)).collect();
        let chosen = sizes.iter().position(|s| *s == (o.width, o.height));
        set_items(app, c.mode, &labels, chosen);
        set_disabled(app, c.mode, waiting || !o.enabled || sizes.len() < 2);
        let rates = o.rates();
        let labels: Vec<String> = rates
            .iter()
            .map(|r| match r {
                1.. => display::rate_label(*r),
                _ => tr("Unbekannt").to_owned(),
            })
            .collect();
        let chosen = rates.iter().position(|r| *r == o.refresh_mhz);
        set_items(app, c.refresh, &labels, chosen);
        set_disabled(app, c.refresh, waiting || !o.enabled || rates.len() < 2);
        let turn = ROTATIONS.iter().position(|(d, _)| *d == o.rotation);
        set_choice(app, c.rotation, turn);
        let internal = orbit_settings::internal_panel(&o.name);
        set_on(app, c.auto_rotate, internal && self.automatic);
        set_disabled(
            app,
            c.auto_rotate,
            !internal || !o.enabled || o.mirror.is_some() || waiting || self.draft != self.saved,
        );
        set_disabled(
            app,
            c.rotation,
            waiting || !o.enabled || (internal && self.automatic),
        );
        set_on(app, c.primary, o.primary);
        // Somebody has to be it: another screen takes it away from this one.
        set_disabled(app, c.primary, waiting || o.primary || !o.on_desktop());
        let changed = self.draft != self.saved;
        set_disabled(app, c.arrangement, waiting);
        set_hidden(app, c.buttons, waiting);
        set_disabled(app, c.apply, !changed || waiting);
        set_disabled(app, c.discard, !changed || waiting);
        if let Some(c) = self.confirm {
            set_hidden(app, c.line, !waiting);
            if let Some(p) = &self.pending {
                set_text(app, c.label, &countdown_text(p.seconds));
            }
        }
    }

    fn show_draft(&self, app: &mut App) {
        if let Some(c) = self.controls {
            let desktop = self.desktop();
            let outputs = desktop.iter().map(|&i| self.draft[i].clone()).collect();
            let selected = desktop.iter().position(|&i| i == self.selected);
            app.with_widget::<Arrangement, _>(c.arrangement, |w, cx| {
                w.set_outputs(cx, outputs, selected)
            });
        }
        self.show(app);
    }

    fn write(&mut self, cx: &mut Ctx<'_>, outputs: &[Output]) -> bool {
        match cx.backend.save_outputs(outputs) {
            Ok(()) => true,
            Err(e) => {
                cx.note(tr!("Nicht gespeichert: {fehler}", fehler = e));
                false
            }
        }
    }

    fn apply(&mut self, app: &mut App, cx: &mut Ctx<'_>) {
        let draft = self.draft.clone();
        if self.write(cx, &draft) {
            let before = std::mem::replace(&mut self.saved, draft);
            self.pending = Some(Pending {
                seconds: CONFIRM_SECONDS,
                before,
            });
        }
        self.show(app);
        if let (Some(c), true) = (self.confirm, self.pending.is_some()) {
            // Scrolls the question into view as well.
            app.set_focus(Some(c.revert));
        }
    }

    fn revert(&mut self, app: &mut App, cx: &mut Ctx<'_>, note: &str) {
        let Some(Pending { before, .. }) = self.pending.take() else {
            return;
        };
        if self.write(cx, &before) {
            self.saved = before.clone();
            self.draft = before;
            cx.note(note);
        }
        self.show_draft(app);
    }
}

impl Page for Display {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        if self.pending.is_none() {
            cx.backend.refresh_outputs();
        }
        let outputs = cx.backend.snap.outputs.clone();
        let chosen = self.draft.get(self.selected).map(|o| o.name.clone());
        let selected = chosen
            .and_then(|name| outputs.iter().position(|o| o.name == name))
            .unwrap_or(0);
        *self = Display {
            saved: outputs.clone(),
            draft: outputs,
            selected,
            automatic: cx.load::<DesktopSettings>().display.auto_rotate,
            pending: self.pending.take(),
            ..Display::default()
        };
        let s = b.section(page, tr("Anordnung"));
        if self.draft.is_empty() {
            b.hint(s, tr("Es ist kein Bildschirm gemeldet."));
            return;
        }
        let several = self.draft.len() > 1;
        let arrangement = b.add(s, Arrangement::new(Vec::new(), None));
        b.mark("display.arrangement", arrangement);
        if several {
            b.hint(
                s,
                tr("Bildschirme an ihre Stelle ziehen; ein Klick wählt einen Bildschirm zum Einstellen aus."),
            );
        }

        let s = b.section(page, tr("Bildschirm"));
        let (_, row) = b.row_with(s, tr("Name"));
        let titles: Vec<String> = self.draft.iter().map(output_title).collect();
        let choice = b.add(row, ComboBox::new(&titles).width(WIDE));
        let row = b.row(s, "display.enabled");
        let enabled = b.add(row, Switch::new(""));
        let row = b.row(s, "display.mirror");
        let mirror = b.add(row, ComboBox::new::<&str>(&[]).width(WIDE));
        let row = b.row(s, "display.mode");
        let mode = b.add(row, ComboBox::new::<&str>(&[]).width(NARROW));
        let row = b.row(s, "display.refresh");
        let refresh = b.add(row, ComboBox::new::<&str>(&[]).width(NARROW));
        let row = b.row(s, "display.scale");
        let labels: Vec<String> = SCALES.iter().map(|s| display::scale_label(*s)).collect();
        let scale = b.add(row, ComboBox::new(&labels).width(NARROW));
        b.hint(
            row,
            tr("Größere Werte zeigen Text und Bedienelemente größer."),
        );

        let row = b.row(s, "display.rotation");
        let names = ROTATIONS.map(|(_, n)| tr(n));
        let rotation = b.add(row, ComboBox::new(&names).width(WIDE));
        let row = b.row(s, "display.auto_rotate");
        let auto_rotate = b.add(row, Switch::new(""));
        b.hint(row, tr("Benötigt einen Lagesensor und iio-sensor-proxy. Ausschalten hält die aktuelle Ausrichtung fest."));
        let row = b.row(s, "display.primary");
        let primary = b.add(row, Switch::new(""));
        b.hint(row, tr("Auf dem Hauptbildschirm liegt die Leiste."));

        let line = b.line(page);
        let apply = b.add(line, Button::new(tr("Anwenden")).kind(ButtonKind::Default));
        let discard = b.add(line, Button::new(tr("Verwerfen")));
        self.controls = Some(Controls {
            arrangement,
            choice,
            enabled,
            mirror,
            scale,
            mode,
            refresh,
            rotation,
            auto_rotate,
            primary,
            buttons: line,
            apply,
            discard,
        });
        // The question takes the place of the buttons. "Behalten" does not
        // come first: a double click on "Anwenden" must not confirm what
        // nobody has seen yet.
        let column = b.add(page, Flex::column().spacing(8.0).cross(CrossAlign::Stretch));
        let label = b.text(column, "");
        let line = b.line(column);
        let revert = b.add(line, Button::new(tr("Zurücknehmen")));
        let keep = b.add(line, Button::new(tr("Behalten")).kind(ButtonKind::Default));
        self.confirm = Some(Confirm {
            line: column,
            label,
            keep,
            revert,
        });
        self.colours = Some(ColourControls::build(b, page));
        let night = cx.load::<DesktopSettings>().night;
        self.night = Some(NightControls::build(b, page, &night));
        self.show_draft(b.app);
    }

    fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        if self.night.is_some_and(|n| n.action(app, cx, a)) {
            return true;
        }
        if let (Some(colours), Some(o)) = (self.colours, self.draft.get(self.selected).cloned()) {
            if let Some(changed) = colours.action(app, cx, &o, a) {
                if changed {
                    self.read_colours(app, cx);
                }
                return true;
            }
        }
        let Some(c) = self.controls else {
            return false;
        };
        let src = a.source;
        let confirm = self.confirm;
        match &a.kind {
            ActionKind::Selected(Some(i)) if src == c.arrangement => {
                if let Some(&i) = self.desktop().get(*i) {
                    self.selected = i;
                }
                self.show(app);
            }
            ActionKind::ValueChanged(_) if src == c.arrangement => {
                let moved = app
                    .widget::<Arrangement>(c.arrangement)
                    .map(|w| w.outputs().to_vec())
                    .unwrap_or_default();
                for m in moved {
                    if let Some(o) = self.draft.iter_mut().find(|o| o.name == m.name) {
                        (o.x, o.y) = (m.x, m.y);
                    }
                }
                self.show(app);
            }
            ActionKind::Selected(Some(i)) if src == c.choice => {
                self.selected = *i;
                self.show_draft(app);
            }
            ActionKind::Toggled(on) if src == c.enabled => {
                display::set_enabled(&mut self.draft, self.selected, *on);
                self.show_draft(app);
            }
            ActionKind::Selected(Some(i)) if src == c.mirror => {
                let sources = display::mirror_sources(&self.draft, self.selected);
                let source = i.checked_sub(1).and_then(|i| sources.get(i).cloned());
                display::set_mirror(&mut self.draft, self.selected, source);
                self.show_draft(app);
            }
            ActionKind::Selected(Some(i)) if src == c.mode => {
                let size = self
                    .draft
                    .get(self.selected)
                    .and_then(|o| o.sizes().get(*i).copied());
                if let Some(size) = size {
                    display::resize(&mut self.draft, self.selected, size);
                    self.show_draft(app);
                }
            }
            ActionKind::Selected(Some(i)) if src == c.refresh => {
                if let Some(o) = self.draft.get_mut(self.selected) {
                    if let Some(&rate) = o.rates().get(*i) {
                        o.refresh_mhz = rate;
                    }
                }
                self.show_draft(app);
            }
            ActionKind::Selected(Some(i)) if src == c.scale => {
                if let Some(&scale) = SCALES.get(*i) {
                    display::rescale(&mut self.draft, self.selected, scale);
                    self.show_draft(app);
                }
            }
            ActionKind::Selected(Some(i)) if src == c.rotation => {
                if let Some((degrees, _)) = ROTATIONS.get(*i) {
                    display::rotate(&mut self.draft, self.selected, *degrees);
                    self.show_draft(app);
                }
            }
            ActionKind::Toggled(on) if src == c.auto_rotate => {
                cx.save::<DesktopSettings>(|s| s.display.auto_rotate = *on);
                self.automatic = cx.load::<DesktopSettings>().display.auto_rotate;
                self.show(app);
            }
            ActionKind::Toggled(true) if src == c.primary => {
                display::set_primary(&mut self.draft, self.selected);
                self.show_draft(app);
            }
            ActionKind::Clicked if src == c.apply => self.apply(app, cx),
            ActionKind::Clicked if src == c.discard => {
                self.draft = self.saved.clone();
                self.show_draft(app);
            }
            ActionKind::Clicked if Some(src) == confirm.map(|c| c.keep) => {
                self.pending = None;
                self.show(app);
            }
            ActionKind::Clicked if Some(src) == confirm.map(|c| c.revert) => {
                self.revert(
                    app,
                    cx,
                    tr("Die vorige Einstellung der Bildschirme gilt wieder."),
                );
            }
            _ => return false,
        }
        true
    }

    fn done(&mut self, app: &mut App, cx: &mut Ctx<'_>, done: &Done) {
        if let (Some(colours), Some(o)) = (self.colours, self.draft.get(self.selected).cloned()) {
            if colours.done(cx, &o, done) {
                self.read_colours(app, cx);
            }
        }
    }

    fn refresh(&mut self, app: &mut App, cx: &mut Ctx<'_>) {
        let automatic = cx.load::<DesktopSettings>().display.auto_rotate;
        if automatic != self.automatic {
            self.automatic = automatic;
            self.show(app);
        }
        // Outputs that come and go rebuild the page, unless the user is in
        // the middle of a change.
        if self.pending.is_none()
            && self.draft == self.saved
            && cx.backend.snap.outputs != self.saved
        {
            cx.out.rebuild = true;
        }
    }

    fn ticks(&self) -> bool {
        true
    }

    fn tick(&mut self, app: &mut App, cx: &mut Ctx<'_>) {
        let Some(p) = &mut self.pending else {
            // Screens are plugged in and out while the page is open.
            cx.backend.refresh_outputs();
            self.refresh(app, cx);
            return;
        };
        p.seconds = p.seconds.saturating_sub(1);
        if p.seconds == 0 {
            self.revert(
                app,
                cx,
                tr("Die vorige Einstellung der Bildschirme gilt wieder."),
            );
        } else if p.seconds + CHECK_AFTER == CONFIRM_SECONDS {
            // By now the desktop has read the file. If the screens are not as
            // wished, one of them did not take its new mode.
            cx.backend.refresh_outputs();
            if in_effect(&cx.backend.snap.outputs, &self.saved) {
                self.show(app);
            } else {
                self.revert(
                    app,
                    cx,
                    tr("Ein Bildschirm hat die Einstellung nicht angenommen; die vorige gilt wieder."),
                );
            }
        } else {
            self.show(app);
        }
    }

    fn leave(&mut self, _cx: &mut Ctx<'_>) {
        // Whoever can switch pages can see the screen: the change stays.
        self.pending = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_countdown_counts_in_words() {
        assert!(countdown_text(15).contains("15 Sekunden"));
        assert!(countdown_text(1).contains("1 Sekunde "));
        assert!(!countdown_text(1).contains("{n}"));
    }

    #[test]
    fn outputs_are_named_with_their_connector() {
        let o = &crate::backend::demo::outputs()[0];
        assert_eq!(output_title(o), "Eingebauter Bildschirm (eDP-1)");
    }

    #[test]
    fn a_connector_is_not_named_twice() {
        let mut o = crate::backend::demo::outputs()[1].clone();
        assert_eq!(output_title(&o), "Studio 27 (HDMI-A-1)");
        o.description = crate::backend::describe_connector(&o.name);
        assert_eq!(output_title(&o), "HDMI-Bildschirm (HDMI-A-1)");
    }

    #[test]
    fn refused_modes_are_noticed() {
        let before = crate::backend::demo::outputs();
        let mut wished = before.clone();
        display::resize(&mut wished, 1, (1920, 1080));
        assert!(in_effect(&wished, &wished));
        assert!(!in_effect(&before, &wished));
        // Unplugged in the meantime: nothing to complain about.
        assert!(in_effect(&before[..1], &wished));
    }
}
