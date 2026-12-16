// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Box drawing, block elements, Braille and Powerline arrows, drawn into
//! the cell instead of taken from a font.
//!
//! Font glyphs for these characters are designed for the font's own line
//! height and advance; in a grid with whole-pixel cells they leave gaps or
//! overlap. Drawn from the cell size they always meet the cell edges, so
//! frames and bars are seamless at every size and scale.

/// Coverage of one cell, one byte per pixel, row by row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mask {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

impl Mask {
    fn new(width: usize, height: usize) -> Mask {
        Mask {
            width,
            height,
            data: vec![0; width * height],
        }
    }

    /// Fills `[x0, x1) x [y0, y1)`, clipped to the cell.
    fn rect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, alpha: u8) {
        let (w, h) = (self.width as i32, self.height as i32);
        let (x0, x1) = (x0.clamp(0, w), x1.clamp(0, w));
        let (y0, y1) = (y0.clamp(0, h), y1.clamp(0, h));
        for y in y0..y1 {
            let row = y as usize * self.width;
            for px in &mut self.data[row + x0 as usize..row + x1.max(x0) as usize] {
                *px = (*px).max(alpha);
            }
        }
    }

    /// Sets the coverage of every pixel from a function of its centre.
    fn shade(&mut self, f: impl Fn(f32, f32) -> f32) {
        for y in 0..self.height {
            for x in 0..self.width {
                let c = f(x as f32 + 0.5, y as f32 + 0.5).clamp(0.0, 1.0);
                let v = (c * 255.0).round() as u8;
                let px = &mut self.data[y * self.width + x];
                *px = (*px).max(v);
            }
        }
    }
}

/// Whether [`draw`] handles `ch`.
pub fn handles(ch: char) -> bool {
    matches!(ch as u32, 0x2500..=0x259f | 0x2800..=0x28ff | 0xe0b0..=0xe0b3)
}

/// Draws `ch` for a cell of `width` x `height` pixels with lines `stroke`
/// pixels thick. `None` for characters this module does not draw.
pub fn draw(ch: char, width: usize, height: usize, stroke: usize) -> Option<Mask> {
    if width == 0 || height == 0 {
        return None;
    }
    let mut m = Mask::new(width, height);
    let t = stroke.clamp(1, (width / 3).max(1)) as i32;
    let code = ch as u32;
    match code {
        0x2500..=0x257f => lines(&mut m, code, t),
        0x2580..=0x259f => blocks(&mut m, code),
        0x2800..=0x28ff => braille(&mut m, (code - 0x2800) as u8),
        0xe0b0..=0xe0b3 => powerline(&mut m, code, t),
        _ => return None,
    }
    Some(m)
}

/// Weight of one arm of a box drawing character.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Arm {
    None,
    Light,
    Heavy,
    Double,
}

use Arm::{Double as D, Heavy as H, Light as L, None as N};

/// Arms (up, right, down, left) of U+250C to U+254B and U+2550 to U+256C,
/// in code point order.
#[rustfmt::skip]
const CORNERS: [[Arm; 4]; 64] = [
    [N,L,L,N],[N,H,L,N],[N,L,H,N],[N,H,H,N], [N,N,L,L],[N,N,L,H],[N,N,H,L],[N,N,H,H],
    [L,L,N,N],[L,H,N,N],[H,L,N,N],[H,H,N,N], [L,N,N,L],[L,N,N,H],[H,N,N,L],[H,N,N,H],
    [L,L,L,N],[L,H,L,N],[H,L,L,N],[L,L,H,N], [H,L,H,N],[H,H,L,N],[L,H,H,N],[H,H,H,N],
    [L,N,L,L],[L,N,L,H],[H,N,L,L],[L,N,H,L], [H,N,H,L],[H,N,L,H],[L,N,H,H],[H,N,H,H],
    [N,L,L,L],[N,L,L,H],[N,H,L,L],[N,H,L,H], [N,L,H,L],[N,L,H,H],[N,H,H,L],[N,H,H,H],
    [L,L,N,L],[L,L,N,H],[L,H,N,L],[L,H,N,H], [H,L,N,L],[H,L,N,H],[H,H,N,L],[H,H,N,H],
    [L,L,L,L],[L,L,L,H],[L,H,L,L],[L,H,L,H], [H,L,L,L],[L,L,H,L],[H,L,H,L],[H,L,L,H],
    [H,H,L,L],[L,L,H,H],[L,H,H,L],[H,H,L,H], [L,H,H,H],[H,L,H,H],[H,H,H,L],[H,H,H,H],
];

