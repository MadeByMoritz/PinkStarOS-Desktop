// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Background, accent colour, font size and animations.

use std::path::{Path, PathBuf};

use orbit_i18n::{mark, tr};
use orbit_kit::geom::Size;
use orbit_kit::widgets::{Button, ComboBox, Switch, TextField};
use orbit_kit::{Action, ActionKind, App, WidgetId};
use orbit_settings::background::{group_of, Background, Fit, Mode};
use orbit_settings::{BackgroundSettings, DesktopSettings, Rgb, ThemeChoice};

use super::{set_choice, set_disabled, set_hidden, set_on, set_text, Ctx, Page};
use orbit_look::rgba;

use crate::backend::{Done, Job};
use crate::model::picture::{self, Problem};
use crate::ui::form::Builder;
use crate::ui::theme::{accent_index, font_scale_index, ACCENTS, FONT_SCALES};
use crate::ui::widgets::swatches::Swatches;
use crate::ui::widgets::thumbs::{Cell, ThumbGrid};
use crate::ui::widgets::titlebar::WindowPreview;

/// What fills the desktop; a picture covers both the fixed one and the
/// rotation, which the switch below tells apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Picture,
    Color,
    Gradient,
}

const KINDS: [(Kind, &str); 3] = [
    (Kind::Picture, mark("Bild")),
    (Kind::Color, mark("Einfarbig")),
    (Kind::Gradient, mark("Farbverlauf")),
];

fn kind_of(mode: Mode) -> Kind {
    match mode {
        Mode::Rotate | Mode::Image => Kind::Picture,
        Mode::Color => Kind::Color,
        Mode::Gradient => Kind::Gradient,
    }
}

const FITS: [(Fit, &str); 5] = [
    (Fit::Cover, mark("Füllen")),
    (Fit::Fit, mark("Einpassen")),
    (Fit::Stretch, mark("Strecken")),
    (Fit::Center, mark("Mittig")),
    (Fit::Tile, mark("Kacheln")),
];

/// Background colours: the greys of the desktop and a few dark tones that
/// keep white text and the pink star readable.
const COLORS: [Rgb; 12] = [
    Rgb::new(0x0B, 0x0B, 0x0F),
    Rgb::new(0x22, 0x22, 0x2A),
    Rgb::new(0x3A, 0x3A, 0x44),
    Rgb::new(0x6E, 0x6E, 0x7E),
    Rgb::new(0xC4, 0xC4, 0xD2),
    Rgb::new(0xF2, 0xF2, 0xF6),
    Rgb::new(0x7A, 0x15, 0x35),
    Rgb::new(0xC1, 0x3A, 0x5C),
    Rgb::new(0x1B, 0x24, 0x40),
    Rgb::new(0x13, 0x36, 0x3A),
    Rgb::new(0x1E, 0x33, 0x24),
    Rgb::new(0x3A, 0x2A, 0x1E),
];

/// Logical size of a picture cell; the previews are rendered at twice
/// that, so they stay sharp on 2x screens.
const CELL: Size = Size::new(120.0, 75.0);

