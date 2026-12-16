// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Draws terminal rows into a pixel buffer.
//!
//! The buffer holds premultiplied RGBA in device pixels, like the frame
//! of the widget kit, so the view only copies the changed part into the
//! window. Everything here works in whole device pixels: cells have an
//! integer size, lines an integer thickness, and glyphs come out of the
//! cache already positioned on the pixel grid. That is what keeps text
//! and frames sharp at every output scale.

use pinkstar_term::selection::contains;
use pinkstar_term::{CursorShape, Flags, Point, RenderCell, Rgb, Terminal, Underline};

use crate::font::{CellMetrics, Fonts, Glyph, Style};

/// A pixel buffer of premultiplied RGBA.
pub struct Canvas<'a> {
    pub data: &'a mut [u8],
    pub width: i32,
    pub height: i32,
}

/// A rectangle in buffer pixels, `x0..x1` by `y0..y1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Area {
    pub fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Area {
        Area { x0, y0, x1, y1 }
    }

    fn clip(self, o: Area) -> Area {
        Area {
            x0: self.x0.max(o.x0),
            y0: self.y0.max(o.y0),
            x1: self.x1.min(o.x1),
            y1: self.y1.min(o.y1),
        }
    }

    fn is_empty(self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }
}

impl Canvas<'_> {
    fn bounds(&self) -> Area {
        Area::new(0, 0, self.width, self.height)
    }

    /// Replaces the pixels of `area` with a premultiplied colour.
    pub fn fill(&mut self, area: Area, rgba: [u8; 4]) {
        let a = area.clip(self.bounds());
        if a.is_empty() {
            return;
        }
        for y in a.y0..a.y1 {
            let start = (y * self.width + a.x0) as usize * 4;
            let end = (y * self.width + a.x1) as usize * 4;
            for px in self.data[start..end].as_chunks_mut::<4>().0 {
                *px = rgba;
            }
        }
    }

    /// Blends an opaque colour over `area`.
    pub fn blend(&mut self, area: Area, color: Rgb, alpha: u8) {
        let a = area.clip(self.bounds());
        if a.is_empty() || alpha == 0 {
            return;
        }
        for y in a.y0..a.y1 {
            let start = (y * self.width + a.x0) as usize * 4;
            let end = (y * self.width + a.x1) as usize * 4;
            for px in self.data[start..end].as_chunks_mut::<4>().0 {
                mix(px, color, alpha);
            }
        }
    }

    /// Draws a glyph with its cell at (`x`, `y`), inside `clip` only.
    pub fn glyph(&mut self, g: &Glyph, x: i32, y: i32, color: Rgb, clip: Area) {
        if g.is_empty() {
            return;
        }
        let (gx, gy) = (x + g.left, y + g.top);
        let a = Area::new(gx, gy, gx + g.width, gy + g.height)
            .clip(clip)
            .clip(self.bounds());
        if a.is_empty() {
            return;
        }
        let row_len = (a.x1 - a.x0) as usize;
        for py in a.y0..a.y1 {
            let src = ((py - gy) * g.width + (a.x0 - gx)) as usize;
            let dst = (py * self.width + a.x0) as usize * 4;
            let out = &mut self.data[dst..dst + row_len * 4];
            if g.color {
                let line = &g.data[src * 4..(src + row_len) * 4];
                for (px, s) in out
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(line.as_chunks::<4>().0)
                {
                    if s[3] == 0 {
                        continue;
                    }
                    let inv = 255 - u32::from(s[3]);
                    for c in 0..4 {
                        let d = u32::from(px[c]);
                        px[c] = (u32::from(s[c]) + div255(d * inv)).min(255) as u8;
                    }
                }
            } else {
                let line = &g.data[src..src + row_len];
                for (px, &cov) in out.as_chunks_mut::<4>().0.iter_mut().zip(line) {
                    if cov != 0 {
                        mix(px, color, cov);
                    }
                }
            }
        }
    }
}

#[inline]
fn div255(v: u32) -> u32 {
    (v + 128 + ((v + 128) >> 8)) >> 8
}