#[rustfmt::skip]
const DOUBLES: [[Arm; 4]; 29] = [
    [N,D,N,D],[D,N,D,N],
    [N,D,L,N],[N,L,D,N],[N,D,D,N], [N,N,L,D],[N,N,D,L],[N,N,D,D],
    [L,D,N,N],[D,L,N,N],[D,D,N,N], [L,N,N,D],[D,N,N,L],[D,N,N,D],
    [L,D,L,N],[D,L,D,N],[D,D,D,N], [L,N,L,D],[D,N,D,L],[D,N,D,D],
    [N,D,L,D],[N,L,D,L],[N,D,D,D], [L,D,N,D],[D,L,N,L],[D,D,N,D],
    [L,D,L,D],[D,L,D,L],[D,D,D,D],
];

#[rustfmt::skip]
const HALVES: [[Arm; 4]; 12] = [
    [N,N,N,L],[L,N,N,N],[N,L,N,N],[N,N,L,N],
    [N,N,N,H],[H,N,N,N],[N,H,N,N],[N,N,H,N],
    [N,H,N,L],[L,N,H,N],[N,L,N,H],[H,N,L,N],
];

fn lines(m: &mut Mask, code: u32, t: i32) {
    match code {
        0x2500 => arms(m, [N, L, N, L], t),
        0x2501 => arms(m, [N, H, N, H], t),
        0x2502 => arms(m, [L, N, L, N], t),
        0x2503 => arms(m, [H, N, H, N], t),
        0x2504..=0x250b => {
            let i = code - 0x2504;
            let parts = if i < 4 { 3 } else { 4 };
            dashes(m, i % 4 >= 2, i % 2 == 1, parts, t);
        }
        0x250c..=0x254b => arms(m, CORNERS[(code - 0x250c) as usize], t),
        0x254c..=0x254f => {
            let i = code - 0x254c;
            dashes(m, i >= 2, i % 2 == 1, 2, t);
        }
        0x2550..=0x256c => arms(m, DOUBLES[(code - 0x2550) as usize], t),
        0x256d..=0x2570 => arc(m, code - 0x256d, t),
        0x2571 => diagonal(m, true, t),
        0x2572 => diagonal(m, false, t),
        0x2573 => {
            diagonal(m, true, t);
            diagonal(m, false, t);
        }
        _ => arms(m, HALVES[(code - 0x2574) as usize], t),
    }
}

fn thickness(arm: Arm, t: i32) -> i32 {
    match arm {
        N => 0,
        L | D => t,
        H => 2 * t,
    }
}

/// How far an arm reaches towards and past the centre, as the pixel where
/// it stops, measured from the edge the arm does not start at. `len` is
/// the cell size along the arm, `from_end` whether the arm starts at the
/// far edge (right, down).
#[derive(Clone, Copy)]
enum Reach {
    /// Covers a single perpendicular stroke of this thickness.
    Past(i32),
    /// Covers the centre stroke.
    Centre,
    /// Stops after the nearer line of a perpendicular double.
    Near,
    /// Runs on to the outer edge of the farther line of a double.
    Far,
}

/// `[start, end)` of an arm along its axis.
fn span(len: i32, t: i32, from_end: bool, reach: Reach) -> (i32, i32) {
    let c = (len - t) / 2;
    let (lo, hi) = match reach {
        Reach::Past(j) => {
            let lo = (len - j) / 2;
            (lo, lo + j)
        }
        Reach::Centre => (c, c + t),
        // Near and far name different lines depending on the side the
        // arm comes from.
        Reach::Near if from_end => (c + t, c + 2 * t),
        Reach::Near => (c - t, c),
        Reach::Far if from_end => (c - t, c),
        Reach::Far => (c + t, c + 2 * t),
    };
    if from_end {
        (lo, len)
    } else {
        (0, hi)
    }
}