/// The name of a motif as the grid shows it.
pub fn group_label(group: &str) -> String {
    let own = group.strip_prefix("pinkstaros-");
    let base = own.map_or(group, |g| g.strip_prefix("retro-").unwrap_or(g));
    let mut name = base.replace('-', " ");
    if own.is_some() {
        // Our own file names spell umlauts out.
        name = name
            .replace("ae", "ä")
            .replace("oe", "ö")
            .replace("ue", "ü");
    }
    let mut chars = name.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

#[derive(Default)]
pub struct Appearance {
    /// The picture shown per cell, in grid order.
    paths: Vec<PathBuf>,
    kind: Option<WidgetId>,
    rotate: Option<WidgetId>,
    neutral: Option<WidgetId>,
    grid: Option<WidgetId>,
    custom: Option<WidgetId>,
    custom_apply: Option<WidgetId>,
    custom_note: Option<WidgetId>,
    fit: Option<WidgetId>,
    color: Option<WidgetId>,
    color2: Option<WidgetId>,
    theme: Option<WidgetId>,
    accent: Option<WidgetId>,
    font: Option<WidgetId>,
    animations: Option<WidgetId>,
}

const THEMES: [(ThemeChoice, &str); 2] = [
    (ThemeChoice::Classic, mark("Klassisch")),
    (ThemeChoice::Oled, mark("OLED-Schwarz")),
];

fn color_index(c: Rgb) -> Option<usize> {
    COLORS.iter().position(|x| *x == c)
}

/// The cell that shows `image`: its motif, or the very path for a picture
/// of the user.
fn cell_of(paths: &[PathBuf], image: &str) -> Option<usize> {
    let image = Path::new(image);
    paths
        .iter()
        .position(|p| p == image)
        .or_else(|| {
            let group = group_of(image);
            paths.iter().position(|p| group_of(p) == group)
        })
        .filter(|_| !image.as_os_str().is_empty())
}

impl Appearance {
    fn aspect(cx: &Ctx<'_>) -> f64 {
        cx.backend
            .snap
            .outputs
            .first()
            .map(|o| o.logical_size())
            .filter(|&(w, h)| w > 0 && h > 0)
            .map_or(16.0 / 9.0, |(w, h)| f64::from(w) / f64::from(h))
    }

    /// Brings switch, kind and grid in line with what was saved.
    fn show(&self, app: &mut App, bg: &Background) {
        let kind = kind_of(bg.mode);
        if let Some(id) = self.kind {
            set_choice(app, id, KINDS.iter().position(|k| k.0 == kind));
        }
        if let Some(id) = self.rotate {
            set_on(app, id, bg.mode == Mode::Rotate);
            set_disabled(app, id, kind != Kind::Picture);
        }
        if let Some(id) = self.neutral {
            set_on(app, id, bg.neutral_on_display);
        }
        if let Some(id) = self.grid {
            let cell = (bg.mode == Mode::Image)
                .then(|| cell_of(&self.paths, &bg.image))
                .flatten();
            app.with_widget::<ThumbGrid, _>(id, |w, c| w.select(c, cell));
        }
    }

    fn note(&self, app: &mut App, text: &str) {
        if let Some(id) = self.custom_note {
            set_text(app, id, text);
            set_hidden(app, id, text.is_empty());
        }
    }

    /// Takes a typed or dropped picture as the background.
    fn use_custom(&mut self, app: &mut App, cx: &mut Ctx<'_>, input: &str) {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let path = match picture::path(input, home.as_deref()) {
            Ok(p) => p,
            Err(problem) => {
                let text = match problem {
                    Problem::Empty => tr("Pfad zu einem Bild eingeben."),
                    Problem::Relative => tr("Der Pfad muss mit / oder ~/ beginnen."),
                    Problem::Format => tr("Nur PNG- und JPEG-Bilder lassen sich verwenden."),
                };
                self.note(app, text);
                return;
            }
        };
        if !path.is_file() {
            self.note(app, tr("Diese Datei gibt es nicht."));
            return;
        }
        let image = path.to_string_lossy().into_owned();
        let saved = cx.save::<BackgroundSettings>(|s| {
            s.background.mode = Mode::Image;
            s.background.image = image;
        });
        if saved.is_some() {
            // The grid gains a cell for the picture.
            cx.out.rebuild = true;
        }
    }
}

impl Page for Appearance {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let bg = cx.load::<BackgroundSettings>().background;
        let catalog = cx.backend.backgrounds();
        let aspect = Self::aspect(cx);
        let groups: Vec<String> = catalog.groups().iter().map(|g| (*g).to_owned()).collect();
        let mut labels: Vec<String> = groups.iter().map(|g| group_label(g)).collect();
        self.paths = groups
            .iter()
            .filter_map(|g| catalog.variant(g, aspect).map(|i| i.path.clone()))
            .collect();
        // A picture of the user that is not one of the motifs leads the
        // grid, so it can be picked again after trying something else.
        let own = Path::new(&bg.image);
        let is_own = !bg.image.is_empty() && !catalog.has_group(&group_of(own)) && own.is_file();
        if is_own {
            self.paths.insert(0, own.to_path_buf());
            labels.insert(0, tr("Eigenes Bild").to_owned());
        }
        let kind = kind_of(bg.mode);

