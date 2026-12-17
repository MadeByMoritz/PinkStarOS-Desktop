// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Which application opens web pages, mail, folders, text, pictures,
//! music and video, and which terminal the desktop starts.

use orbit_i18n::{mark, tr};
use orbit_kit::widgets::{ComboBox, Switch};
use orbit_kit::{Action, ActionKind, App, WidgetId};

use orbit_settings::{DesktopSettings, Drives, PlugAction};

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

/// The programs for one type of files.
struct TypeChoice {
    mime: String,
    combo: WidgetId,
    ids: Vec<String>,
}

#[derive(Default)]
pub struct DefaultApps {
    choices: Vec<Choice>,
    automount: Option<WidgetId>,
    media: Vec<(WidgetId, PlaceOf)>,
    /// The program whose types are shown, with all that can be chosen.
    program: Option<String>,
    programs: Option<(WidgetId, Vec<String>)>,
    types: Vec<TypeChoice>,
}

/// Endings shown of a type; some have a dozen.
const ENDINGS: usize = 3;

fn type_label(endings: &[String], mime: &str) -> String {
    if endings.is_empty() {
        return mime.to_owned();
    }
    let shown: Vec<String> = endings
        .iter()
        .take(ENDINGS)
        .map(|e| format!(".{e}"))
        .collect();
    shown.join(", ")
}

/// Where the action for a kind of media stands in the settings.
type PlaceOf = fn(&mut Drives) -> &mut PlugAction;

/// The kinds of media with their place in the settings.
const MEDIA: [(&str, PlaceOf); 4] = [
    ("drives.disk", |d| &mut d.disk),
    ("drives.card", |d| &mut d.card),
    ("drives.disc", |d| &mut d.disc),
    ("drives.phone", |d| &mut d.phone),
];

fn action_label(action: PlugAction) -> &'static str {
    match action {
        PlugAction::Ask => tr("Melden und fragen"),
        PlugAction::Open => tr("Dateien anzeigen"),
        PlugAction::Ignore => tr("Nichts tun"),
    }
}

impl DefaultApps {
    fn build_types(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        self.types.clear();
        self.programs = None;
        let section = b.section(page, tr("Dateitypen"));
        let row = b.row(section, "apps.types");
        let apps = cx.backend.apps();
        let programs = apps.with_file_types();
        if programs.is_empty() {
            b.hint(row, tr("Kein passendes Programm installiert."));
            return;
        }
        // None is chosen at first: some programs have a hundred types.
        let names: Vec<&str> = std::iter::once(tr("Programm wählen"))
            .chain(programs.iter().map(|a| a.name.as_str()))
            .collect();
        let ids: Vec<String> = programs.iter().map(|a| a.id.clone()).collect();
        let shown = self
            .program
            .as_ref()
            .and_then(|p| ids.iter().position(|i| i == p));
        let combo = ComboBox::new(&names)
            .width(240.0)
            .selected(shown.map_or(0, |i| i + 1));
        self.programs = Some((b.add(row, combo), ids));
        b.hint(
            row,
            tr("Zeigt die Dateitypen eines Programms. Für jeden lässt sich einzeln wählen, womit er geöffnet wird."),
        );
        let Some(program) = self.program.as_ref().filter(|_| shown.is_some()) else {
            return;
        };
        for t in apps.file_types(program) {
            let (_, row) = b.row_with(section, &type_label(&t.endings, &t.mime));
            let names: Vec<&str> = t.programs.iter().map(|p| p.1.as_str()).collect();
            let mut combo = ComboBox::new(&names).width(240.0);
            if !names.is_empty() {
                combo = combo.selected(0);
            }
            self.types.push(TypeChoice {
                mime: t.mime,
                combo: b.add(row, combo),
                ids: t.programs.into_iter().map(|p| p.0).collect(),
            });
        }
    }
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
        self.build_types(b, page, cx);
        let section = b.section(page, tr("Laufwerke"));
        let row = b.row(section, "drives.automount");
        let mut drives = cx.load::<DesktopSettings>().drives;
        self.automount = Some(b.add(row, Switch::new("").on(drives.automount)));
        b.hint(
            row,
            tr("USB-Sticks, Festplatten und Speicherkarten sind sofort da, USB-Laufwerke auch unter /usb1, /usb2 und so weiter."),
        );
        self.media.clear();
        if !drives.automount {
            return;
        }
        let names = PlugAction::ALL.map(action_label);
        for (key, of) in MEDIA {
            let row = b.row(section, key);
            let now = *of(&mut drives);
            let mut combo = ComboBox::new(&names).width(240.0);
            if let Some(i) = PlugAction::ALL.iter().position(|a| *a == now) {
                combo = combo.selected(i);
            }
            self.media.push((b.add(row, combo), of));
        }
    }

    fn action(&mut self, _app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        if let (ActionKind::Toggled(on), Some(id)) = (&a.kind, self.automount) {
            if a.source == id {
                cx.save::<DesktopSettings>(|d| d.drives.automount = *on);
                cx.out.rebuild = true;
                return true;
            }
        }
        let ActionKind::Selected(Some(i)) = a.kind else {
            return false;
        };
        if let Some((_, of)) = self.media.iter().find(|m| m.0 == a.source) {
            if let Some(action) = PlugAction::ALL.get(i) {
                cx.save::<DesktopSettings>(|d| *of(&mut d.drives) = *action);
            }
            return true;
        }
        if let Some((combo, ids)) = &self.programs {
            if *combo == a.source {
                self.program = i.checked_sub(1).and_then(|i| ids.get(i).cloned());
                cx.out.rebuild = true;
                return true;
            }
        }
        if let Some(t) = self.types.iter().find(|t| t.combo == a.source) {
            if let Some(id) = t.ids.get(i) {
                let result = cx.backend.set_type_app(&t.mime, id);
                cx.fail(result);
                // It may have changed a choice above as well.
                cx.out.rebuild = Kind::ALL
                    .iter()
                    .any(|k| k.primary() == Some(t.mime.as_str()));
            }
            return true;
        }
        let Some(choice) = self.choices.iter().find(|c| c.combo == a.source) else {
            return false;
        };
        if let Some(id) = choice.ids.get(i) {
            let result = cx.backend.set_default_app(choice.kind, id);
            cx.fail(result);
            cx.out.rebuild = self.program.is_some();
        }
        true
    }

    fn refresh(&mut self, _app: &mut App, _cx: &mut Ctx<'_>) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_type_is_named_by_its_endings() {
        let endings = ["jpg", "jpe", "jpeg", "jfif"].map(str::to_owned);
        assert_eq!(type_label(&endings, "image/jpeg"), ".jpg, .jpe, .jpeg");
        assert_eq!(
            type_label(&[], "application/x-thing"),
            "application/x-thing"
        );
    }

    #[test]
    fn every_kind_has_a_section() {
        for k in Kind::ALL {
            assert!(section_of(k) < SECTIONS.len());
        }
    }
}
