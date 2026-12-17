// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Colour schemes and the 256-colour palette.

use crate::cell::{Color, ColorKind};

/// A 24-bit colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgb {
    /// Red.
    pub r: u8,
    /// Green.
    pub g: u8,
    /// Blue.
    pub b: u8,
}

impl Rgb {
    /// A colour from its components.
    pub const fn new(r: u8, g: u8, b: u8) -> Rgb {
        Rgb { r, g, b }
    }

    /// A colour from `0xRRGGBB`.
    pub const fn hex(v: u32) -> Rgb {
        Rgb {
            r: (v >> 16) as u8,
            g: (v >> 8) as u8,
            b: v as u8,
        }
    }

    /// Mixes `self` with `other`; `t` = 0 keeps `self`, 255 gives `other`.
    pub fn mix(self, other: Rgb, t: u8) -> Rgb {
        let m = |a: u8, b: u8| {
            ((u16::from(a) * (255 - u16::from(t)) + u16::from(b) * u16::from(t)) / 255) as u8
        };
        Rgb {
            r: m(self.r, other.r),
            g: m(self.g, other.g),
            b: m(self.b, other.b),
        }
    }

    /// Parses X11 colour specifications as used by OSC 4/10/11/12:
    /// `rgb:r/g/b` (1 to 4 hex digits each) and `#rgb`, `#rrggbb`,
    /// `#rrrgggbbb`, `#rrrrggggbbbb`.
    pub fn parse_x11(s: &str) -> Option<Rgb> {
        fn scale(h: &str) -> Option<u8> {
            if h.is_empty() || h.len() > 4 {
                return None;
            }
            let v = u32::from_str_radix(h, 16).ok()?;
            let max = (1u32 << (4 * h.len())) - 1;
            Some(((v * 255 + max / 2) / max) as u8)
        }
        if let Some(rest) = s.strip_prefix("rgb:") {
            let mut it = rest.split('/');
            let r = scale(it.next()?)?;
            let g = scale(it.next()?)?;
            let b = scale(it.next()?)?;
            if it.next().is_some() {
                return None;
            }
            return Some(Rgb { r, g, b });
        }
        if let Some(hex) = s.strip_prefix('#') {
            if hex.is_empty() || hex.len() % 3 != 0 || hex.len() > 12 || !hex.is_ascii() {
                return None;
            }
            let n = hex.len() / 3;
            // "#rgb" style values are the high bits, not a scale.
            let comp = |i: usize| -> Option<u8> {
                let v = u32::from_str_radix(&hex[i * n..(i + 1) * n], 16).ok()?;
                Some(match n {
                    1 => (v << 4) as u8,
                    2 => v as u8,
                    _ => (v >> (4 * (n - 2))) as u8,
                })
            };
            return Some(Rgb {
                r: comp(0)?,
                g: comp(1)?,
                b: comp(2)?,
            });
        }
        None
    }

    /// The `rgb:rrrr/gggg/bbbb` form used in replies to colour queries.
    pub fn to_x11(self) -> String {
        format!(
            "rgb:{:04x}/{:04x}/{:04x}",
            u16::from(self.r) * 257,
            u16::from(self.g) * 257,
            u16::from(self.b) * 257
        )
    }
}

/// The colours of a terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scheme {
    /// The 16 ANSI colours (0-7 normal, 8-15 bright).
    pub ansi: [Rgb; 16],
    /// Default text colour.
    pub foreground: Rgb,
    /// Default background.
    pub background: Rgb,
    /// Cursor colour.
    pub cursor: Rgb,
    /// Text colour under a block cursor.
    pub cursor_text: Rgb,
    /// Background of selected text.
    pub selection_background: Rgb,
    /// Text colour of selected text; `None` keeps the cell's colour.
    pub selection_foreground: Option<Rgb>,
    /// Highlight of search matches.
    pub search_match: Rgb,
    /// Accent for UI elements drawn by the frontend (scroll bar, tabs).
    pub accent: Rgb,
    /// Draw bold text with the bright variant of colours 0-7.
    pub bold_is_bright: bool,
}

impl Default for Scheme {
    fn default() -> Self {
        Scheme::pinkstar()
    }
}

impl Scheme {
    /// The PinkStarOS scheme: near-black background, light text, pink
    /// cursor and accent, a soft ANSI palette.
    pub fn pinkstar() -> Scheme {
        Scheme {
            ansi: [
                Rgb::hex(0x1E1E26),
                Rgb::hex(0xE8596E),
                Rgb::hex(0x7DD3A0),
                Rgb::hex(0xF0C674),
                Rgb::hex(0x6FA8F2),
                Rgb::hex(0xC88CF0),
                Rgb::hex(0x5ECFD6),
                Rgb::hex(0xC8C5D0),
                Rgb::hex(0x4C4B5A),
                Rgb::hex(0xFF7D90),
                Rgb::hex(0xA3E8BE),
                Rgb::hex(0xFFDB99),
                Rgb::hex(0x98C2FF),
                Rgb::hex(0xDDB0FF),
                Rgb::hex(0x8DE6EB),
                Rgb::hex(0xF5F3F8),
            ],
            foreground: Rgb::hex(0xE6E3EB),
            background: Rgb::hex(0x101015),
            cursor: Rgb::hex(0xFF3D81),
            cursor_text: Rgb::hex(0x101015),
            selection_background: Rgb::hex(0x5C2340),
            selection_foreground: None,
            search_match: Rgb::hex(0x8A5A12),
            accent: Rgb::hex(0xFF3D81),
            bold_is_bright: false,
        }
    }
}

