// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Character widths and incremental grapheme clustering.
//!
//! Widths follow Unicode East Asian Width through the `unicode-width` crate.
//! Grapheme clusters are built while printing: each new code point is
//! checked against the cluster in the previously printed cell, so emoji
//! with ZWJ, skin tones and variation selectors as well as combining marks
//! end up in a single cell.

use unicode_segmentation::GraphemeCursor;
use unicode_width::UnicodeWidthChar;

/// Longest cluster tail (bytes after the base character) kept per cell.
/// Longer sequences are cut so a hostile stream cannot grow one cell.
pub const MAX_CLUSTER_BYTES: usize = 64;

const VS16: char = '\u{FE0F}';

/// Display width of a single code point: 0, 1 or 2.
pub fn char_width(c: char) -> usize {
    if (c as u32) < 0x7f {
        return usize::from(c >= ' ');
    }
    c.width().unwrap_or(0).min(2)
}

/// Whether a boundary between a cell holding `prev` (with no further code
/// points) and `c` is certain without consulting the segmentation tables.
///
/// The grapheme rules only join two code points when the second is Extend,
/// ZWJ or SpacingMark, the first is Prepend, both are Hangul jamo or
/// syllables, both are regional indicators, or an emoji follows ZWJ. All of
/// these live in a few ranges, so most text (Latin, Greek, Cyrillic, CJK,
/// symbols, emoji after emoji) skips the expensive check.
pub fn certain_boundary(prev: char, c: char) -> bool {
    fn complex(c: char) -> bool {
        matches!(c as u32,
            0x0600..=0x0DFF        // Arabic (Prepend) to Sinhala (SpacingMark)
            | 0x0E00..=0x1CFF      // Thai to Vedic, Hangul jamo, Myanmar, Khmer ...
            | 0xA800..=0xABFF      // Indic extensions, Hangul jamo extended
            | 0xAC00..=0xD7FF      // Hangul syllables and jamo
            | 0x1_1000..=0x1_1FFF  // Brahmi and other historic scripts
            | 0x1_D165..=0x1_D16D  // musical spacing marks
            | 0x1_F1E6..=0x1_F1FF  // regional indicators
            | 0x1_F3FB..=0x1_F3FF) // emoji modifiers
    }
    !complex(prev) && !complex(c)
}

/// Whether `c` continues the grapheme cluster `cluster` (no boundary
/// between them).
pub fn continues_cluster(cluster: &str, c: char) -> bool {
    if c.is_ascii() || cluster.is_empty() {
        return false;
    }
    // Stack buffer: clusters are bounded by MAX_CLUSTER_BYTES.
    let mut buf = [0u8; MAX_CLUSTER_BYTES + 16];
    let at = cluster.len();
    if at + 4 > buf.len() {
        return false;
    }
    buf[..at].copy_from_slice(cluster.as_bytes());
    let end = at + c.encode_utf8(&mut buf[at..]).len();
    let Ok(s) = std::str::from_utf8(&buf[..end]) else {
        return false;
    };
    let mut cursor = GraphemeCursor::new(at, end, true);
    matches!(cursor.is_boundary(s, 0), Ok(false))
}

fn is_regional_indicator(c: char) -> bool {
    ('\u{1F1E6}'..='\u{1F1FF}').contains(&c)
}

/// Width of a whole cluster given its base character and the rest.
pub fn cluster_width(base: char, rest: &str) -> usize {
    let w = char_width(base);
    if w == 1
        && (rest.contains(VS16)
            || (is_regional_indicator(base) && rest.chars().any(is_regional_indicator)))
    {
        return 2;
    }
    w
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn widths() {
        assert_eq!(char_width('a'), 1);
        assert_eq!(char_width('\u{7}'), 0);
        assert_eq!(char_width('漢'), 2);
        assert_eq!(char_width('\u{301}'), 0);
        assert_eq!(char_width('😀'), 2);
        assert_eq!(char_width('\u{200D}'), 0);
    }

    #[test]
    fn clusters() {
        assert!(continues_cluster("e", '\u{301}'));
        assert!(continues_cluster("👩", '\u{200D}'));
        assert!(continues_cluster("👩\u{200D}", '💻'));
        assert!(continues_cluster("👍", '\u{1F3FD}'));
        assert!(continues_cluster("\u{1F1E9}", '\u{1F1EA}'));
        assert!(!continues_cluster("\u{1F1E9}\u{1F1EA}", '\u{1F1EA}'));
        assert!(continues_cluster("❤", VS16));
        assert!(!continues_cluster("a", 'b'));
        assert!(!continues_cluster("😀", '😀'));
    }

    #[test]
    fn cluster_widths() {
        assert_eq!(cluster_width('❤', "\u{FE0F}"), 2);
        assert_eq!(cluster_width('\u{1F1E9}', "\u{1F1EA}"), 2);
        assert_eq!(cluster_width('e', "\u{301}"), 1);
        assert_eq!(cluster_width('👩', "\u{200D}💻"), 2);
    }
}
