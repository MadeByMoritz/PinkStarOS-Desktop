// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Screen cells.
//!
//! A [`Cell`] is 16 bytes: the base character, foreground and background
//! colour, attribute flags and an index into the row's side table. Rarely
//! used data (combining characters of a grapheme cluster, a coloured
//! underline, an OSC 8 hyperlink) lives in a [`CellExtra`] in that side
//! table, so the common cell stays small.

use std::sync::Arc;

/// A colour as stored in a cell: default, palette index or direct RGB.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(transparent)]
pub struct Color(u32);

const TAG_INDEXED: u32 = 1 << 24;
const TAG_RGB: u32 = 2 << 24;

/// The decoded form of a [`Color`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorKind {
    /// The default foreground or background of the scheme.
    Default,
    /// An entry of the 256-colour palette.
    Indexed(u8),
    /// A direct colour.
    Rgb(u8, u8, u8),
}

impl Color {
    /// The scheme's default colour.
    pub const DEFAULT: Color = Color(0);

    /// A palette entry.
    pub const fn indexed(i: u8) -> Color {
        Color(TAG_INDEXED | i as u32)
    }

    /// A direct colour.
    pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
        Color(TAG_RGB | (r as u32) << 16 | (g as u32) << 8 | b as u32)
    }

    /// Decodes the colour.
    pub fn kind(self) -> ColorKind {
        match self.0 & 0xff00_0000 {
            TAG_INDEXED => ColorKind::Indexed(self.0 as u8),
            TAG_RGB => ColorKind::Rgb((self.0 >> 16) as u8, (self.0 >> 8) as u8, self.0 as u8),
            _ => ColorKind::Default,
        }
    }

    /// Whether this is the default colour.
    pub fn is_default(self) -> bool {
        self.0 == 0
    }
}

/// Underline styles (SGR 4:n).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Underline {
    /// No underline.
    None,
    /// A single line.
    Single,
    /// Two lines.
    Double,
    /// A wavy line.
    Curly,
    /// A dotted line.
    Dotted,
    /// A dashed line.
    Dashed,
}

/// Cell attribute bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
#[repr(transparent)]
pub struct Flags(u16);

impl Flags {
    /// Bold.
    pub const BOLD: Flags = Flags(1);
    /// Faint.
    pub const DIM: Flags = Flags(1 << 1);
    /// Italic.
    pub const ITALIC: Flags = Flags(1 << 2);
    /// Blinking text.
    pub const BLINK: Flags = Flags(1 << 3);
    /// Swapped foreground and background.
    pub const INVERSE: Flags = Flags(1 << 4);
    /// Invisible text.
    pub const HIDDEN: Flags = Flags(1 << 5);
    /// Crossed-out text.
    pub const STRIKE: Flags = Flags(1 << 6);
    /// Line above the text.
    pub const OVERLINE: Flags = Flags(1 << 7);
    /// First half of a double-width character.
    pub const WIDE: Flags = Flags(1 << 8);
    /// Second half of a double-width character; holds no text.
    pub const WIDE_SPACER: Flags = Flags(1 << 9);
    /// Blank at the end of a line, left because a wide character did not fit
    /// and was wrapped to the next line. Not part of the text.
    pub const LEAD_SPACER: Flags = Flags(1 << 10);
    /// Protected from selective erase (DECSCA).
    pub const PROTECTED: Flags = Flags(1 << 11);
    /// Protected from all erasing (ISO 6429 SPA/EPA, `ESC V`/`ESC W`).
    pub const ISO_PROTECTED: Flags = Flags(1 << 15);
    const UL_SHIFT: u16 = 12;
    const UL_MASK: u16 = 0b111 << 12;
    /// Bits that describe the look of a cell (no layout bits).
    pub const STYLE_MASK: Flags = Flags(0b1111_1111 | 0b111 << 12);

    /// No attribute.
    pub const fn empty() -> Flags {
        Flags(0)
    }

    /// Whether all bits of `other` are set.
    pub fn contains(self, other: Flags) -> bool {
        self.0 & other.0 == other.0
    }

    /// Whether any bit of `other` is set.
    pub fn intersects(self, other: Flags) -> bool {
        self.0 & other.0 != 0
    }

    /// Sets or clears the bits of `other`.
    pub fn set(&mut self, other: Flags, on: bool) {
        if on {
            self.0 |= other.0;
        } else {
            self.0 &= !other.0;
        }
    }

    /// Bitwise and.
    pub fn and(self, other: Flags) -> Flags {
        Flags(self.0 & other.0)
    }

