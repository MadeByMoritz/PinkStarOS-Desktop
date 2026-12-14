// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Contact sheets: rows of images on light and dark backgrounds.

use resvg::tiny_skia::Pixmap;

use crate::raster::{self, Rgba};
use crate::{Error, Result};

pub const LIGHT: Rgba = Rgba::opaque(0xf4, 0xf1, 0xf2);
pub const DARK: Rgba = Rgba::opaque(0x22, 0x1e, 0x24);
const RULE: Rgba = Rgba::opaque(0x8a, 0x84, 0x88);
const MARK: Rgba = Rgba::opaque(0x00, 0xa8, 0xe8);
const PAD: u32 = 12;
const GAP: u32 = 14;
/// Room for the hotspot ticks above and left of each image.
const TICK_ROOM: u32 = 6;

/// One image placed in a panel.
pub struct Item<'a> {
    pub image: &'a Pixmap,
    /// Marked by ticks at its row and column when set.
    pub hotspot: Option<(u32, u32)>,
    /// Nearest-neighbour enlargement; enlarged items get a dashed frame.
    pub zoom: u32,
}

impl<'a> Item<'a> {
    pub fn new(image: &'a Pixmap) -> Self {
        Self {
            image,
            hotspot: None,
            zoom: 1,
        }
    }

    fn width(&self) -> u32 {
        self.image.width() * self.zoom
    }

    fn height(&self) -> u32 {
        self.image.height() * self.zoom
    }
}

fn panel_size(items: &[Item<'_>]) -> (u32, u32) {
    let width = PAD
        + items
            .iter()
            .map(|i| TICK_ROOM + i.width() + GAP)
            .sum::<u32>();
    let height = 2 * PAD + TICK_ROOM + items.iter().map(Item::height).max().unwrap_or(0);
    (width, height)
}

/// Draws the items in a row, aligned at the top, on a background.
fn draw_panel(sheet: &mut Pixmap, items: &[Item<'_>], x: i32, y: i32, background: Rgba) {
    let (width, height) = panel_size(items);
    raster::fill_rect(sheet, x, y, width, height, background);
    let top = y + (PAD + TICK_ROOM) as i32;
    let mut left = x + PAD as i32;
    for item in items {
        left += TICK_ROOM as i32;
        raster::blit(sheet, item.image, left, top, item.zoom);
        let zoom = item.zoom as i32;
        if let Some((hx, hy)) = item.hotspot {
            let hot_x = left + hx as i32 * zoom;
            let hot_y = top + hy as i32 * zoom;
            raster::fill_rect(sheet, hot_x, top - 5, item.zoom, 3, MARK);
            raster::fill_rect(sheet, left - 5, hot_y, 3, item.zoom, MARK);
            if item.zoom > 1 {
                let size = item.zoom + 2;
                raster::fill_rect(sheet, hot_x - 1, hot_y - 1, size, 1, MARK);
                raster::fill_rect(sheet, hot_x - 1, hot_y + zoom, size, 1, MARK);
                raster::fill_rect(sheet, hot_x - 1, hot_y, 1, item.zoom, MARK);
                raster::fill_rect(sheet, hot_x + zoom, hot_y, 1, item.zoom, MARK);
            }
        }
        if item.zoom > 1 {
            // A dashed frame sets the enlarged copy apart from the real sizes.
            let frame_x = left - TICK_ROOM as i32 - 3;
            let frame_y = top - TICK_ROOM as i32 - 3;
            let frame_w = item.width() + TICK_ROOM + 6;
            let frame_h = item.height() + TICK_ROOM + 6;
            dashed_frame(sheet, frame_x, frame_y, frame_w, frame_h);
        }
        left += (item.width() + GAP) as i32;
    }
}

/// A 1 px dashed rectangle outline.
fn dashed_frame(sheet: &mut Pixmap, x: i32, y: i32, width: u32, height: u32) {
    for i in (0..width).step_by(4) {
        let len = 2.min(width - i);
        raster::fill_rect(sheet, x + i as i32, y, len, 1, RULE);
        raster::fill_rect(sheet, x + i as i32, y + height as i32 - 1, len, 1, RULE);
    }
    for i in (0..height).step_by(4) {
        let len = 2.min(height - i);
        raster::fill_rect(sheet, x, y + i as i32, 1, len, RULE);
        raster::fill_rect(sheet, x + width as i32 - 1, y + i as i32, 1, len, RULE);
    }
}

fn new_sheet(width: u32, height: u32) -> Result<Pixmap> {
    let mut sheet = Pixmap::new(width.max(1), height.max(1))
        .ok_or_else(|| Error::new(format!("cannot allocate a {width}x{height} preview")))?;
    raster::fill_rect(&mut sheet, 0, 0, width, height, RULE);
    Ok(sheet)
}

/// Lays out one tile per entry in `columns` columns; each tile shows its
/// items once on a light and once on a dark background.
pub fn grid(tiles: &[Vec<Item<'_>>], columns: usize) -> Result<Pixmap> {
    let columns = columns.max(1);
    let (panel_width, panel_height) = tiles
        .iter()
        .map(|items| panel_size(items))
        .fold((0, 0), |(w, h), (pw, ph)| (w.max(pw), h.max(ph)));
    let tile_width = 2 * panel_width + 1;
    let rows = tiles.len().div_ceil(columns) as u32;
    let width = columns.min(tiles.len()) as u32 * (tile_width + 2);
    let height = rows * (panel_height + 2);
    let mut sheet = new_sheet(width, height)?;
    for (index, items) in tiles.iter().enumerate() {
        let x = ((index % columns) as u32 * (tile_width + 2)) as i32;
        let y = ((index / columns) as u32 * (panel_height + 2)) as i32;
        let dark_x = x + panel_width as i32 + 1;
        // Pad short panels to the common size before drawing on them.
        raster::fill_rect(&mut sheet, x, y, panel_width, panel_height, LIGHT);
        raster::fill_rect(&mut sheet, dark_x, y, panel_width, panel_height, DARK);
        draw_panel(&mut sheet, items, x, y, LIGHT);
        draw_panel(&mut sheet, items, dark_x, y, DARK);
    }
    Ok(sheet)
}

/// Stacks rows of items, each on its own background.
pub fn rows(rows: &[(Vec<Item<'_>>, Rgba)]) -> Result<Pixmap> {
    let width = rows
        .iter()
        .map(|(items, _)| panel_size(items).0)
        .max()
        .unwrap_or(0);
    let height: u32 = rows.iter().map(|(items, _)| panel_size(items).1 + 1).sum();
    let mut sheet = new_sheet(width, height)?;
    let mut y = 0;
    for (items, background) in rows {
        let (_, row_height) = panel_size(items);
        raster::fill_rect(&mut sheet, 0, y, width, row_height, *background);
        draw_panel(&mut sheet, items, 0, y, *background);
        y += row_height as i32 + 1;
    }
    Ok(sheet)
}
