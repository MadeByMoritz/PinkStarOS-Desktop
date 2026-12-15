// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Arrangement and scale of the outputs. Changes take effect with
//! "Anwenden" and go back by themselves unless they are kept within
//! [`CONFIRM_SECONDS`], so a broken setup cannot lock anyone out.

use pinkstar_i18n::{tr, trn};
use pinkstar_kit::layout::{CrossAlign, Flex};
use pinkstar_kit::widgets::{Button, ButtonKind, ComboBox, Label};
use pinkstar_kit::{Action, ActionKind, App, WidgetId};

use super::{set_choice, set_disabled, set_hidden, set_text, Ctx, Page};
use crate::model::display::{self, Output, SCALES};
use crate::ui::form::Builder;
use crate::ui::widgets::arrangement::Arrangement;

pub const CONFIRM_SECONDS: u32 = 15;

pub fn countdown_text(seconds: u32) -> String {
    trn!(
        "Die neue Einstellung wird in {n} Sekunde zurückgenommen, wenn sie nicht behalten wird.",
        "Die neue Einstellung wird in {n} Sekunden zurückgenommen, wenn sie nicht behalten wird.",
        seconds
    )
}

fn output_title(o: &Output) -> String {
    format!("{} ({})", o.description, o.name)
}

/// The confirmation line after "Anwenden".
#[derive(Debug, Clone, Copy)]
struct Confirm {
    line: WidgetId,
    label: WidgetId,
    keep: WidgetId,
    revert: WidgetId,
}

#[derive(Default)]
pub struct Display {
    /// What is in effect.
    saved: Vec<Output>,
    /// What the page shows, with unapplied changes.
    draft: Vec<Output>,
    selected: usize,
    arrangement: Option<WidgetId>,
    title: Option<WidgetId>,
    scale: Option<WidgetId>,
    mode: Option<WidgetId>,
    refresh: Option<WidgetId>,
    apply: Option<WidgetId>,
    discard: Option<WidgetId>,
    confirm: Option<Confirm>,
    /// Seconds left and the outputs to go back to.
    pending: Option<(u32, Vec<Output>)>,
}

impl Display {
    fn show(&self, app: &mut App) {
        let Some(o) = self.draft.get(self.selected) else {
            return;
        };
        if let Some(id) = self.title {
            set_text(app, id, &output_title(o));
        }
        if let Some(id) = self.scale {
            set_choice(app, id, Some(display::scale_index(o.scale)));
        }
        if let Some(id) = self.mode {
            set_text(app, id, &o.resolution_label());
        }
        if let Some(id) = self.refresh {
            set_text(
                app,
                id,
                &o.refresh_label().unwrap_or_else(|| tr("Unbekannt").into()),
            );
        }
        let changed = self.draft != self.saved;
        let waiting = self.pending.is_some();
        if let Some(id) = self.apply {
            set_disabled(app, id, !changed || waiting);
        }
        if let Some(id) = self.discard {
            set_disabled(app, id, !changed || waiting);
        }
        if let Some(c) = self.confirm {
            set_hidden(app, c.line, !waiting);
            if let Some((left, _)) = &self.pending {
                set_text(app, c.label, &countdown_text(*left));
            }
        }
    }

    fn show_draft(&self, app: &mut App) {
        if let Some(id) = self.arrangement {
            let outputs = self.draft.clone();
            let selected = self.selected;
            app.with_widget::<Arrangement, _>(id, |w, cx| w.set_outputs(cx, outputs, selected));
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
            self.pending = Some((CONFIRM_SECONDS, before));
        }
        self.show(app);
    }