/// Default colour of palette entry `i` for the given 16 ANSI colours:
/// the 6x6x6 cube and the grey ramp follow xterm.
pub fn palette_default(ansi: &[Rgb; 16], i: u8) -> Rgb {
    match i {
        0..=15 => ansi[i as usize],
        16..=231 => {
            let v = i - 16;
            let level = |x: u8| if x == 0 { 0 } else { 55 + 40 * x };
            Rgb::new(level(v / 36), level((v / 6) % 6), level(v % 6))
        }
        _ => {
            let g = 8 + 10 * (i - 232);
            Rgb::new(g, g, g)
        }
    }
}

/// The live colour table: the scheme plus OSC 4/10/11/12 overrides.
#[derive(Debug, Clone)]
pub struct Palette {
    scheme: Scheme,
    table: [Rgb; 256],
    foreground: Rgb,
    background: Rgb,
    cursor: Rgb,
}

impl Palette {
    /// A palette for `scheme`.
    pub fn new(scheme: Scheme) -> Palette {
        let mut table = [Rgb::new(0, 0, 0); 256];
        for (i, t) in table.iter_mut().enumerate() {
            *t = palette_default(&scheme.ansi, i as u8);
        }
        Palette {
            foreground: scheme.foreground,
            background: scheme.background,
            cursor: scheme.cursor,
            scheme,
            table,
        }
    }

    /// The configured scheme.
    pub fn scheme(&self) -> &Scheme {
        &self.scheme
    }

    /// Palette entry `i`.
    pub fn get(&self, i: u8) -> Rgb {
        self.table[i as usize]
    }

    /// Sets palette entry `i` (OSC 4).
    pub fn set(&mut self, i: u8, c: Rgb) {
        self.table[i as usize] = c;
    }

    /// Resets palette entry `i` (OSC 104).
    pub fn reset(&mut self, i: u8) {
        self.table[i as usize] = palette_default(&self.scheme.ansi, i);
    }

    /// Resets all entries.
    pub fn reset_all(&mut self) {
        *self = Palette::new(self.scheme.clone());
    }

    /// Current default foreground.
    pub fn foreground(&self) -> Rgb {
        self.foreground
    }

    /// Current default background.
    pub fn background(&self) -> Rgb {
        self.background
    }

    /// Current cursor colour.
    pub fn cursor(&self) -> Rgb {
        self.cursor
    }

    /// Sets a dynamic colour (OSC 10/11/12: 0 = fg, 1 = bg, 2 = cursor).
    pub fn set_dynamic(&mut self, which: u8, c: Rgb) {
        match which {
            0 => self.foreground = c,
            1 => self.background = c,
            _ => self.cursor = c,
        }
    }

    /// Resets a dynamic colour (OSC 110/111/112).
    pub fn reset_dynamic(&mut self, which: u8) {
        match which {
            0 => self.foreground = self.scheme.foreground,
            1 => self.background = self.scheme.background,
            _ => self.cursor = self.scheme.cursor,
        }
    }

    /// Current dynamic colour.
    pub fn dynamic(&self, which: u8) -> Rgb {
        match which {
            0 => self.foreground,
            1 => self.background,
            _ => self.cursor,
        }
    }

    /// Resolves a cell colour; `fg` selects the default to use.
    pub fn resolve(&self, c: Color, fg: bool) -> Rgb {
        match c.kind() {
            ColorKind::Default => {
                if fg {
                    self.foreground
                } else {
                    self.background
                }
            }
            ColorKind::Indexed(i) => self.table[i as usize],
            ColorKind::Rgb(r, g, b) => Rgb::new(r, g, b),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn x11_parsing() {
        assert_eq!(Rgb::parse_x11("rgb:ff/00/80"), Some(Rgb::new(255, 0, 128)));
        assert_eq!(
            Rgb::parse_x11("rgb:ffff/0000/8080"),
            Some(Rgb::new(255, 0, 128))
        );
        assert_eq!(Rgb::parse_x11("rgb:f/0/8"), Some(Rgb::new(255, 0, 136)));
        assert_eq!(Rgb::parse_x11("#ff0080"), Some(Rgb::new(255, 0, 128)));
        assert_eq!(Rgb::parse_x11("#f08"), Some(Rgb::new(240, 0, 128)));
        assert_eq!(Rgb::parse_x11("nope"), None);
        assert_eq!(Rgb::parse_x11("rgb:1/2"), None);
        assert_eq!(Rgb::parse_x11("#ÿÿÿ"), None);
        assert_eq!(Rgb::new(255, 0, 128).to_x11(), "rgb:ffff/0000/8080");
    }

    #[test]
    fn cube_and_grey() {
        let s = Scheme::default();
        assert_eq!(palette_default(&s.ansi, 16), Rgb::new(0, 0, 0));
        assert_eq!(palette_default(&s.ansi, 231), Rgb::new(255, 255, 255));
        assert_eq!(palette_default(&s.ansi, 196), Rgb::new(255, 0, 0));
        assert_eq!(palette_default(&s.ansi, 232), Rgb::new(8, 8, 8));
        assert_eq!(palette_default(&s.ansi, 255), Rgb::new(238, 238, 238));
    }

    #[test]
    fn scheme_matches_desktop() {
        let s = Scheme::pinkstar();
        assert_eq!(s.cursor, Rgb::hex(0xFF3D81));
        let bg = s.background;
        assert!((0x0B..=0x16).contains(&bg.r) && (0x0B..=0x1C).contains(&bg.b));
    }
}
