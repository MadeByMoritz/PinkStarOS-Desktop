// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The part of the account page about fingerprints.

use orbit_auth::finger::{Reader, Step, FINGERS};
use orbit_i18n::tr;
use orbit_kit::widgets::{Button, ComboBox, ProgressBar};
use orbit_kit::{Action, ActionKind, App, WidgetId};

use super::{set_disabled, set_hidden, set_text, Ctx};
use crate::backend::finger::{trouble, Answer, Order};
use crate::backend::Job;
use crate::ui::form::Builder;

#[derive(Default)]
pub struct Fingers {
    reader: Option<Reader>,
    learning: bool,
    /// Which finger the choice stands on.
    at: usize,
    finger: Option<WidgetId>,
    learn: Option<WidgetId>,
    remove: Option<WidgetId>,
    progress: Option<WidgetId>,
    hint: Option<WidgetId>,
}

fn name(finger: &str) -> &'static str {
    match finger {
        "right-index-finger" => tr("Rechter Zeigefinger"),
        "left-index-finger" => tr("Linker Zeigefinger"),
        "right-thumb" => tr("Rechter Daumen"),
        "left-thumb" => tr("Linker Daumen"),
        "right-middle-finger" => tr("Rechter Mittelfinger"),
        "left-middle-finger" => tr("Linker Mittelfinger"),
        "right-ring-finger" => tr("Rechter Ringfinger"),
        "left-ring-finger" => tr("Linker Ringfinger"),
        "right-little-finger" => tr("Rechter kleiner Finger"),
        _ => tr("Linker kleiner Finger"),
    }
}

fn hint(reader: Option<&Reader>) -> &'static str {
    match reader {
        None => "",
        Some(Reader::NoService) => {
            tr("Dafür fehlen die Pakete fprintd und libpam-fprintd.")
        }
        Some(Reader::NoDevice) => tr("Kein Fingerabdrucksensor gefunden."),
        Some(Reader::Ready(_)) => tr("Ein erfasster Finger entsperrt den Bildschirm. Bei der Anmeldung und für Änderungen am System bleibt es beim Passwort."),
    }
}

impl Fingers {
    pub fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let s = b.section(page, tr("Fingerabdruck"));
        let row = b.row(s, "user.finger");
        self.finger = Some(b.add(row, ComboBox::new(&self.names()).width(260.0)));
        let line = b.line(row);
        self.learn = Some(b.add(line, Button::new(tr("Erfassen"))));
        self.remove = Some(b.add(line, Button::new(tr("Löschen"))));
        let progress = b.add(row, ProgressBar::new(Some(0.0)));
        b.app.update_props(progress, |p| {
            p.min.w = 260.0;
            p.max.w = 260.0;
            p.hidden = true;
        });
        self.progress = Some(progress);
        self.hint = Some(b.hint(row, ""));
        cx.out.jobs.push(Job::Finger(Order::Load));
        self.show(b.app);
    }

    fn known(&self, finger: &str) -> bool {
        matches!(&self.reader, Some(Reader::Ready(known)) if known.iter().any(|k| k == finger))
    }

    fn names(&self) -> Vec<String> {
        let label = |f: &&str| {
            if self.known(f) {
                orbit_i18n::tr!("{finger} (erfasst)", finger = name(f))
            } else {
                name(f).to_owned()
            }
        };
        FINGERS.iter().map(label).collect()
    }

    fn show(&self, app: &mut App) {
        let ready = matches!(self.reader, Some(Reader::Ready(_)));
        let known = FINGERS.get(self.at).is_some_and(|f| self.known(f));
        if let Some(id) = self.finger {
            let names = self.names();
            app.with_widget::<ComboBox, _>(id, |w, c| w.set_items(c, &names, Some(self.at)));
            set_disabled(app, id, !ready || self.learning);
        }
        if let Some(id) = self.learn {
            let label = if self.learning {
                tr("Abbrechen")
            } else {
                tr("Erfassen")
            };
            app.with_widget::<Button, _>(id, |w, c| w.set_label(c, label));
            set_disabled(app, id, !ready || (known && !self.learning));
        }
        if let Some(id) = self.remove {
            set_disabled(app, id, !known || self.learning);
        }
        if let Some(id) = self.progress {
            set_hidden(app, id, !self.learning);
        }
        if let Some(id) = self.hint {
            let text = if self.learning {
                tr("Den Finger mehrmals auf den Sensor legen, jedes Mal ein wenig anders.")
            } else {
                hint(self.reader.as_ref())
            };
            set_text(app, id, text);
        }
    }

    /// Whether the action was for this part.
    pub fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let src = Some(a.source);
        let finger = FINGERS.get(self.at).map(|f| (*f).to_owned());
        let order = match (&a.kind, finger) {
            (ActionKind::Selected(Some(i)), _) if src == self.finger => {
                self.at = *i;
                self.show(app);
                return true;
            }
            (ActionKind::Clicked, _) if src == self.learn && self.learning => Order::Cancel,
            (ActionKind::Clicked, Some(finger)) if src == self.learn => {
                self.learning = true;
                self.advance(app, 0.0);
                self.show(app);
                Order::Learn(finger)
            }
            (ActionKind::Clicked, Some(finger)) if src == self.remove => Order::Remove(finger),
            _ => return false,
        };
        cx.out.jobs.push(Job::Finger(order));
        true
    }

    fn advance(&self, app: &mut App, part: f64) {
        if let Some(id) = self.progress {
            app.with_widget::<ProgressBar, _>(id, |w, c| w.set_value(c, Some(part)));
        }
    }

    pub fn done(&mut self, app: &mut App, cx: &mut Ctx<'_>, answer: &Answer) {
        match answer {
            Answer::Step(Step::Good { done, of }) => {
                self.advance(app, (f64::from(*done) / f64::from((*of).max(1))).min(1.0));
                if let Some(id) = self.hint {
                    set_text(app, id, tr("Gut. Den Finger abheben und wieder auflegen."));
                }
            }
            Answer::Step(Step::Again(t)) => {
                if let Some(id) = self.hint {
                    set_text(app, id, trouble(*t));
                }
            }
            Answer::State(result, reader) => {
                if let Err(e) = result {
                    cx.note(e.clone());
                }
                self.learning = false;
                self.reader = Some(reader.clone());
                self.show(app);
            }
        }
    }

    /// Nobody watches any more.
    pub fn leave(&mut self, cx: &mut Ctx<'_>) {
        if self.learning {
            cx.out.jobs.push(Job::Finger(Order::Cancel));
        }
    }
}
