// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Plain text search over scrollback and screen, and URL detection.
//!
//! Both work on logical lines: rows joined across soft wraps, so a word or
//! URL broken by the line end is still found. Regular expressions are left
//! out on purpose; they would need a large dependency.

use crate::cell::Flags;
use crate::grid::Grid;
use crate::selection::Point;

/// A logical line as characters with the cell each character came from.
struct Logical {
    chars: Vec<char>,
    pos: Vec<Point>,
    first: u64,
    last: u64,
}

fn logical_line(grid: &Grid, line: u64) -> Option<Logical> {
    let mut first = line;
    while first > 0 {
        match grid.index_of_abs(first - 1).and_then(|i| grid.line(i)) {
            Some(r) if r.is_wrapped() => first -= 1,
            _ => break,
        }
    }
    let mut l = Logical {
        chars: Vec::new(),
        pos: Vec::new(),
        first,
        last: first,
    };
    let mut cur = first;
    loop {
        let row = grid.index_of_abs(cur).and_then(|i| grid.line(i))?;
        let len = if row.is_wrapped() {
            grid.cols()
        } else {
            row.len().min(grid.cols())
        };
        let mut buf = String::new();
        for col in 0..len {
            let c = row.cell(col);
            if c.flags.intersects(Flags::WIDE_SPACER | Flags::LEAD_SPACER) {
                continue;
            }
            buf.clear();
            row.push_text(c, &mut buf);
            for ch in buf.chars() {
                l.chars.push(ch);
                l.pos.push(Point { line: cur, col });
            }
        }
        l.last = cur;
        if !row.is_wrapped() || grid.index_of_abs(cur + 1).is_none() {
            break;
        }
        cur += 1;
    }
    Some(l)
}

fn chars_eq(a: char, b: char, case_sensitive: bool) -> bool {
    a == b || (!case_sensitive && a.to_lowercase().eq(b.to_lowercase()))
}

fn matches_at(hay: &[char], i: usize, needle: &[char], cs: bool) -> bool {
    i + needle.len() <= hay.len()
        && needle
            .iter()
            .zip(&hay[i..])
            .all(|(&n, &h)| chars_eq(h, n, cs))
}

/// Finds the next match of `needle` after `from` (or before it, backwards),
/// wrapping around at the ends. Returns the first and last cell.
pub fn find(
    grid: &Grid,
    needle: &str,
    from: Option<Point>,
    backwards: bool,
    cs: bool,
) -> Option<(Point, Point)> {
    let needle: Vec<char> = needle.chars().collect();
    if needle.is_empty() || grid.total_len() == 0 {
        return None;
    }
    let first_line = grid.dropped();
    let last_line = first_line + grid.total_len() as u64 - 1;
    let start = match from {
        Some(p) => p.line.clamp(first_line, last_line),
        None if backwards => last_line,
        None => first_line,
    };
    let mut l = logical_line(grid, start)?;
    let start_first = l.first;
    let mut revisit = false;
    loop {
        let ok = |pos: Point| match from {
            Some(f) if l.first == start_first => match (revisit, backwards) {
                (false, false) => pos > f,
                (false, true) => pos < f,
                (true, false) => pos <= f,
                (true, true) => pos >= f,
            },
            _ => true,
        };
        let mut hits =
            (0..l.chars.len()).filter(|&i| matches_at(&l.chars, i, &needle, cs) && ok(l.pos[i]));
        let found = if backwards {
            hits.next_back()
        } else {
            hits.next()
        };
        if let Some(i) = found {
            return Some((l.pos[i], l.pos[i + needle.len() - 1]));
        }
        if revisit {
            return None;
        }
        let next = if backwards {
            if l.first == first_line {
                last_line
            } else {
                l.first - 1
            }
        } else if l.last == last_line {
            first_line
        } else {
            l.last + 1
        };
        l = logical_line(grid, next)?;
        if l.first == start_first {
            from?;
            revisit = true;
        }
    }
}

const SCHEMES: [&str; 8] = [
    "https://", "http://", "ftp://", "file://", "mailto:", "ssh://", "git://", "www.",
];

fn is_url_char(c: char) -> bool {
    !(c.is_whitespace()
        || c.is_control()
        || matches!(c, '<' | '>' | '"' | '`' | '{' | '}' | '|' | '\\' | '^'))
}

/// Finds a URL covering `p`.
pub fn url_at(grid: &Grid, p: Point) -> Option<(String, Point, Point)> {
    let l = logical_line(grid, p.line)?;
    let idx = l.pos.iter().position(|&q| q == p)?;
    let lower: Vec<char> = l.chars.iter().map(|c| c.to_ascii_lowercase()).collect();
    let mut start_search = 0;
    while start_search < l.chars.len() {
        let mut best: Option<usize> = None;
        for scheme in SCHEMES {
            let sc: Vec<char> = scheme.chars().collect();
            if let Some(off) =
                (start_search..lower.len()).find(|&i| matches_at(&lower, i, &sc, true))
            {
                // A scheme must not be glued to a preceding word character.
                if off > 0 && l.chars[off - 1].is_alphanumeric() {
                    continue;
                }
                best = Some(best.map_or(off, |b: usize| b.min(off)));
            }
        }
        let s = best?;
        let mut e = s;
        while e < l.chars.len() && is_url_char(l.chars[e]) {
            e += 1;
        }
        // Trim trailing punctuation and unbalanced closing brackets.
        loop {
            if e <= s {
                break;
            }
            let c = l.chars[e - 1];
            let unbalanced = |open: char, close: char| {
                c == close && {
                    let seg = &l.chars[s..e];
                    seg.iter().filter(|&&x| x == open).count()
                        < seg.iter().filter(|&&x| x == close).count()
                }
            };
            if matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | '\'')
                || unbalanced('(', ')')
                || unbalanced('[', ']')
            {
                e -= 1;
            } else {
                break;
            }
        }
        let text: String = l.chars[s..e].iter().collect();
        let has_body = SCHEMES
            .iter()
            .any(|sc| text.to_ascii_lowercase().starts_with(sc) && text.len() > sc.len());
        if has_body && (s..e).contains(&idx) {
            return Some((text, l.pos[s], l.pos[e - 1]));
        }
        start_search = e.max(s + 1);
    }
    None
}