/// Source-over of an opaque colour with coverage onto a premultiplied
/// pixel.
#[inline]
fn mix(px: &mut [u8; 4], color: Rgb, cov: u8) {
    let c = u32::from(cov);
    let inv = 255 - c;
    px[0] = div255(u32::from(color.r) * c + u32::from(px[0]) * inv) as u8;
    px[1] = div255(u32::from(color.g) * c + u32::from(px[1]) * inv) as u8;
    px[2] = div255(u32::from(color.b) * c + u32::from(px[2]) * inv) as u8;
    px[3] = div255(255 * c + u32::from(px[3]) * inv) as u8;
}

/// A premultiplied pixel of `color` at `alpha`.
pub fn premultiplied(color: Rgb, alpha: u8) -> [u8; 4] {
    let a = u32::from(alpha);
    [
        div255(u32::from(color.r) * a) as u8,
        div255(u32::from(color.g) * a) as u8,
        div255(u32::from(color.b) * a) as u8,
        alpha,
    ]
}

/// Where the grid sits in the buffer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geometry {
    /// Top-left pixel of the first cell.
    pub x: i32,
    pub y: i32,
    pub cols: usize,
    pub rows: usize,
    pub cell: CellMetrics,
    /// Font size in device pixels.
    pub px: f32,
}

impl Geometry {
    pub fn row_area(&self, row: usize) -> Area {
        let y = self.y + row as i32 * self.cell.height;
        Area::new(
            self.x,
            y,
            self.x + self.cols as i32 * self.cell.width,
            y + self.cell.height,
        )
    }
}

/// How the cursor is drawn in this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorLook {
    /// Not at all (blink phase, hidden).
    Hidden,
    /// In its shape, filled.
    Solid,
    /// As an outline: the window has no focus.
    Hollow,
}

/// What is drawn besides the cells themselves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Decor {
    /// Alpha of the default background; other backgrounds are opaque.
    pub opacity: u8,
    pub cursor: CursorLook,
    /// Whether blinking text is in its visible phase.
    pub blink_on: bool,
    /// Link under the pointer, underlined.
    pub link: Option<(Point, Point)>,
    /// Current search match, highlighted.
    pub search: Option<(Point, Point)>,
}

impl Default for Decor {
    fn default() -> Self {
        Decor {
            opacity: 255,
            cursor: CursorLook::Solid,
            blink_on: true,
            link: None,
            search: None,
        }
    }
}

/// What a drawn row contained, for the caller's bookkeeping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RowInfo {
    /// Some cell has the blink attribute.
    pub blinking: bool,
}

fn style_of(flags: Flags) -> Style {
    Style {
        bold: flags.contains(Flags::BOLD),
        italic: flags.contains(Flags::ITALIC),
    }
}

