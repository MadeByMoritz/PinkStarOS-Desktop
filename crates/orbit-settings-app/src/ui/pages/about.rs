// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The system, the machine it runs on and the licences.

use orbit_i18n::tr;
use orbit_kit::layout::{CrossAlign, Flex};
use orbit_kit::widgets::{Button, Image, Label, LabelStyle, TextArea, TextField};
use orbit_kit::{Action, ActionKind, App, WidgetId};

use super::{set_hidden, Ctx, Page};
use crate::backend::about::About as Facts;
use crate::backend::{Done, Job};
use crate::model::format;
use crate::ui::form::Builder;

/// The licence of PinkStarOS itself.
const LICENSE: &str = include_str!("../../../../../LICENSE");
/// Where the licences of the libraries are kept.
const THIRD_PARTY: &str = concat!(
    env!("CARGO_PKG_REPOSITORY"),
    "/blob/main/THIRD-PARTY-LICENSES"
);

#[derive(Default)]
pub struct About {
    copy: Option<WidgetId>,
    show_license: Option<WidgetId>,
    license: Option<WidgetId>,
    copy_link: Option<WidgetId>,
    name: Option<WidgetId>,
    save_name: Option<WidgetId>,
}

/// Zero stands for a value that could not be read.
fn known(value: u64, text: String) -> String {
    if value == 0 {
        tr("Unbekannt").into()
    } else {
        text
    }
}

fn or_unknown(text: &str) -> String {
    if text.trim().is_empty() {
        tr("Unbekannt").into()
    } else {
        text.to_owned()
    }
}

/// The rows of the page as label and value, also what "Kopieren" copies.
pub fn facts(a: &Facts) -> Vec<(&'static str, String)> {
    let cpu = if a.cores > 0 && !a.cpu.is_empty() {
        tr!("{name} ({n} Kerne)", name = a.cpu, n = a.cores)
    } else {
        or_unknown(&a.cpu)
    };
    let disk = tr!(
        "{frei} frei von {gesamt}",
        frei = format::bytes(a.disk_free),
        gesamt = format::bytes(a.disk_total)
    );
    vec![
        (tr("System"), or_unknown(&a.system)),
        (tr("Orbit DE-Version"), or_unknown(&a.desktop)),
        (tr("Kernel"), or_unknown(&a.kernel)),
        (tr("Gerätename"), or_unknown(&a.device)),
        (tr("Prozessor"), cpu),
        (
            tr("Arbeitsspeicher"),
            known(a.memory, format::bytes(a.memory)),
        ),
        (tr("Grafik"), or_unknown(&a.graphics)),
        (tr("Speicherplatz"), known(a.disk_total, disk)),
    ]
}

/// The facts as plain text, one per line, for bug reports.
pub fn report(a: &Facts) -> String {
    facts(a)
        .into_iter()
        .map(|(label, value)| format!("{label}: {value}\n"))
        .collect()
}

impl Page for About {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let a = cx.backend.snap.about.clone();
        let rows = facts(&a);
        let s = b.section(page, "PinkStarOS");
        let head = b.add(s, Flex::row().spacing(16.0).cross(CrossAlign::Center));
        b.add(head, Image::icon("pinkstaros-logo", 64.0));
        let names = b.add(head, Flex::column().spacing(4.0));
        b.add(names, Label::new("PinkStarOS").style(LabelStyle::Heading));
        b.add(
            names,
            Label::new(&tr!("Orbit DE {version}", version = a.desktop)).style(LabelStyle::Dim),
        );

        for (i, (label, value)) in rows.iter().enumerate() {
            if i == 3 {
                // System above, the machine below.
                break;
            }
            let (row, content) = b.row_with(s, label);
            if i == 0 {
                b.mark("about.system", row);
            } else if i == 1 {
                b.mark("about.orbit", row);
            }
            b.text(content, value);
        }

