// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Which application opens web pages, mail, folders, text, pictures,
//! music and video, and which terminal the desktop starts.

use pinkstar_i18n::{mark, tr};
use pinkstar_kit::widgets::{ComboBox, Switch};
use pinkstar_kit::{Action, ActionKind, App, WidgetId};

use pinkstar_settings::DesktopSettings;

use super::{Ctx, Page};
use crate::model::defaults::Kind;
use crate::ui::form::Builder;

/// The section a kind belongs to.
fn section_of(kind: Kind) -> usize {
    match kind {
        Kind::Browser | Kind::Mail => 0,
        Kind::Files | Kind::Editor | Kind::Terminal => 1,
        Kind::Images | Kind::Music | Kind::Video => 2,
    }
}

const SECTIONS: [&str; 3] = [mark("Internet"), mark("Arbeiten"), mark("Medien")];

struct Choice {
    kind: Kind,
    combo: WidgetId,
    ids: Vec<String>,
}

#[derive(Default)]
pub struct DefaultApps {
    choices: Vec<Choice>,
    automount: Option<WidgetId>,
}

impl Page for DefaultApps {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        self.choices.clear();
        let sections: Vec<WidgetId> = SECTIONS.iter().map(|t| b.section(page, tr(t))).collect();
        let apps = cx.backend.apps();
        for (si, &section) in sections.iter().enumerate() {
            for kind in Kind::ALL.into_iter().filter(|k| section_of(*k) == si) {
                let row = b.row(section, kind.key());
                let candidates = apps.candidates(kind);
                if candidates.is_empty() {
                    b.hint(row, tr("Kein passendes Programm installiert."));
                    continue;
                }
                let names: Vec<&str> = candidates.iter().map(|a| a.name.as_str()).collect();
                let ids: Vec<String> = candidates.iter().map(|a| a.id.clone()).collect();
                let current = apps
                    .current(kind)
                    .and_then(|c| ids.iter().position(|i| i == c));
                let mut combo = ComboBox::new(&names).width(240.0);
                if let Some(i) = current {
                    combo = combo.selected(i);
                }
                let combo = b.add(row, combo);
                self.choices.push(Choice { kind, combo, ids });
            }
        }
        let section = b.section(page, tr("Laufwerke"));
        let row = b.row(section, "drives.automount");
        let on = cx.load::<DesktopSettings>().drives.automount;
        self.automount = Some(b.add(row, Switch::new("").on(on)));
        b.hint(
            row,
            tr("USB-Sticks, Festplatten und Speicherkarten sind sofort da, USB-Laufwerke auch unter /usb1, /usb2 und so weiter."),
        );
    }

    fn action(&mut self, _app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        if let (ActionKind::Toggled(on), Some(id)) = (&a.kind, self.automount) {
            if a.source == id {
                cx.save::<DesktopSettings>(|d| d.drives.automount = *on);
                return true;
            }
        }
        let ActionKind::Selected(Some(i)) = a.kind else {
            return false;
        };
        let Some(choice) = self.choices.iter().find(|c| c.combo == a.source) else {
            return false;
        };
        if let Some(id) = choice.ids.get(i) {
            let result = cx.backend.set_default_app(choice.kind, id);
            cx.fail(result);
        }
        true
    }

    fn refresh(&mut self, _app: &mut App, _cx: &mut Ctx<'_>) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_has_a_section() {
        for k in Kind::ALL {
            assert!(section_of(k) < SECTIONS.len());
        }
    }
}
