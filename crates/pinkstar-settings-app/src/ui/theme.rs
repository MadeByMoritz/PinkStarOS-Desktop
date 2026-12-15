// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The window theme from the appearance settings, so accent, font size and
//! animations show here the moment they are chosen.

use pinkstar_i18n::mark;
use pinkstar_kit::theme::{Rgba, Theme};
use pinkstar_settings::{DesktopSettings, Rgb};

/// The accent colours offered on the appearance page. Pink first: it is
/// the default and the colour of the PinkStar.
pub const ACCENTS: [(&str, Rgb); 10] = [
    (mark("Pink"), Rgb::new(0xFF, 0x3D, 0x81)),
    (mark("Himbeere"), Rgb::new(0xC1, 0x3A, 0x5C)),
    (mark("Rot"), Rgb::new(0xE5, 0x48, 0x4D)),
    (mark("Orange"), Rgb::new(0xF0, 0x8A, 0x24)),
    (mark("Gelb"), Rgb::new(0xE8, 0xB8, 0x20)),
    (mark("Grün"), Rgb::new(0x3D, 0xBE, 0x6E)),
    (mark("Türkis"), Rgb::new(0x1F, 0xB5, 0xB0)),
    (mark("Blau"), Rgb::new(0x3D, 0x8B, 0xFF)),
    (mark("Violett"), Rgb::new(0x9B, 0x5C, 0xFF)),
    (mark("Graphit"), Rgb::new(0x8A, 0x8A, 0x9A)),
];

/// Font sizes offered, as factor and label.
pub const FONT_SCALES: [(f64, &str); 4] = [
    (0.9, mark("Klein (90 %)")),
    (1.0, mark("Normal (100 %)")),
    (1.1, mark("Groß (110 %)")),
    (1.25, mark("Sehr groß (125 %)")),
];

/// Index of the offered size closest to `scale`.
pub fn font_scale_index(scale: f64) -> usize {
    FONT_SCALES
        .iter()
        .enumerate()
        .min_by(|a, b| (a.1 .0 - scale).abs().total_cmp(&(b.1 .0 - scale).abs()))
        .map_or(1, |(i, _)| i)
}

/// Index of `accent` in [`ACCENTS`], if it is one of them.
pub fn accent_index(accent: Rgb) -> Option<usize> {
    ACCENTS.iter().position(|(_, c)| *c == accent)
}

pub fn rgba(c: Rgb) -> Rgba {
    Rgba::rgb(c.r, c.g, c.b)
}

/// The kit theme with the user's accent, font size and animation choice.
pub fn theme_for(settings: &DesktopSettings) -> Theme {
    let mut t = Theme::default();
    let look = &settings.appearance;
    let accent = rgba(look.accent);
    let black = Rgba::rgb(0, 0, 0);
    let p = &mut t.palette;
    p.pink = accent;
    p.pink_light = accent.mix(p.white, 0.65);
    p.pink_dark = accent.mix(black, 0.25);
    p.wine = accent.mix(black, 0.55);
    p.focus = accent;
    let f = look.font_scale.clamp(0.5, 3.0) as f32;
    for font in [
        &mut t.fonts.ui,
        &mut t.fonts.ui_bold,
        &mut t.fonts.small,
        &mut t.fonts.heading,
        &mut t.fonts.mono,
    ] {
        font.size = (font.size * f * 2.0).round() / 2.0;
    }
    t.animation.enabled = look.animations;
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_settings_keep_the_kit_theme() {
        let t = theme_for(&DesktopSettings::default());
        let d = Theme::default();
        assert_eq!(t.palette.pink, d.palette.pink);
        assert_eq!(t.fonts.ui, d.fonts.ui);
        assert_eq!(
            accent_index(DesktopSettings::default().appearance.accent),
            Some(0)
        );
    }

    #[test]
    fn accent_and_font_size_change_the_theme() {
        let mut s = DesktopSettings::default();
        s.appearance.accent = ACCENTS[7].1;
        s.appearance.font_scale = 1.25;
        s.appearance.animations = false;
        let t = theme_for(&s);
        assert_eq!(t.palette.pink, Rgba::rgb(0x3D, 0x8B, 0xFF));
        assert_eq!(t.palette.focus, t.palette.pink);
        assert!(t.fonts.ui.size > Theme::default().fonts.ui.size);
        assert!(!t.animation.enabled);
    }

    #[test]
    fn font_scale_snaps_to_the_nearest_choice() {
        assert_eq!(font_scale_index(1.0), 1);
        assert_eq!(font_scale_index(1.2), 3);
        assert_eq!(font_scale_index(0.5), 0);
    }
}
