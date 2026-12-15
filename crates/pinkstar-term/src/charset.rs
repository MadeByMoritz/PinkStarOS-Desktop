// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Character sets designated with `ESC ( x` and friends.

/// A designatable character set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Charset {
    /// US ASCII (`B`).
    #[default]
    Ascii,
    /// DEC Special Graphics, the line drawing set (`0`).
    DecSpecial,
    /// United Kingdom: `#` becomes the pound sign (`A`).
    Uk,
}

impl Charset {
    /// The set selected by the final byte of a designation sequence.
    pub fn from_final(b: u8) -> Option<Charset> {
        match b {
            b'B' => Some(Charset::Ascii),
            b'0' => Some(Charset::DecSpecial),
            b'A' => Some(Charset::Uk),
            _ => None,
        }
    }

    /// Maps a character through this set.
    pub fn map(self, c: char) -> char {
        match self {
            Charset::Ascii => c,
            Charset::Uk => {
                if c == '#' {
                    '£'
                } else {
                    c
                }
            }
            Charset::DecSpecial => match c {
                '`' => '◆',
                'a' => '▒',
                'b' => '␉',
                'c' => '␌',
                'd' => '␍',
                'e' => '␊',
                'f' => '°',
                'g' => '±',
                'h' => '␤',
                'i' => '␋',
                'j' => '┘',
                'k' => '┐',
                'l' => '┌',
                'm' => '└',
                'n' => '┼',
                'o' => '⎺',
                'p' => '⎻',
                'q' => '─',
                'r' => '⎼',
                's' => '⎽',
                't' => '├',
                'u' => '┤',
                'v' => '┴',
                'w' => '┬',
                'x' => '│',
                'y' => '≤',
                'z' => '≥',
                '{' => 'π',
                '|' => '≠',
                '}' => '£',
                '~' => '·',
                '_' => ' ',
                _ => c,
            },
        }
    }
}

/// The four designatable slots G0-G3 and the shift state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CharsetState {
    /// G0-G3.
    pub slots: [Charset; 4],
    /// Slot invoked into GL (0 = G0 by SI, 1 = G1 by SO, 2/3 by LS2/LS3).
    pub gl: usize,
    /// Single shift (SS2/SS3) for the next character.
    pub single: Option<usize>,
}

impl CharsetState {
    /// Maps one printed character and consumes a pending single shift.
    pub fn map(&mut self, c: char) -> char {
        let slot = self.single.take().unwrap_or(self.gl);
        self.slots[slot.min(3)].map(c)
    }

    /// Whether every character maps to itself (fast path).
    pub fn is_identity(&self) -> bool {
        self.single.is_none() && self.slots[self.gl.min(3)] == Charset::Ascii
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn line_drawing() {
        let mut s = CharsetState::default();
        s.slots[0] = Charset::DecSpecial;
        assert_eq!(s.map('q'), '─');
        assert_eq!(s.map('A'), 'A');
        assert!(!s.is_identity());
        s.slots[1] = Charset::Uk;
        s.gl = 1;
        assert_eq!(s.map('#'), '£');
        s.gl = 0;
        s.single = Some(1);
        assert_eq!(s.map('#'), '£');
        assert_eq!(s.map('x'), '│');
    }
}
