// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The accent colours and font sizes on offer.

use orbit_i18n::mark;
use orbit_settings::Rgb;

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

#[cfg(test)]
mod tests {
    use orbit_settings::DesktopSettings;

    use super::*;

    #[test]
    fn the_default_accent_is_offered_first() {
        let accent = DesktopSettings::default().appearance.accent;
        assert_eq!(accent_index(accent), Some(0));
    }

    #[test]
    fn font_scale_snaps_to_the_nearest_choice() {
        assert_eq!(font_scale_index(1.0), 1);
        assert_eq!(font_scale_index(1.2), 3);
        assert_eq!(font_scale_index(0.5), 0);
    }
}
