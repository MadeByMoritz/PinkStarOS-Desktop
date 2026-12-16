// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Arrangement, mode, scale and role of the outputs. Changes take effect with
//! "Anwenden" and go back by themselves unless they are kept within
//! [`CONFIRM_SECONDS`], so a broken setup cannot lock anyone out.

use pinkstar_i18n::{tr, trn};
use pinkstar_kit::layout::{CrossAlign, Flex};
use pinkstar_kit::widgets::{Button, ButtonKind, ComboBox, Switch};
use pinkstar_kit::{Action, ActionKind, App, WidgetId};

use super::{set_choice, set_disabled, set_hidden, set_on, set_text, Ctx, Page};
use crate::model::display::{self, Output, SCALES};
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
    controls: Option<Controls>,
    confirm: Option<Confirm>,
    pending: Option<Pending>,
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
        self.show_draft(b.app);
    }

    fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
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

    fn refresh(&mut self, _app: &mut App, cx: &mut Ctx<'_>) {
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
