// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `[accessibility]` of `desktop.toml`: help with seeing, typing and
//! pointing.

use orbit_i18n::mark;
use serde::{Deserialize, Serialize};

/// How the colours of the screens are changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ColourFilter {
    #[default]
    None,
    Grey,
    /// Light and dark change places.
    Inverted,
    /// Red is hard to see.
    Protanopia,
    /// Green is hard to see.
    Deuteranopia,
    /// Blue is hard to see.
    Tritanopia,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Access {
    /// Magnification of the screen, 1.0 for none.
    pub zoom: f64,
    pub colour_filter: ColourFilter,
    /// White on black with clear outlines.
    pub high_contrast: bool,
    /// The screen lights up when a program rings the bell or sends a
    /// notification.
    pub flash: bool,
    /// Shift, Ctrl, Alt and Super count for the next key after being
    /// tapped.
    pub sticky_keys: bool,
    /// Keys have to be held this long to count, 0 for at once.
    pub slow_keys_ms: u32,
    /// The same key does not count again within this time.
    pub bounce_keys_ms: u32,
    /// The number pad moves the pointer.
    pub mouse_keys: bool,
    /// A keyboard on the screen.
    pub screen_keyboard: bool,
    /// Reads aloud what is on the screen.
    pub screen_reader: bool,
}

impl Default for Access {
    fn default() -> Self {
        Self {
            zoom: 1.0,
            colour_filter: ColourFilter::None,
            high_contrast: false,
            flash: false,
            sticky_keys: false,
            slow_keys_ms: 0,
            bounce_keys_ms: 0,
            mouse_keys: false,
            screen_keyboard: false,
            screen_reader: false,
        }
    }
}

/// Bounds of the magnification.
pub const ZOOM: std::ops::RangeInclusive<f64> = 1.0..=12.0;

impl Access {
    pub(crate) fn validate(&mut self, notes: &mut Vec<String>) {
        crate::sections::clamp_f64(&mut self.zoom, ZOOM, 1.0, "[accessibility] zoom", notes);
        for (value, name) in [
            (&mut self.slow_keys_ms, "[accessibility] slow_keys_ms"),
            (&mut self.bounce_keys_ms, "[accessibility] bounce_keys_ms"),
        ] {
            crate::sections::clamp_u32(value, 0..=2000, name, notes);
        }
    }
}

impl ColourFilter {
    /// Rows of the matrix that makes the red, green and blue to show from
    /// those of the picture. For the three kinds of colour blindness it
    /// moves what is lost into the colours that are seen (Daltonize).
    pub fn matrix(self) -> Option<[[f64; 3]; 3]> {
        Some(match self {
            Self::None | Self::Inverted => return None,
            Self::Grey => [[0.2126, 0.7152, 0.0722]; 3],
            Self::Protanopia => [
                [1.0, 0.0, 0.0],
                [0.3395, 0.6605, 0.0],
                [0.5299, -0.5299, 1.0],
            ],
            Self::Deuteranopia => [
                [1.0, 0.0, 0.0],
                [-0.2625, 1.2625, 0.0],
                [-0.2625, 0.2625, 1.0],
            ],
            Self::Tritanopia => [[1.0, -0.2, 0.2], [0.0, 0.8, 0.2], [0.0, 0.0, 1.0]],
        })
    }
}

pub(crate) const ACCESS_DOCS: &[(&str, &str)] = &[
    ("zoom", mark("Vergrößerung des Bildschirms um den Zeiger herum, 1.0 bis 12.0.")),
    (
        "colour_filter",
        mark("Farben: \"none\", \"grey\", \"inverted\", \"protanopia\", \"deuteranopia\",\n\"tritanopia\"."),
    ),
    ("high_contrast", mark("Weiß auf Schwarz mit klaren Rändern.")),
    ("flash", mark("Der Bildschirm leuchtet bei Signaltönen und Meldungen auf.")),
    (
        "sticky_keys",
        mark("Umschalt, Strg, Alt und Super gelten nach dem Antippen für die nächste Taste."),
    ),
    (
        "slow_keys_ms",
        mark("So lange muss eine Taste gehalten werden, damit sie zählt, 0 = sofort."),
    ),
    (
        "bounce_keys_ms",
        mark("Dieselbe Taste zählt innerhalb dieser Zeit nicht noch einmal."),
    ),
    ("mouse_keys", mark("Der Ziffernblock bewegt den Zeiger.")),
    ("screen_keyboard", mark("Tastatur auf dem Bildschirm.")),
    ("screen_reader", mark("Bildschirm vorlesen (braucht das Programm Orca).")),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn white_and_grey_stay_what_they_are() {
        for filter in [
            ColourFilter::Grey,
            ColourFilter::Protanopia,
            ColourFilter::Deuteranopia,
            ColourFilter::Tritanopia,
        ] {
            for row in filter.matrix().unwrap_or_default() {
                assert!((row.iter().sum::<f64>() - 1.0).abs() < 1e-9, "{filter:?}");
            }
        }
        assert_eq!(ColourFilter::None.matrix(), None);
    }
}