        let s = b.section(page, tr("Hintergrund"));
        let row = b.row(s, "bg.mode");
        let kinds: Vec<&str> = KINDS.iter().map(|k| tr(k.1)).collect();
        let kind_index = KINDS.iter().position(|k| k.0 == kind).unwrap_or(0);
        self.kind = Some(b.add(row, ComboBox::new(&kinds).selected(kind_index)));

        let row = b.row(s, "bg.rotate");
        let rotate = b.add(
            row,
            Switch::new(tr("Bei jeder Anmeldung wechseln")).on(bg.mode == Mode::Rotate),
        );
        set_disabled(b.app, rotate, kind != Kind::Picture);
        self.rotate = Some(rotate);
        b.hint(
            row,
            tr("Zeigt bei jeder Anmeldung ein anderes Motiv. Die Auswahl eines Bildes schaltet den Wechsel aus."),
        );

        let row = b.row(s, "bg.neutral");
        self.neutral = Some(b.add(
            row,
            Switch::new(tr("Neutrales Bild zeigen")).on(bg.neutral_on_display),
        ));
        b.hint(
            row,
            tr("Andere sehen dann nicht das eigene Hintergrundbild. Nach dem Trennen ist es wieder da."),
        );

        let row = b.row(s, "bg.images");
        if self.paths.is_empty() {
            b.hint(row, tr("Keine Hintergrundbilder gefunden."));
            self.grid = None;
        } else {
            let cells = labels
                .into_iter()
                .zip(&self.paths)
                .map(|(label, p)| Cell {
                    label,
                    icon: None,
                    picture: cx.pictures.get(p),
                })
                .collect();
            let current = (bg.mode == Mode::Image)
                .then(|| cell_of(&self.paths, &bg.image))
                .flatten();
            self.grid = Some(
                b.add(
                    row,
                    ThumbGrid::new(cells, CELL, true)
                        .selected(current)
                        .accept_drops(),
                ),
            );
            let missing = cx.pictures.missing(&self.paths);
            if !missing.is_empty() {
                cx.out.jobs.push(Job::Thumbnails(missing));
            }
        }

        let row = b.row(s, "bg.custom");
        let line = b.line(row);
        let field = b.add(
            line,
            TextField::new(if is_own { &bg.image } else { "" })
                .placeholder(tr("Pfad eingeben oder Bild auf das Raster ziehen"))
                .width(320.0),
        );
        self.custom = Some(field);
        self.custom_apply = Some(b.add(line, Button::new(tr("Übernehmen"))));
        let note = b.hint(row, "");
        set_hidden(b.app, note, true);
        self.custom_note = Some(note);

        let row = b.row(s, "bg.fit");
        let fits: Vec<&str> = FITS.iter().map(|f| tr(f.1)).collect();
        let fit_index = FITS.iter().position(|f| f.0 == bg.fit).unwrap_or(0);
        self.fit = Some(b.add(row, ComboBox::new(&fits).selected(fit_index)));

        let swatches = || COLORS.iter().map(|c| rgba(*c)).collect::<Vec<_>>();
        let row = b.row(s, "bg.color");
        self.color = Some(b.add(row, Swatches::new(swatches(), color_index(bg.color))));
        b.hint(
            row,
            tr("Füllt den Bildschirm ohne Bild und die Ränder eines eingepassten Bildes."),
        );
        let row = b.row(s, "bg.color2");
        self.color2 = Some(b.add(row, Swatches::new(swatches(), color_index(bg.color2))));
        b.hint(row, tr("Der Verlauf läuft von oben nach unten."));

