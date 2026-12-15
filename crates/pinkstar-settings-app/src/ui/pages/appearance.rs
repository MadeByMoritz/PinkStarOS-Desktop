// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Background, accent colour, font size and animations.

use std::path::PathBuf;
use std::rc::Rc;

use pinkstar_kit::geom::Size;
use pinkstar_kit::widgets::{ComboBox, Switch};
use pinkstar_kit::{Action, ActionKind, App, WidgetId};
use pinkstar_settings::background::{group_of, Catalog, Fit, Mode};
use pinkstar_settings::{BackgroundSettings, DesktopSettings, Rgb};

use super::{set_choice, Ctx, Page};
use crate::backend::{Done, Job};
use crate::ui::form::Builder;
use crate::ui::theme::{accent_index, font_scale_index, rgba, ACCENTS, FONT_SCALES};
use crate::ui::widgets::swatches::Swatches;
use crate::ui::widgets::thumbs::{Cell, ThumbGrid};

const MODES: [(Mode, &str); 4] = [
    (Mode::Rotate, "Wechselnde Bilder"),
    (Mode::Image, "Ein Bild"),
    (Mode::Color, "Einfarbig"),
    (Mode::Gradient, "Farbverlauf"),
];

const FITS: [(Fit, &str); 5] = [
    (Fit::Cover, "Füllen"),
    (Fit::Fit, "Einpassen"),
    (Fit::Stretch, "Strecken"),
    (Fit::Center, "Mittig"),
    (Fit::Tile, "Kacheln"),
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
    catalog: Option<Rc<Catalog>>,
    /// The picture shown per cell, in grid order.
    paths: Vec<PathBuf>,
    mode: Option<WidgetId>,
    grid: Option<WidgetId>,
    fit: Option<WidgetId>,
    color: Option<WidgetId>,
    color2: Option<WidgetId>,
    accent: Option<WidgetId>,
    font: Option<WidgetId>,
    animations: Option<WidgetId>,
}

fn color_index(c: Rgb) -> Option<usize> {
    COLORS.iter().position(|x| *x == c)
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

    fn show_mode(&self, app: &mut App, mode: Mode) {
        if let Some(id) = self.mode {
            set_choice(app, id, MODES.iter().position(|m| m.0 == mode));
        }
    }
}

impl Page for Appearance {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let bg = cx.load::<BackgroundSettings>().background;
        let catalog = cx.backend.backgrounds();
        let aspect = Self::aspect(cx);
        let groups: Vec<String> = catalog.groups().iter().map(|g| (*g).to_owned()).collect();
        self.paths = groups
            .iter()
            .filter_map(|g| catalog.variant(g, aspect).map(|i| i.path.clone()))
            .collect();
        let current = (bg.mode == Mode::Image)
            .then(|| group_of(std::path::Path::new(&bg.image)))
            .and_then(|g| groups.iter().position(|x| *x == g));

        let s = b.section(page, "Hintergrund");
        let row = b.row(s, "bg.mode");
        let modes: Vec<&str> = MODES.iter().map(|m| m.1).collect();
        let mode_index = MODES.iter().position(|m| m.0 == bg.mode).unwrap_or(0);
        self.mode = Some(b.add(row, ComboBox::new(&modes).selected(mode_index)));

        let row = b.row(s, "bg.images");
        if self.paths.is_empty() {
            b.hint(row, "Keine Hintergrundbilder gefunden.");
        } else {
            let cells = groups
                .iter()
                .zip(&self.paths)
                .map(|(g, p)| Cell {
                    label: group_label(g),
                    icon: None,
                    picture: cx.pictures.get(p),
                })
                .collect();
            self.grid = Some(b.add(row, ThumbGrid::new(cells, CELL, true).selected(current)));
            let missing = cx.pictures.missing(&self.paths);
            if !missing.is_empty() {
                cx.out.jobs.push(Job::Thumbnails(missing));
            }
        }
        b.hint(
            row,
            "Wechselnde Bilder zeigen bei jeder Anmeldung ein anderes PinkStarOS-Motiv.",
        );