/// Draws view row `row` of `term` completely: backgrounds, glyphs, lines
/// and the cursor if it is on this row.
pub fn draw_row(
    canvas: &mut Canvas<'_>,
    fonts: &mut Fonts,
    term: &Terminal,
    row: usize,
    geo: &Geometry,
    decor: &Decor,
) -> RowInfo {
    let mut cells: Vec<RenderCell<'_>> = Vec::with_capacity(geo.cols);
    term.render_line(row, &mut cells);
    let m = geo.cell;
    let area = geo.row_area(row);
    let y = area.y0;
    let default_bg = term.background();
    let line = term.view_point(row, 0).line;
    let in_range = |range: Option<(Point, Point)>, col: usize| {
        range.is_some_and(|(s, e)| contains(s, e, false, line, col))
    };
    let search_bg = term.palette().scheme().search_match;
    let mut info = RowInfo::default();

    // Backgrounds first, in runs of equal colour, so glyphs that reach
    // into a neighbouring cell (italics, wide symbols) are not cut off.
    let mut run_start = 0usize;
    let mut run_color: Option<[u8; 4]> = None;
    for (col, cell) in cells.iter().enumerate().take(geo.cols) {
        let bg = if in_range(decor.search, col) && !cell.selected {
            search_bg
        } else {
            cell.bg
        };
        let alpha = if bg == default_bg && !cell.selected {
            decor.opacity
        } else {
            255
        };
        let px = premultiplied(bg, alpha);
        if run_color != Some(px) {
            if let Some(c) = run_color {
                let x0 = geo.x + run_start as i32 * m.width;
                canvas.fill(Area::new(x0, y, geo.x + col as i32 * m.width, area.y1), c);
            }
            run_start = col;
            run_color = Some(px);
        }
    }
    if let Some(c) = run_color {
        let x0 = geo.x + run_start as i32 * m.width;
        canvas.fill(Area::new(x0, y, area.x1, area.y1), c);
    }

    for (col, cell) in cells.iter().enumerate().take(geo.cols) {
        let flags = cell.flags;
        if flags.contains(Flags::WIDE_SPACER) {
            continue;
        }
        let x = geo.x + col as i32 * m.width;
        let wide = flags.contains(Flags::WIDE);
        let span = if wide { 2 } else { 1 };
        if flags.contains(Flags::BLINK) {
            info.blinking = true;
        }
        let shown = !flags.contains(Flags::BLINK) || decor.blink_on;
        if shown && (cell.ch != ' ' || cell.cluster.is_some()) && !flags.contains(Flags::HIDDEN) {
            let g = fonts.glyph(geo.px, cell.ch, cell.cluster, style_of(flags), span);
            canvas.glyph(&g, x, y, cell.fg, area);
        }
        let cell_area = Area::new(x, y, x + m.width * i32::from(span), area.y1);
        let underline = if in_range(decor.link, col) && flags.underline() == Underline::None {
            Underline::Single
        } else {
            flags.underline()
        };
        if underline != Underline::None && shown {
            draw_underline(canvas, underline, cell_area, &m, cell.underline_color);
        }
        if flags.contains(Flags::STRIKE) && shown {
            let a = Area::new(
                cell_area.x0,
                y + m.strikeout,
                cell_area.x1,
                y + m.strikeout + m.stroke,
            );
            canvas.blend(a, cell.fg, 255);
        }
        if flags.contains(Flags::OVERLINE) && shown {
            canvas.blend(
                Area::new(cell_area.x0, y, cell_area.x1, y + m.stroke),
                cell.fg,
                255,
            );
        }
    }

    if decor.cursor != CursorLook::Hidden {
        if let Some(cur) = term.cursor().filter(|c| c.row == row && c.col < geo.cols) {
            let x = geo.x + cur.col as i32 * m.width;
            let span = if cur.wide { 2 } else { 1 };
            let a = Area::new(x, y, x + m.width * span, area.y1).clip(area);
            let color = term.palette().cursor();
            let thick = (2 * m.stroke).min(m.width).max(1);
            match (decor.cursor, cur.shape) {
                (CursorLook::Hollow, _) => {
                    let t = m.stroke;
                    canvas.blend(Area::new(a.x0, a.y0, a.x1, a.y0 + t), color, 255);
                    canvas.blend(Area::new(a.x0, a.y1 - t, a.x1, a.y1), color, 255);
                    canvas.blend(Area::new(a.x0, a.y0 + t, a.x0 + t, a.y1 - t), color, 255);
                    canvas.blend(Area::new(a.x1 - t, a.y0 + t, a.x1, a.y1 - t), color, 255);
                }
                (_, CursorShape::Block) => {
                    canvas.fill(a, premultiplied(color, 255));
                    if let Some(cell) = cells.get(cur.col) {
                        if (cell.ch != ' ' || cell.cluster.is_some())
                            && !cell.flags.contains(Flags::HIDDEN)
                        {
                            let g = fonts.glyph(
                                geo.px,
                                cell.ch,
                                cell.cluster,
                                style_of(cell.flags),
                                span as u8,
                            );
                            let text = term.palette().scheme().cursor_text;
                            canvas.glyph(&g, x, y, text, a);
                        }
                    }
                }
                (_, CursorShape::Underline) => {
                    canvas.blend(Area::new(a.x0, a.y1 - thick, a.x1, a.y1), color, 255);
                }
                (_, CursorShape::Bar) => {
                    canvas.blend(Area::new(a.x0, a.y0, a.x0 + thick, a.y1), color, 255);
                }
            }
        }
    }
    info
}