        let look = cx.load::<DesktopSettings>().appearance;
        let s = b.section(page, tr("Darstellung"));
        let row = b.row(s, "look.theme");
        let themes = THEMES.map(|(_, name)| tr(name));
        let chosen = THEMES.iter().position(|(t, _)| *t == look.theme);
        self.theme = Some(b.add(row, ComboBox::new(&themes).selected(chosen.unwrap_or(0))));
        b.hint(
            row,
            tr("Schwarz spart auf OLED-Bildschirmen Strom. Andere Programme übernehmen es beim nächsten Start."),
        );
        let row = b.row(s, "look.accent");
        let accents = ACCENTS.iter().map(|(_, c)| rgba(*c)).collect();
        self.accent = Some(b.add(row, Swatches::new(accents, accent_index(look.accent))));
        b.hint(row, tr("Für Auswahl, Fokus und Schalter."));
        let row = b.row(s, "look.font_scale");
        let sizes: Vec<&str> = FONT_SCALES.iter().map(|f| tr(f.1)).collect();
        self.font = Some(b.add(
            row,
            ComboBox::new(&sizes).selected(font_scale_index(look.font_scale)),
        ));
        let row = b.row(s, "look.animations");
        self.animations = Some(b.add(row, Switch::new("").on(look.animations)));
        b.hint(
            row,
            tr("Menüs, Schalter und Fenster gleiten, statt zu springen."),
        );
        let row = b.row(s, "look.preview");
        b.add(
            row,
            WindowPreview::new(
                tr("Beispielfenster"),
                tr("Text in der gewählten Schriftgröße"),
                tr("Ausgewählter Eintrag"),
                tr("OK"),
                tr("Abbrechen"),
            ),
        );
    }

    fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let src = Some(a.source);
        match &a.kind {
            ActionKind::Selected(Some(i)) if src == self.kind => {
                let Some(&(kind, _)) = KINDS.get(*i) else {
                    return true;
                };
                let saved = cx.save::<BackgroundSettings>(|s| {
                    let bg = &mut s.background;
                    bg.mode = match kind {
                        // Back to pictures: the one chosen before, or the
                        // rotation when there is none.
                        Kind::Picture if bg.image.trim().is_empty() => Mode::Rotate,
                        Kind::Picture => Mode::Image,
                        Kind::Color => Mode::Color,
                        Kind::Gradient => Mode::Gradient,
                    };
                });
                if let Some(saved) = saved {
                    self.show(app, &saved.background);
                }
            }
            ActionKind::Selected(Some(i)) if src == self.theme => {
                if let Some(&(theme, _)) = THEMES.get(*i) {
                    cx.save_desktop(|d| d.appearance.theme = theme);
                }
            }
            ActionKind::Toggled(on) if src == self.neutral => {
                let on = *on;
                cx.save::<BackgroundSettings>(|s| s.background.neutral_on_display = on);
            }
            ActionKind::Toggled(on) if src == self.rotate => {
                let first = self.paths.first().cloned();
                let on = *on;
                let saved = cx.save::<BackgroundSettings>(|s| {
                    let bg = &mut s.background;
                    if on {
                        bg.mode = Mode::Rotate;
                    } else {
                        bg.mode = Mode::Image;
                        if bg.image.trim().is_empty() {
                            if let Some(p) = &first {
                                bg.image = p.to_string_lossy().into_owned();
                            }
                        }
                    }
                });
                if let Some(saved) = saved {
                    self.show(app, &saved.background);
                }
            }
            ActionKind::Selected(Some(i)) if src == self.grid => {
                let Some(path) = self.paths.get(*i) else {
                    return true;
                };
                let image = path.to_string_lossy().into_owned();
                let saved = cx.save::<BackgroundSettings>(|s| {
                    s.background.mode = Mode::Image;
                    s.background.image = image;
                });
                if let Some(saved) = saved {
                    self.show(app, &saved.background);
                }
            }
            ActionKind::Dropped(payload, _) if src == self.grid => {
                let input = payload.data.clone();
                self.use_custom(app, cx, &input);
            }
            ActionKind::Submitted(text) if src == self.custom => {
                let text = text.clone();
                self.use_custom(app, cx, &text);
            }
            ActionKind::TextChanged(_) if src == self.custom => self.note(app, ""),
            ActionKind::Clicked if src == self.custom_apply => {
                let text = self
                    .custom
                    .and_then(|id| app.widget::<TextField>(id))
                    .map(|f| f.text().to_owned())
                    .unwrap_or_default();
                self.use_custom(app, cx, &text);
            }
            ActionKind::Selected(Some(i)) if src == self.fit => {
                if let Some(&(fit, _)) = FITS.get(*i) {
                    cx.save::<BackgroundSettings>(|s| s.background.fit = fit);
                }
            }
            ActionKind::Selected(Some(i)) if src == self.color || src == self.color2 => {
                let Some(&c) = COLORS.get(*i) else {
                    return true;
                };
                let second = src == self.color2;
                cx.save::<BackgroundSettings>(|s| {
                    if second {
                        s.background.color2 = c;
                    } else {
                        s.background.color = c;
                    }
                });
            }
            ActionKind::Selected(Some(i)) if src == self.accent => {
                if let Some(&(_, c)) = ACCENTS.get(*i) {
                    cx.save_desktop(|d| d.appearance.accent = c);
                }
            }
            ActionKind::Selected(Some(i)) if src == self.font => {
                if let Some(&(f, _)) = FONT_SCALES.get(*i) {
                    cx.save_desktop(|d| d.appearance.font_scale = f);
                }
            }
            ActionKind::Toggled(on) if src == self.animations => {
                cx.save_desktop(|d| d.appearance.animations = *on);
            }
            _ => return false,
        }
        true
    }

    fn refresh(&mut self, _app: &mut App, _cx: &mut Ctx<'_>) {}

    fn done(&mut self, app: &mut App, cx: &mut Ctx<'_>, done: &Done) {
        let Done::Thumbnail(path, _) = done else {
            return;
        };
        let (Some(grid), Some(i)) = (self.grid, self.paths.iter().position(|p| p == path)) else {
            return;
        };
        let picture = cx.pictures.get(path);
        app.with_widget::<ThumbGrid, _>(grid, |w, c| w.set_picture(c, i, picture));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motifs_get_readable_names() {
        assert_eq!(group_label("pinkstaros-retro-lichtfaeden"), "Lichtfäden");
        assert_eq!(group_label("pinkstaros-retro-band"), "Band");
        assert_eq!(group_label("my-holiday"), "My holiday");
        assert_eq!(group_label(""), "");
    }

    #[test]
    fn cells_are_found_by_path_then_by_motif() {
        let paths = vec![
            PathBuf::from("/own/see.png"),
            PathBuf::from("/bg/pinkstaros-retro-band-16x9.jpg"),
        ];
        assert_eq!(cell_of(&paths, "/own/see.png"), Some(0));
        assert_eq!(
            cell_of(&paths, "/bg/pinkstaros-retro-band-16x10.jpg"),
            Some(1)
        );
        assert_eq!(cell_of(&paths, "/other/berg.png"), None);
        assert_eq!(cell_of(&paths, ""), None);
    }

    #[test]
    fn pictures_and_rotation_are_one_kind() {
        assert_eq!(kind_of(Mode::Rotate), Kind::Picture);
        assert_eq!(kind_of(Mode::Image), Kind::Picture);
        assert_eq!(kind_of(Mode::Gradient), Kind::Gradient);
    }

    #[test]
    fn colours_are_found_by_value() {
        assert_eq!(color_index(Rgb::new(0x0B, 0x0B, 0x0F)), Some(0));
        assert_eq!(color_index(Rgb::new(1, 2, 3)), None);
    }
}