        let row = b.row(s, "bg.fit");
        let fits: Vec<&str> = FITS.iter().map(|f| f.1).collect();
        let fit_index = FITS.iter().position(|f| f.0 == bg.fit).unwrap_or(0);
        self.fit = Some(b.add(row, ComboBox::new(&fits).selected(fit_index)));

        let swatches = || COLORS.iter().map(|c| rgba(*c)).collect::<Vec<_>>();
        let row = b.row(s, "bg.color");
        self.color = Some(b.add(row, Swatches::new(swatches(), color_index(bg.color))));
        let row = b.row(s, "bg.color2");
        self.color2 = Some(b.add(row, Swatches::new(swatches(), color_index(bg.color2))));
        b.hint(row, "Der Verlauf läuft von oben nach unten.");

        let look = cx.load::<DesktopSettings>().appearance;
        let s = b.section(page, "Darstellung");
        let row = b.row(s, "look.accent");
        let accents = ACCENTS.iter().map(|(_, c)| rgba(*c)).collect();
        self.accent = Some(b.add(row, Swatches::new(accents, accent_index(look.accent))));
        b.hint(row, "Für Auswahl, Fokus und Schalter.");
        let row = b.row(s, "look.font_scale");
        let sizes: Vec<&str> = FONT_SCALES.iter().map(|f| f.1).collect();
        self.font = Some(b.add(
            row,
            ComboBox::new(&sizes).selected(font_scale_index(look.font_scale)),
        ));
        let row = b.row(s, "look.animations");
        self.animations = Some(b.add(row, Switch::new("").on(look.animations)));
        b.hint(
            row,
            "Menüs, Schalter und Fenster gleiten statt zu springen.",
        );
        self.catalog = Some(catalog);
    }

    fn action(&mut self, app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        let src = Some(a.source);
        match &a.kind {
            ActionKind::Selected(Some(i)) if src == self.mode => {
                let Some(&(mode, _)) = MODES.get(*i) else {
                    return true;
                };
                let first = self.paths.first().cloned();
                let saved = cx.save::<BackgroundSettings>(|s| {
                    let bg = &mut s.background;
                    bg.mode = mode;
                    if mode == Mode::Image && bg.image.trim().is_empty() {
                        if let Some(p) = &first {
                            bg.image = p.to_string_lossy().into_owned();
                        }
                    }
                });
                if let (Some(saved), Some(grid)) = (saved, self.grid) {
                    let g = group_of(std::path::Path::new(&saved.background.image));
                    let index = (saved.background.mode == Mode::Image)
                        .then(|| self.paths.iter().position(|p| group_of(p) == g))
                        .flatten();
                    app.with_widget::<ThumbGrid, _>(grid, |w, c| w.select(c, index));
                }
            }
            ActionKind::Selected(Some(i)) if src == self.grid => {
                let Some(path) = self.paths.get(*i) else {
                    return true;
                };
                let image = path.to_string_lossy().into_owned();
                cx.save::<BackgroundSettings>(|s| {
                    s.background.mode = Mode::Image;
                    s.background.image = image;
                });
                self.show_mode(app, Mode::Image);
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
                let saved = cx.save::<BackgroundSettings>(|s| {
                    let bg = &mut s.background;
                    if second {
                        bg.color2 = c;
                        bg.mode = Mode::Gradient;
                    } else {
                        bg.color = c;
                        if !matches!(bg.mode, Mode::Color | Mode::Gradient) {
                            bg.mode = Mode::Color;
                        }
                    }
                });
                if let Some(saved) = saved {
                    self.show_mode(app, saved.background.mode);
                    if let Some(grid) = self.grid {
                        app.with_widget::<ThumbGrid, _>(grid, |w, c| w.select(c, None));
                    }
                }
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
    fn colours_are_found_by_value() {
        assert_eq!(color_index(Rgb::new(0x0B, 0x0B, 0x0F)), Some(0));
        assert_eq!(color_index(Rgb::new(1, 2, 3)), None);
    }
}