    /// The underline style.
    pub fn underline(self) -> Underline {
        match (self.0 & Self::UL_MASK) >> Self::UL_SHIFT {
            1 => Underline::Single,
            2 => Underline::Double,
            3 => Underline::Curly,
            4 => Underline::Dotted,
            5 => Underline::Dashed,
            _ => Underline::None,
        }
    }

    /// Sets the underline style.
    pub fn set_underline(&mut self, u: Underline) {
        let v = match u {
            Underline::None => 0,
            Underline::Single => 1,
            Underline::Double => 2,
            Underline::Curly => 3,
            Underline::Dotted => 4,
            Underline::Dashed => 5,
        };
        self.0 = (self.0 & !Self::UL_MASK) | (v << Self::UL_SHIFT);
    }

    /// The raw bits.
    pub fn bits(self) -> u16 {
        self.0
    }
}

impl std::ops::BitOr for Flags {
    type Output = Flags;
    fn bitor(self, rhs: Flags) -> Flags {
        Flags(self.0 | rhs.0)
    }
}

/// An OSC 8 hyperlink.
#[derive(Debug, PartialEq, Eq, Hash)]
pub struct Hyperlink {
    /// The `id=` parameter, if any. Cells with the same id belong together.
    pub id: Option<String>,
    /// The target URI.
    pub uri: String,
}

/// Rarely used cell data, stored in the row's side table.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CellExtra {
    /// Code points following the base character in its grapheme cluster.
    pub cluster: Option<Box<str>>,
    /// Underline colour (SGR 58); default means "same as foreground".
    pub underline_color: Color,
    /// OSC 8 hyperlink.
    pub link: Option<Arc<Hyperlink>>,
}

impl CellExtra {
    /// Whether nothing is set.
    pub fn is_empty(&self) -> bool {
        self.cluster.is_none() && self.underline_color.is_default() && self.link.is_none()
    }

    /// Equality that compares links by identity (cheap).
    pub fn same_as(&self, other: &CellExtra) -> bool {
        self.cluster == other.cluster
            && self.underline_color == other.underline_color
            && match (&self.link, &other.link) {
                (None, None) => true,
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                _ => false,
            }
    }

    /// Approximate heap usage.
    pub fn heap_bytes(&self) -> usize {
        self.cluster.as_ref().map_or(0, |c| c.len())
    }
}

/// One screen cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    /// The base character (a space for empty cells).
    pub ch: char,
    /// Foreground colour.
    pub fg: Color,
    /// Background colour.
    pub bg: Color,
    /// Attributes.
    pub flags: Flags,
    /// 1-based index into the row's side table, 0 for none.
    pub(crate) extra: u16,
}

impl Default for Cell {
    fn default() -> Self {
        Cell::BLANK
    }
}

impl Cell {
    /// An empty cell with default colours.
    pub const BLANK: Cell = Cell {
        ch: ' ',
        fg: Color::DEFAULT,
        bg: Color::DEFAULT,
        flags: Flags::empty(),
        extra: 0,
    };

    /// An empty cell with the given background (background colour erase).
    pub fn blank_with_bg(bg: Color) -> Cell {
        Cell { bg, ..Cell::BLANK }
    }

    /// Whether this cell is an empty cell with default colours and no
    /// attributes, i.e. it can be dropped from the end of a line.
    pub fn is_default_blank(&self) -> bool {
        *self == Cell::BLANK
    }

    /// Whether this cell shows no glyph (space or spacer).
    pub fn is_empty_text(&self) -> bool {
        (self.ch == ' ' && self.extra == 0)
            || self
                .flags
                .intersects(Flags::WIDE_SPACER | Flags::LEAD_SPACER)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn cell_is_small() {
        assert_eq!(std::mem::size_of::<Cell>(), 16);
    }

    #[test]
    fn colors_round_trip() {
        assert_eq!(Color::rgb(1, 2, 3).kind(), ColorKind::Rgb(1, 2, 3));
        assert_eq!(Color::rgb(0, 0, 0).kind(), ColorKind::Rgb(0, 0, 0));
        assert_eq!(Color::indexed(200).kind(), ColorKind::Indexed(200));
        assert_eq!(Color::DEFAULT.kind(), ColorKind::Default);
    }

    #[test]
    fn underline_bits() {
        let mut f = Flags::BOLD;
        f.set_underline(Underline::Curly);
        assert_eq!(f.underline(), Underline::Curly);
        assert!(f.contains(Flags::BOLD));
        f.set_underline(Underline::None);
        assert_eq!(f, Flags::BOLD);
    }
}