fn draw_underline(
    canvas: &mut Canvas<'_>,
    kind: Underline,
    cell: Area,
    m: &CellMetrics,
    color: Rgb,
) {
    let t = m.stroke;
    let top = cell.y0 + m.underline;
    let bottom_limit = cell.y1;
    match kind {
        Underline::None => {}
        Underline::Single => canvas.blend(Area::new(cell.x0, top, cell.x1, top + t), color, 255),
        Underline::Double => {
            // Two lines with a gap; pushed up when the cell is too short.
            let second = (top + 2 * t).min(bottom_limit - t);
            let first = (second - 2 * t).min(top);
            canvas.blend(Area::new(cell.x0, first, cell.x1, first + t), color, 255);
            canvas.blend(Area::new(cell.x0, second, cell.x1, second + t), color, 255);
        }
        Underline::Dotted => {
            // Dots as wide as the line is thick, evenly over the cell so
            // the pattern continues in the next cell.
            let w = cell.x1 - cell.x0;
            let n = (w / (2 * t)).max(1);
            for i in 0..n {
                let x = cell.x0 + i * w / n;
                canvas.blend(Area::new(x, top, x + t, top + t), color, 255);
            }
        }
        Underline::Dashed => {
            let w = cell.x1 - cell.x0;
            let half = (m.width / 2).max(1);
            let mut x = cell.x0;
            while x < cell.x0 + w {
                let dash = (half * 2 / 3).max(1);
                canvas.blend(
                    Area::new(x, top, (x + dash).min(cell.x1), top + t),
                    color,
                    255,
                );
                x += half;
            }
        }
        Underline::Curly => {
            // A sine wave with one period per cell, anti-aliased. It
            // lives between the baseline and the bottom of the cell and
            // flattens when that is not enough room.
            let lo = (cell.y0 + m.baseline + 1) as f32;
            let room = (bottom_limit as f32 - lo - t as f32).max(0.0);
            let amp = (t as f32 * 1.2).min(room / 2.0).max(0.0);
            let mid = lo + t as f32 / 2.0 + amp;
            let period = m.width as f32;
            let y0 = (mid - amp - t as f32).floor() as i32;
            let y1 = ((mid + amp + t as f32).ceil() as i32).min(bottom_limit);
            for x in cell.x0..cell.x1 {
                let phase = ((x - cell.x0) as f32 + 0.5) / period * std::f32::consts::TAU;
                let yc = mid + amp * phase.sin();
                for y in y0.max(lo as i32)..y1 {
                    let d = ((y as f32 + 0.5) - yc).abs();
                    let cov = (t as f32 / 2.0 + 0.5 - d).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        canvas.blend(Area::new(x, y, x + 1, y + 1), color, (cov * 255.0) as u8);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::font::{pixels, EMBEDDED_FAMILY};
    use pinkstar_term::{Config, Size};

    struct Rig {
        fonts: Fonts,
        term: Terminal,
        geo: Geometry,
        data: Vec<u8>,
        size: (i32, i32),
    }

    fn rig(cols: usize, rows: usize, scale: f32) -> Rig {
        let mut fonts = Fonts::new(EMBEDDED_FAMILY);
        let px = pixels(11.0, scale);
        let cell = fonts.metrics(px);
        let term = Terminal::new(Config::default(), Size::new(cols, rows));
        let geo = Geometry {
            x: 3,
            y: 2,
            cols,
            rows,
            cell,
            px,
        };
        let size = (cols as i32 * cell.width + 6, rows as i32 * cell.height + 4);
        Rig {
            fonts,
            term,
            geo,
            data: vec![0; (size.0 * size.1) as usize * 4],
            size,
        }
    }

    impl Rig {
        fn draw(&mut self, decor: &Decor) {
            let mut canvas = Canvas {
                data: &mut self.data,
                width: self.size.0,
                height: self.size.1,
            };
            for row in 0..self.geo.rows {
                draw_row(
                    &mut canvas,
                    &mut self.fonts,
                    &self.term,
                    row,
                    &self.geo,
                    decor,
                );
            }
        }

        fn px(&self, x: i32, y: i32) -> [u8; 4] {
            let i = (y * self.size.0 + x) as usize * 4;
            [
                self.data[i],
                self.data[i + 1],
                self.data[i + 2],
                self.data[i + 3],
            ]
        }

        /// Pixel inside cell (col, row) at an offset.
        fn cell_px(&self, col: i32, row: i32, dx: i32, dy: i32) -> [u8; 4] {
            self.px(
                self.geo.x + col * self.geo.cell.width + dx,
                self.geo.y + row * self.geo.cell.height + dy,
            )
        }

        fn count(&self, col: i32, row: i32, want: [u8; 4]) -> usize {
            let m = self.geo.cell;
            (0..m.height)
                .flat_map(|dy| (0..m.width).map(move |dx| (dx, dy)))
                .filter(|&(dx, dy)| self.cell_px(col, row, dx, dy) == want)
                .count()
        }
    }

    fn opaque(c: Rgb) -> [u8; 4] {
        [c.r, c.g, c.b, 255]
    }

    #[test]
    fn empty_rows_are_background_and_the_margin_is_untouched() {
        let mut r = rig(10, 3, 1.0);
        r.draw(&Decor {
            cursor: CursorLook::Hidden,
            ..Decor::default()
        });
        let bg = opaque(r.term.background());
        assert_eq!(r.cell_px(0, 0, 0, 0), bg);
        assert_eq!(
            r.cell_px(9, 2, r.geo.cell.width - 1, r.geo.cell.height - 1),
            bg
        );
        assert_eq!(r.px(0, 0), [0, 0, 0, 0]);
        assert_eq!(r.px(r.size.0 - 1, r.size.1 - 1), [0, 0, 0, 0]);
    }

    #[test]
    fn default_background_takes_the_opacity_but_colours_stay_opaque() {
        let mut r = rig(10, 2, 1.0);
        r.term.feed(b"\x1b[41m  \x1b[0m");
        r.draw(&Decor {
            opacity: 128,
            cursor: CursorLook::Hidden,
            ..Decor::default()
        });
        assert_eq!(r.cell_px(5, 0, 1, 1)[3], 128);
        assert_eq!(
            r.cell_px(5, 0, 1, 1),
            premultiplied(r.term.background(), 128)
        );
        assert_eq!(r.cell_px(0, 0, 1, 1)[3], 255);
    }

    #[test]
    fn text_is_drawn_in_the_foreground_colour() {
        let mut r = rig(10, 2, 2.0);
        r.term.feed(b"\x1b[38;2;10;200;30mM");
        r.draw(&Decor {
            cursor: CursorLook::Hidden,
            ..Decor::default()
        });
        assert!(r.count(0, 0, [10, 200, 30, 255]) > 20);
        assert_eq!(r.count(1, 0, [10, 200, 30, 255]), 0);
    }

    #[test]
    fn block_cursor_fills_its_cell_and_recolours_the_glyph() {
        let mut r = rig(10, 2, 1.5);
        r.term.feed(b"ab\x08");
        r.draw(&Decor::default());
        let cursor = opaque(r.term.palette().cursor());
        let m = r.geo.cell;
        let filled = r.count(1, 0, cursor);
        assert!(filled > (m.width * m.height / 2) as usize);
        // The letter is cut out of the block in the cursor text colour;
        // thin stems are anti-aliased, so count what is not pure cursor.
        assert!(
            (m.width * m.height) as usize - filled > 10,
            "the letter shows"
        );
        assert_eq!(r.count(0, 0, cursor), 0);
        // Hollow: only the outline.
        r.draw(&Decor {
            cursor: CursorLook::Hollow,
            ..Decor::default()
        });
        let outline = r.count(1, 0, cursor);
        assert!(outline >= (2 * m.width + 2 * m.height - 4) as usize * m.stroke as usize - 8);
        assert!(outline < (m.width * m.height / 2) as usize);
        r.draw(&Decor {
            cursor: CursorLook::Hidden,
            ..Decor::default()
        });
        assert_eq!(r.count(1, 0, cursor), 0);
    }

    #[test]
    fn bar_and_underline_cursors() {
        let mut r = rig(10, 2, 1.0);
        r.term.feed(b"\x1b[6 q");
        r.draw(&Decor::default());
        let cursor = opaque(r.term.palette().cursor());
        let m = r.geo.cell;
        assert_eq!(r.count(0, 0, cursor), (2 * m.stroke * m.height) as usize);
        r.term.feed(b"\x1b[4 q");
        r.draw(&Decor::default());
        assert_eq!(r.count(0, 0, cursor), (2 * m.stroke * m.width) as usize);
    }

    #[test]
    fn underline_styles_draw_below_the_baseline() {
        for (sgr, min) in [
            ("4", 1.0),
            ("4:2", 2.0),
            ("4:3", 0.8),
            ("4:4", 0.3),
            ("4:5", 0.4),
        ] {
            let mut r = rig(10, 2, 1.0);
            r.term
                .feed(format!("\x1b[{sgr};58;2;1;2;3m \x1b[0m").as_bytes());
            r.draw(&Decor {
                cursor: CursorLook::Hidden,
                ..Decor::default()
            });
            let m = r.geo.cell;
            let mut inked = 0;
            for dy in 0..m.height {
                for dx in 0..m.width {
                    if r.cell_px(0, 0, dx, dy) != opaque(r.term.background()) {
                        assert!(dy > m.baseline, "SGR {sgr} draws at row {dy}");
                        inked += 1;
                    }
                }
            }
            assert!(
                inked as f32 >= min * m.width as f32,
                "SGR {sgr}: {inked} pixels"
            );
            assert_eq!(
                r.count(1, 0, opaque(r.term.background())),
                (m.width * m.height) as usize
            );
        }
    }

    #[test]
    fn hovered_links_and_search_matches_are_marked() {
        let mut r = rig(10, 2, 1.0);
        r.term.feed(b"abcdef");
        let line = r.term.view_point(0, 0).line;
        let range = Some((Point { line, col: 1 }, Point { line, col: 2 }));
        r.draw(&Decor {
            link: range,
            cursor: CursorLook::Hidden,
            ..Decor::default()
        });
        let m = r.geo.cell;
        let fg = opaque(r.term.palette().foreground());
        assert_eq!(r.cell_px(1, 0, 0, m.underline), fg);
        assert_eq!(r.cell_px(2, 0, m.width - 1, m.underline), fg);
        assert_ne!(r.cell_px(3, 0, 0, m.underline), fg);
        r.draw(&Decor {
            search: range,
            cursor: CursorLook::Hidden,
            ..Decor::default()
        });
        let hit = opaque(r.term.palette().scheme().search_match);
        assert_eq!(r.cell_px(1, 0, 0, 0), hit);
        assert_ne!(r.cell_px(0, 0, 0, 0), hit);
    }

    #[test]
    fn box_drawing_rows_join_without_gaps() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let mut r = rig(6, 3, scale);
            r.term.feed("┌──┐\r\n│  │\r\n└──┘".as_bytes());
            r.draw(&Decor {
                cursor: CursorLook::Hidden,
                ..Decor::default()
            });
            let fg = opaque(r.term.palette().foreground());
            let m = r.geo.cell;
            // The top line runs unbroken from the first corner to the last.
            let y = (0..m.height)
                .find(|&dy| r.cell_px(1, 0, 0, dy) == fg)
                .unwrap();
            let from = r.geo.x + m.width / 2 + 1;
            let to = r.geo.x + 3 * m.width + m.width / 2 - 1;
            for x in from..to {
                assert_eq!(r.px(x, r.geo.y + y), fg, "gap at x={x}, scale {scale}");
            }
            // The left line runs unbroken through all three rows.
            let x = (0..m.width)
                .find(|&dx| r.cell_px(0, 1, dx, 0) == fg)
                .unwrap();
            for py in (r.geo.y + m.height / 2 + 1)..(r.geo.y + 2 * m.height + m.height / 2 - 1) {
                assert_eq!(r.px(r.geo.x + x, py), fg, "gap at y={py}, scale {scale}");
            }
        }
    }

    #[test]
    fn blinking_text_is_reported_and_hidden_in_the_off_phase() {
        let mut r = rig(6, 2, 1.0);
        r.term.feed(b"\x1b[5mM");
        let mut canvas = Canvas {
            data: &mut r.data,
            width: r.size.0,
            height: r.size.1,
        };
        let decor = Decor {
            blink_on: false,
            cursor: CursorLook::Hidden,
            ..Decor::default()
        };
        let info = draw_row(&mut canvas, &mut r.fonts, &r.term, 0, &r.geo, &decor);
        assert!(info.blinking);
        let m = r.geo.cell;
        assert_eq!(
            r.count(0, 0, opaque(r.term.background())),
            (m.width * m.height) as usize
        );
    }

    #[test]
    fn selection_is_opaque_even_with_a_translucent_background() {
        let mut r = rig(6, 2, 1.0);
        r.term.feed(b"abc");
        r.term
            .selection_start(0, 0, pinkstar_term::SelectionKind::Simple);
        r.term.selection_update(0, 1);
        r.draw(&Decor {
            opacity: 100,
            cursor: CursorLook::Hidden,
            ..Decor::default()
        });
        assert_eq!(
            r.cell_px(0, 0, 0, 0),
            opaque(r.term.palette().scheme().selection_background)
        );
        assert_eq!(r.cell_px(4, 0, 0, 0)[3], 100);
    }
}