fn arms(m: &mut Mask, a: [Arm; 4], t: i32) {
    let (w, h) = (m.width as i32, m.height as i32);
    // (arm, opposite, low-side perpendicular, high-side perpendicular,
    //  vertical, starts at the far edge)
    let sides = [
        (a[0], a[2], a[3], a[1], true, false),
        (a[1], a[3], a[0], a[2], false, true),
        (a[2], a[0], a[3], a[1], true, true),
        (a[3], a[1], a[0], a[2], false, false),
    ];
    for (arm, opposite, p_low, p_high, vertical, from_end) in sides {
        if arm == N {
            continue;
        }
        let (len, cross) = if vertical { (h, w) } else { (w, h) };
        let single = thickness(p_low, t).max(thickness(p_high, t));
        let put = |m: &mut Mask, c0: i32, c1: i32, reach: Reach| {
            let (s, e) = span(len, t, from_end, reach);
            if vertical {
                m.rect(c0, s, c1, e, 255);
            } else {
                m.rect(s, c0, e, c1, 255);
            }
        };
        if arm == D {
            let cc = (cross - t) / 2;
            let (a_reach, b_reach) = match (p_low == D, p_high == D) {
                (true, true) => (Reach::Near, Reach::Near),
                (true, false) => (Reach::Near, Reach::Far),
                (false, true) => (Reach::Far, Reach::Near),
                (false, false) => (Reach::Past(single), Reach::Past(single)),
            };
            put(m, cc - t, cc, a_reach);
            put(m, cc + t, cc + 2 * t, b_reach);
        } else {
            let th = thickness(arm, t);
            let c0 = (cross - th) / 2;
            let reach = match (p_low == D, p_high == D) {
                (false, false) => Reach::Past(single),
                _ if opposite != N => Reach::Centre,
                (true, true) => Reach::Near,
                _ => Reach::Far,
            };
            put(m, c0, c0 + th, reach);
        }
    }
}

/// Dashed lines: `parts` dashes per cell with the gaps at the end of each
/// part, so neighbouring cells continue the rhythm.
fn dashes(m: &mut Mask, vertical: bool, heavy: bool, parts: i32, t: i32) {
    let (w, h) = (m.width as i32, m.height as i32);
    let th = if heavy { 2 * t } else { t };
    let (len, cross) = if vertical { (h, w) } else { (w, h) };
    let c0 = (cross - th) / 2;
    for i in 0..parts {
        let start = i * len / parts;
        let end = (i + 1) * len / parts;
        let gap = ((end - start) / 3).max(1);
        let end = (end - gap).max(start + 1);
        if vertical {
            m.rect(c0, start, c0 + th, end, 255);
        } else {
            m.rect(start, c0, end, c0 + th, 255);
        }
    }
}

/// Rounded corners U+256D to U+2570: a quarter circle between the middles
/// of two edges, continued straight to the edges.
fn arc(m: &mut Mask, which: u32, t: i32) {
    let (w, h) = (m.width as f32, m.height as f32);
    let tf = t as f32;
    // Centre lines of the straight strokes, as `arms` places them.
    let xm = ((m.width as i32 - t) / 2) as f32 + tf / 2.0;
    let ym = ((m.height as i32 - t) / 2) as f32 + tf / 2.0;
    // 0: down+right, 1: down+left, 2: up+left, 3: up+right.
    let (right, down) = match which {
        0 => (true, true),
        1 => (false, true),
        2 => (false, false),
        _ => (true, false),
    };
    let rx = if right { w - xm } else { xm };
    let ry = if down { h - ym } else { ym };
    // A little short of the edge, so the stroke leaves the cell straight
    // and meets its neighbour at full strength.
    let r = (rx.min(ry) - 1.0).max(0.5);
    m.shade(|px, py| {
        // Mirror so that the arc always opens to the lower right.
        let x = if right { px - xm } else { xm - px };
        let y = if down { py - ym } else { ym - py };
        let d = if x <= r && y <= r {
            // Around the circle centre at (r, r).
            if x >= r || y >= r {
                f32::INFINITY
            } else {
                (((x - r).powi(2) + (y - r).powi(2)).sqrt() - r).abs()
            }
        } else {
            f32::INFINITY
        };
        // Straight ends: vertical at x = 0 beyond y = r, horizontal at
        // y = 0 beyond x = r.
        let dv = if y >= r { x.abs() } else { f32::INFINITY };
        let dh = if x >= r { y.abs() } else { f32::INFINITY };
        tf / 2.0 + 0.5 - d.min(dv).min(dh)
    });
}

