// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Colours of the chosen screen on the display page: profile and HDR.
//! They take effect at once, without the question of the other settings:
//! whatever happens, the picture stays visible.

use orbit_i18n::tr;
use orbit_ipc::OutputOp;
use orbit_kit::widgets::{ComboBox, Label, LabelStyle, Slider, Switch};
use orbit_kit::{Action, ActionKind, App, WidgetId};

use super::wifi_login::Pick;
use super::{set_disabled, set_on, set_text, Ctx};
use crate::backend::{Done, Job};
use crate::model::display::Output;
use crate::ui::form::Builder;

const WIDE: f32 = 280.0;
/// What the compositor calls the data of the screen itself.
const FROM_SCREEN: &str = "edid";

#[derive(Debug, Clone, Copy)]
pub struct ColourControls {
    profile: WidgetId,
    hdr: WidgetId,
    hint: WidgetId,
    white: WidgetId,
    label: WidgetId,
}

/// The choices and which one is in effect. A chosen file stands between the
/// fixed ones and the way to another file.
fn choices(profile: Option<&str>) -> (Vec<String>, usize) {
    let mut names = vec![
        tr("Keines (sRGB)").to_owned(),
        tr("Nach Angaben des Bildschirms").to_owned(),
    ];
    let mut chosen = usize::from(profile == Some(FROM_SCREEN));
    if let Some(path) = profile.filter(|p| *p != FROM_SCREEN) {
        let file = std::path::Path::new(path).file_name();
        names.push(file.map_or_else(|| path.to_owned(), |n| n.to_string_lossy().into_owned()));
        chosen = 2;
    }
    names.push(tr("ICC-Datei wählen …").to_owned());
    (names, chosen)
}

fn white_text(white: u32) -> String {
    format!("{white} cd/m²")
}

impl ColourControls {
    pub fn build(b: &mut Builder<'_>, page: WidgetId) -> Self {
        let s = b.section(page, tr("Farben"));
        let row = b.row(s, "display.profile");
        let profile = b.add(row, ComboBox::new::<&str>(&[]).width(WIDE));
        b.hint(
            row,
            tr("Mit einem Profil zeigt der Bildschirm Farben so, wie sie gemeint sind. Profile macht ein Messgerät, oder der Hersteller bietet sie an."),
        );
        let row = b.row(s, "display.hdr");
        let hdr = b.add(row, Switch::new(""));
        let hint = b.hint(row, "");
        let row = b.row(s, "display.white");
        let line = b.line(row);
        let white = b.add(line, Slider::new(80.0, 500.0, 203.0).step(1.0));
        super::min_width(b.app, white, 240.0);
        let label = b.add(line, Label::new("").style(LabelStyle::Dim));
        Self {
            profile,
            hdr,
            hint,
            white,
            label,
        }
    }

    pub fn show(&self, app: &mut App, o: &Output) {
        let (names, chosen) = choices(o.colours.profile.as_deref());
        app.with_widget::<ComboBox, _>(self.profile, |w, cx| {
            w.set_items(cx, &names, Some(chosen));
        });
        // HDR screens do all of it themselves.
        set_disabled(app, self.profile, o.colours.hdr);
        set_on(app, self.hdr, o.colours.hdr);
        set_disabled(app, self.hdr, !o.colours.hdr_capable);
        let hint = if o.colours.hdr_capable {
            tr("Zeigt HDR-Videos und Spiele mit vollem Kontrast. Farbfilter wirken dann nicht.")
        } else {
            tr("Dieser Bildschirm meldet kein HDR.")
        };
        set_text(app, self.hint, hint);
        app.with_widget::<Slider, _>(self.white, |w, cx| {
            w.set_value(cx, f64::from(o.colours.white));
        });
        set_text(app, self.label, &white_text(o.colours.white));
        set_disabled(app, self.white, !o.colours.hdr);
    }

    /// Handles an action; `true` when the screens have to be read again.
    pub fn action(&self, app: &mut App, cx: &mut Ctx<'_>, o: &Output, a: &Action) -> Option<bool> {
        let op = match &a.kind {
            ActionKind::Selected(Some(i)) if a.source == self.profile => {
                let (names, chosen) = choices(o.colours.profile.as_deref());
                match *i {
                    i if i == chosen => return Some(false),
                    0 => OutputOp::Profile(None),
                    1 => OutputOp::Profile(Some(FROM_SCREEN.into())),
                    i if i + 1 == names.len() => {
                        cx.out.jobs.push(Job::PickFile(Pick::Profile));
                        return Some(true);
                    }
                    _ => return Some(false),
                }
            }
            ActionKind::Toggled(on) if a.source == self.hdr => OutputOp::Hdr(*on),
            ActionKind::ValueChanged(v) if a.source == self.white => {
                let white = v.round().clamp(80.0, 500.0) as u32;
                set_text(app, self.label, &white_text(white));
                if white == o.colours.white {
                    return Some(false);
                }
                OutputOp::White(white)
            }
            _ => return None,
        };
        self.run(cx, o, op);
        Some(true)
    }

    fn run(&self, cx: &mut Ctx<'_>, o: &Output, op: OutputOp) {
        let result = cx.backend.output_op(&o.name, op);
        cx.fail(result);
    }

    /// A file was chosen.
    pub fn done(&self, cx: &mut Ctx<'_>, o: &Output, done: &Done) -> bool {
        let Done::Picked(Pick::Profile, result) = done else {
            return false;
        };
        match result {
            Ok(Some(path)) => {
                let path = path.to_string_lossy().into_owned();
                self.run(cx, o, OutputOp::Profile(Some(path)));
            }
            Ok(None) => {}
            Err(problem) => cx.note(problem.clone()),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chosen_file_has_its_own_entry() {
        assert_eq!(choices(None).1, 0);
        assert_eq!(choices(Some("edid")).1, 1);
        let (names, chosen) = choices(Some("/home/u/Schreibtisch.icc"));
        assert_eq!((names.len(), chosen), (4, 2));
        assert_eq!(names[2], "Schreibtisch.icc");
    }
}