    fn revert(&mut self, app: &mut App, cx: &mut Ctx<'_>) {
        let Some((_, before)) = self.pending.take() else {
            return;
        };
        if self.write(cx, &before) {
            self.saved = before.clone();
            self.draft = before;
            cx.note(tr("Die vorige Einstellung der Bildschirme gilt wieder."));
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
        let pending = self.pending.take();
        *self = Display {
            saved: outputs.clone(),
            draft: outputs,
            pending,
            ..Display::default()
        };
        let s = b.section(page, tr("Anordnung"));
        if self.draft.is_empty() {
            b.hint(s, tr("Es ist kein Bildschirm gemeldet."));
            return;
        }
        let arrangement = b.add(s, Arrangement::new(self.draft.clone(), 0));
        b.mark("display.arrangement", arrangement);
        self.arrangement = Some(arrangement);
        if self.draft.len() > 1 {
            b.hint(
                s,
                tr("Bildschirme an ihre Stelle ziehen; ein Klick wählt einen Bildschirm zum Einstellen aus."),
            );
        }

        let s = b.section(page, tr("Bildschirm"));
        let (_, row) = b.row_with(s, tr("Name"));
        self.title = Some(b.add(row, Label::new("")));
        let row = b.row(s, "display.scale");
        let labels: Vec<String> = SCALES.iter().map(|s| display::scale_label(*s)).collect();
        self.scale = Some(b.add(row, ComboBox::new(&labels).width(160.0)));
        b.hint(
            row,
            tr("Größere Werte zeigen Text und Bedienelemente größer."),
        );
        let row = b.row(s, "display.mode");
        self.mode = Some(b.add(row, Label::new("")));
        let row = b.row(s, "display.refresh");
        self.refresh = Some(b.add(row, Label::new("")));
        b.hint(
            row,
            tr("Auflösung und Bildwiederholrate wählt der Desktop selbst: jeweils die beste, die der Bildschirm meldet."),
        );

        let line = b.line(page);
        self.apply = Some(b.add(line, Button::new(tr("Anwenden")).kind(ButtonKind::Default)));
        self.discard = Some(b.add(line, Button::new(tr("Verwerfen"))));
        // The question gets its own wrapping line above the buttons, the
        // sentence is wider than narrow windows.
        let column = b.add(page, Flex::column().spacing(8.0).cross(CrossAlign::Stretch));
        let label = b.text(column, "");
        let line = b.line(column);
        let keep = b.add(line, Button::new(tr("Behalten")).kind(ButtonKind::Default));
        let revert = b.add(line, Button::new(tr("Zurücknehmen")));
        self.confirm = Some(Confirm {
            line: column,
            label,
            keep,
            revert,
        });
        self.show(b.app);
    }

    fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let src = Some(a.source);
        let confirm = self.confirm;
        match &a.kind {
            ActionKind::Selected(Some(i)) if src == self.arrangement => {
                self.selected = *i;
                self.show(app);
            }
            ActionKind::ValueChanged(_) if src == self.arrangement => {
                if let Some(id) = self.arrangement {
                    if let Some(outputs) =
                        app.widget::<Arrangement>(id).map(|w| w.outputs().to_vec())
                    {
                        self.draft = outputs;
                    }
                }
                self.show(app);
            }
            ActionKind::Selected(Some(i)) if src == self.scale => {
                if let Some(&scale) = SCALES.get(*i) {
                    display::rescale(&mut self.draft, self.selected, scale);
                    self.show_draft(app);
                }
            }
            ActionKind::Clicked if src == self.apply => self.apply(app, cx),
            ActionKind::Clicked if src == self.discard => {
                self.draft = self.saved.clone();
                self.show_draft(app);
            }
            ActionKind::Clicked if src == confirm.map(|c| c.keep) => {
                self.pending = None;
                self.show(app);
            }
            ActionKind::Clicked if src == confirm.map(|c| c.revert) => self.revert(app, cx),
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
        self.pending.is_some()
    }

    fn tick(&mut self, app: &mut App, cx: &mut Ctx<'_>) {
        let Some((left, _)) = &mut self.pending else {
            return;
        };
        *left = left.saturating_sub(1);
        if *left == 0 {
            self.revert(app, cx);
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
}