/// A line from corner to corner; it runs past the cell so that diagonals
/// of neighbouring cells join.
fn diagonal(m: &mut Mask, rising: bool, t: i32) {
    let (w, h) = (m.width as f32, m.height as f32);
    let norm = (w * w + h * h).sqrt();
    let tf = t as f32;
    m.shade(|px, py| {
        let x = if rising { w - px } else { px };
        // Distance to the line through (0, 0) and (w, h).
        let d = (h * x - w * py).abs() / norm;
        tf / 2.0 + 0.5 - d
    });
}

fn blocks(m: &mut Mask, code: u32) {
    let (w, h) = (m.width as i32, m.height as i32);
    let eighth = |len: i32, n: i32| (len * n + 4) / 8;
    let (hw, hh) = (eighth(w, 4), eighth(h, 4));
    match code {
        0x2580 => m.rect(0, 0, w, hh, 255),
        0x2581..=0x2588 => m.rect(0, h - eighth(h, (code - 0x2580) as i32).max(1), w, h, 255),
        0x2589..=0x258f => m.rect(0, 0, eighth(w, (0x2590 - code) as i32).max(1), h, 255),
        0x2590 => m.rect(hw, 0, w, h, 255),
        0x2591 => m.rect(0, 0, w, h, 64),
        0x2592 => m.rect(0, 0, w, h, 128),
        0x2593 => m.rect(0, 0, w, h, 191),
        0x2594 => m.rect(0, 0, w, eighth(h, 1).max(1), 255),
        0x2595 => m.rect(w - eighth(w, 1).max(1), 0, w, h, 255),
        _ => {
            // Quadrants as bits: upper left, upper right, lower left,
            // lower right.
            let bits: u8 = match code {
                0x2596 => 0b0010,
                0x2597 => 0b0001,
                0x2598 => 0b1000,
                0x2599 => 0b1011,
                0x259a => 0b1001,
                0x259b => 0b1110,
                0x259c => 0b1101,
                0x259d => 0b0100,
                0x259e => 0b0110,
                _ => 0b0111,
            };
            if bits & 0b1000 != 0 {
                m.rect(0, 0, hw, hh, 255);
            }
            if bits & 0b0100 != 0 {
                m.rect(hw, 0, w, hh, 255);
            }
            if bits & 0b0010 != 0 {
                m.rect(0, hh, hw, h, 255);
            }
            if bits & 0b0001 != 0 {
                m.rect(hw, hh, w, h, 255);
            }
        }
    }
}

fn braille(m: &mut Mask, bits: u8) {
    let (w, h) = (m.width as i32, m.height as i32);
    let dot_w = (w / 4).max(1);
    let dot_h = (h / 8).max(1).min(dot_w + 1);
    // Bit order of the Braille block: column 0 rows 0-2, column 1 rows
    // 0-2, then row 3 of both columns.
    let places = [
        (0, 0),
        (0, 1),
        (0, 2),
        (1, 0),
        (1, 1),
        (1, 2),
        (0, 3),
        (1, 3),
    ];
    for (bit, (col, row)) in places.into_iter().enumerate() {
        if bits & (1 << bit) == 0 {
            continue;
        }
        let x = (w * (2 * col + 1)) / 4 - dot_w / 2;
        let y = (h * (2 * row + 1)) / 8 - dot_h / 2;
        m.rect(x, y, x + dot_w, y + dot_h, 255);
    }
}