        let s = b.section(page, tr("Gerät"));
        let row = b.row(s, "about.name");
        let line = b.line(row);
        self.name = Some(b.add(line, TextField::new(&a.device).width(240.0)));
        self.save_name = Some(b.add(line, Button::new(tr("Umbenennen"))));
        b.hint(
            row,
            tr("So heißt das Gerät im Netzwerk und für Bluetooth. Laufende Programme kennen den neuen Namen erst nach dem Neustart."),
        );
        for (i, (label, value)) in rows.iter().enumerate().skip(4) {
            let (row, content) = b.row_with(s, label);
            if i == 4 {
                b.mark("about.hardware", row);
            }
            b.text(content, value);
        }
        let line = b.line(page);
        self.copy = Some(b.add(line, Button::new(tr("Angaben kopieren"))));

        let s = b.section(page, tr("Lizenzen"));
        let row = b.row(s, "about.license");
        b.text(
            row,
            tr("PinkStarOS steht unter der Moritz Open License (MOL) 1.0."),
        );
        self.show_license = Some(b.add(row, Button::new(tr("Lizenztext anzeigen"))));
        let text = b.add(row, TextArea::new(LICENSE).read_only(true).rows(12));
        set_hidden(b.app, text, true);
        self.license = Some(text);

        let (_, row) = b.row_with(s, tr("Bibliotheken"));
        b.text(
            row,
            tr("Die Lizenzen der verwendeten Bibliotheken stehen in der Datei THIRD-PARTY-LICENSES:"),
        );
        b.hint(row, THIRD_PARTY);
        self.copy_link = Some(b.add(row, Button::new(tr("Adresse kopieren"))));
    }

    fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let src = Some(a.source);
        let rename = matches!(a.kind, ActionKind::Submitted(_)) && src == self.name;
        if a.kind != ActionKind::Clicked && !rename {
            return false;
        }
        if rename || src == self.save_name {
            let name = self
                .name
                .and_then(|id| app.widget::<TextField>(id))
                .map(|f| f.text().trim().to_owned())
                .unwrap_or_default();
            if name != cx.backend.snap.about.device {
                cx.out.jobs.push(Job::Hostname(name));
            }
            return true;
        }
        if src == self.copy {
            app.copy(report(&cx.backend.snap.about));
            cx.note(tr("Die Angaben liegen in der Zwischenablage."));
        } else if src == self.copy_link {
            app.copy(THIRD_PARTY.to_owned());
            cx.note(tr("Die Adresse liegt in der Zwischenablage."));
        } else if src == self.show_license {
            if let Some(id) = self.license {
                let hidden = app.props(id).is_some_and(|p| p.hidden);
                set_hidden(app, id, !hidden);
                if let Some(button) = self.show_license {
                    let label = if hidden {
                        tr("Lizenztext ausblenden")
                    } else {
                        tr("Lizenztext anzeigen")
                    };
                    app.with_widget::<Button, _>(button, |w, wcx| w.set_label(wcx, label));
                }
            }
        } else {
            return false;
        }
        true
    }

    fn done(&mut self, _app: &mut App, cx: &mut Ctx<'_>, done: &Done) {
        match done {
            Done::Hostname(Ok(name)) => {
                cx.backend.snap.about.device = name.clone();
                cx.note(tr!("Das Gerät heißt jetzt {name}.", name = name));
            }
            Done::Hostname(Err(e)) => cx.note(e.clone()),
            _ => {}
        }
    }

    fn refresh(&mut self, _app: &mut App, _cx: &mut Ctx<'_>) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::demo;

    #[test]
    fn the_report_lists_every_fact_once() {
        let a = demo::snapshot().about;
        let text = report(&a);
        assert_eq!(text.lines().count(), facts(&a).len());
        assert!(text.contains(&format!("Orbit DE-Version: {}", a.desktop)));
        assert!(text.contains("Prozessor: Beispiel-Prozessor (8 Kerne)"));
        assert!(text.contains("Grafik: Beispiel-Grafik"));
        assert!(text.ends_with('\n'));
    }

    #[test]
    fn missing_facts_read_as_unknown() {
        let text = report(&Facts::default());
        assert!(text.contains("Arbeitsspeicher: Unbekannt"));
        assert!(text.contains("Grafik: Unbekannt"));
        assert!(text.contains("Prozessor: Unbekannt"));
    }
}