/// Powerline separators: solid triangles (U+E0B0, U+E0B2) and thin
/// chevrons (U+E0B1, U+E0B3) over the full cell height.
fn powerline(m: &mut Mask, code: u32, t: i32) {
    let (w, h) = (m.width as f32, m.height as f32);
    let left = code >= 0xe0b2;
    let solid = code.is_multiple_of(2);
    let tf = t as f32;
    // Slope of the chevron edges; distances across them need its length.
    let norm = (1.0 + (2.0 * w / h).powi(2)).sqrt();
    m.shade(|px, py| {
        let x = if left { w - px } else { px };
        // The edge is at this x on row py.
        let edge = w * (1.0 - (2.0 * py / h - 1.0).abs());
        if solid {
            edge - x + 0.5
        } else {
            tf / 2.0 + 0.5 - (edge - x).abs() / norm
        }
    });
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn at(m: &Mask, x: usize, y: usize) -> u8 {
        m.data[y * m.width + x]
    }

    /// Which edges a character touches with full coverage, as (top, right,
    /// bottom, left) pixel counts.
    fn edges(m: &Mask) -> [usize; 4] {
        let full = |v: u8| usize::from(v == 255);
        [
            (0..m.width).map(|x| full(at(m, x, 0))).sum(),
            (0..m.height).map(|y| full(at(m, m.width - 1, y))).sum(),
            (0..m.width).map(|x| full(at(m, x, m.height - 1))).sum(),
            (0..m.height).map(|y| full(at(m, 0, y))).sum(),
        ]
    }

    #[test]
    fn every_character_of_the_ranges_draws_something() {
        for (w, h, t) in [(7, 15, 1), (9, 18, 1), (11, 22, 2), (18, 37, 2), (2, 3, 1)] {
            for code in (0x2500..=0x259f)
                .chain(0x2801..=0x28ff)
                .chain(0xe0b0..=0xe0b3)
            {
                let ch = char::from_u32(code).unwrap();
                assert!(handles(ch));
                let m = draw(ch, w, h, t).unwrap();
                assert_eq!(m.data.len(), w * h);
                assert!(
                    m.data.iter().any(|&v| v > 0),
                    "U+{code:04X} at {w}x{h} is empty"
                );
            }
        }
        assert!(!handles('a'));
        assert!(draw('a', 9, 18, 1).is_none());
        assert!(draw('─', 0, 18, 1).is_none());
    }

    #[test]
    fn lines_meet_the_cell_edges() {
        for (w, h, t) in [
            (7usize, 15usize, 1usize),
            (9, 18, 1),
            (10, 21, 2),
            (13, 27, 2),
        ] {
            // (character, touches top/right/bottom/left with this many
            // strokes of thickness t)
            let cases = [
                ('─', [0, 1, 0, 1]),
                ('│', [1, 0, 1, 0]),
                ('┌', [0, 1, 1, 0]),
                ('┘', [1, 0, 0, 1]),
                ('┼', [1, 1, 1, 1]),
                ('━', [0, 2, 0, 2]),
                ('╋', [2, 2, 2, 2]),
                ('═', [0, 2, 0, 2]),
                ('║', [2, 0, 2, 0]),
                ('╬', [2, 2, 2, 2]),
                ('╔', [0, 2, 2, 0]),
                ('╟', [2, 1, 2, 0]),
                ('╪', [1, 2, 1, 2]),
                ('╴', [0, 0, 0, 1]),
                ('╻', [0, 0, 2, 0]),
            ];
            for (ch, strokes) in cases {
                let m = draw(ch, w, h, t).unwrap();
                let t = t.min(w / 3).max(1);
                let expect = strokes.map(|n| n * t);
                assert_eq!(edges(&m), expect, "{ch} at {w}x{h}");
            }
        }
    }

    #[test]
    fn horizontal_and_vertical_lines_align_with_corners() {
        let (w, h, t) = (9, 18, 1);
        let line = draw('─', w, h, t).unwrap();
        let corner = draw('┐', w, h, t).unwrap();
        let tee = draw('├', w, h, t).unwrap();
        let row = (0..h).find(|&y| at(&line, 0, y) == 255).unwrap();
        assert_eq!(at(&corner, 0, row), 255, "corner continues the line");
        assert_eq!(at(&tee, w - 1, row), 255, "tee continues the line");
        let bar = draw('│', w, h, t).unwrap();
        let col = (0..w).find(|&x| at(&bar, x, 0) == 255).unwrap();
        assert_eq!(at(&corner, col, h - 1), 255);
        assert_eq!(at(&corner, col, 0), 0, "nothing above the corner");
        // Rounded corners end on the same row and column.
        let round = draw('╮', w, h, t).unwrap();
        assert!(at(&round, 0, row) >= 250, "arc starts on the line");
        assert!(at(&round, col, h - 1) >= 250, "arc ends on the bar");
    }

    #[test]
    fn double_corners_keep_the_inside_open() {
        let (w, h) = (12, 24);
        let m = draw('╔', w, h, 1).unwrap();
        let c = ((w - 1) / 2, (h - 1) / 2);
        // Outer corner filled, centre and inner area open.
        assert_eq!(at(&m, c.0 - 1, c.1 - 1), 255);
        assert_eq!(at(&m, c.0, c.1), 0);
        assert_eq!(at(&m, c.0 + 1, c.1 + 1), 255, "inner corner");
        assert_eq!(at(&m, c.0 + 2, c.1), 0, "gap between the double lines");
        let cross = draw('╬', w, h, 1).unwrap();
        assert_eq!(at(&cross, c.0, c.1), 0, "centre of a double cross is open");
    }

    #[test]
    fn blocks_cover_their_part_exactly() {
        let (w, h) = (9, 18);
        let count = |ch: char| {
            let m = draw(ch, w, h, 1).unwrap();
            m.data.iter().filter(|&&v| v == 255).count()
        };
        assert_eq!(count('█'), w * h);
        assert_eq!(count('▀') + count('▄'), w * h);
        assert_eq!(count('▌') + count('▐'), w * h);
        assert_eq!(count('▘') + count('▝') + count('▖') + count('▗'), w * h);
        assert_eq!(count('▙') + count('▝'), w * h);
        assert_eq!(count('▚') + count('▞'), w * h);
        // Eighths grow monotonically from the bottom and from the left.
        let lower: Vec<usize> = ('▁'..='█').map(count).collect();
        assert!(lower.windows(2).all(|p| p[0] < p[1]), "{lower:?}");
        let left: Vec<usize> = ('▉'..='▏').map(count).collect();
        assert!(left.windows(2).all(|p| p[0] > p[1]), "{left:?}");
        let shade = draw('▒', w, h, 1).unwrap();
        assert!(shade.data.iter().all(|&v| v == 128));
    }

    #[test]
    fn braille_dots_follow_the_bits() {
        let (w, h) = (10, 20);
        let one = draw('\u{2801}', w, h, 1).unwrap();
        assert!(at(&one, 2, 2) == 255 && at(&one, 7, 2) == 0);
        let all = draw('\u{28ff}', w, h, 1).unwrap();
        let single = one.data.iter().filter(|&&v| v == 255).count();
        assert_eq!(all.data.iter().filter(|&&v| v == 255).count(), 8 * single);
        assert!(draw('\u{2800}', w, h, 1)
            .unwrap()
            .data
            .iter()
            .all(|&v| v == 0));
    }

    #[test]
    fn dashes_leave_gaps() {
        let m = draw('┄', 12, 24, 1).unwrap();
        let row = (0..24).find(|&y| at(&m, 0, y) == 255).unwrap();
        let on = (0..12).filter(|&x| at(&m, x, row) == 255).count();
        assert!(on > 0 && on < 12);
        assert_eq!(at(&m, 11, row), 0, "the gap is at the end of the cell");
    }
}
