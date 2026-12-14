// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Contact sheets for reviewing the rendered cursors.

use std::path::Path;

use resvg::tiny_skia::Pixmap;

use super::render::{RenderedCursor, SizedImages};
use crate::raster::{self, Rgba};
use crate::{Error, Result};

const LIGHT: Rgba = Rgba::opaque(0xf4, 0xf1, 0xf2);
const DARK: Rgba = Rgba::opaque(0x22, 0x1e, 0x24);
const RULE: Rgba = Rgba::opaque(0x8a, 0x84, 0x88);
const MARK: Rgba = Rgba::opaque(0x00, 0xa8, 0xe8);
const PAD: u32 = 12;
const GAP: u32 = 14;
/// Room for the hotspot ticks above and left of each image.
const TICK_ROOM: u32 = 6;
/// Sizes shown at 1:1 in the contact sheet.
const SHEET_SIZES: [u32; 5] = [24, 32, 48, 64, 96];
/// The smallest size is repeated enlarged by this factor, nearest neighbour
/// and in a dashed frame, to judge its pixels.
const ZOOM: u32 = 3;
const COLUMNS: usize = 3;

/// One image placed in a panel.
struct Item<'a> {
    image: &'a Pixmap,
    hotspot: (u32, u32),
    zoom: u32,
}

impl Item<'_> {
    fn width(&self) -> u32 {
        self.image.width() * self.zoom
    }

    fn height(&self) -> u32 {
        self.image.height() * self.zoom
    }
}

fn first_frame(sized: &SizedImages) -> Option<(&Pixmap, (u32, u32))> {
    sized.frames.first().map(|frame| (frame, sized.hotspot))
}

fn items(cursor: &RenderedCursor) -> Vec<Item<'_>> {
    let mut items: Vec<Item<'_>> = cursor
        .sizes
        .iter()
        .filter(|sized| SHEET_SIZES.contains(&sized.size))
        .filter_map(first_frame)
        .map(|(image, hotspot)| Item {
            image,
            hotspot,
            zoom: 1,
        })
        .collect();
    if let Some((image, hotspot)) = cursor
        .sizes
        .iter()
        .min_by_key(|s| s.size)
        .and_then(first_frame)
    {
        items.push(Item {
            image,
            hotspot,
            zoom: ZOOM,
        });
    }
    items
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

/// Draws the items in a row on a background with hotspot ticks.
fn draw_panel(sheet: &mut Pixmap, items: &[Item<'_>], x: i32, y: i32, background: Rgba) {
    let (width, height) = panel_size(items);
    raster::fill_rect(sheet, x, y, width, height, background);
    let top = y + (PAD + TICK_ROOM) as i32;
    let mut left = x + PAD as i32;
    for item in items {
        left += TICK_ROOM as i32;
        raster::blit(sheet, item.image, left, top, item.zoom);
        let zoom = item.zoom as i32;
        let hot_x = left + item.hotspot.0 as i32 * zoom;
        let hot_y = top + item.hotspot.1 as i32 * zoom;
        raster::fill_rect(sheet, hot_x, top - 5, item.zoom, 3, MARK);
        raster::fill_rect(sheet, left - 5, hot_y, 3, item.zoom, MARK);
        if item.zoom > 1 {
            let size = item.zoom + 2;
            raster::fill_rect(sheet, hot_x - 1, hot_y - 1, size, 1, MARK);
            raster::fill_rect(sheet, hot_x - 1, hot_y + zoom, size, 1, MARK);
            raster::fill_rect(sheet, hot_x - 1, hot_y, 1, item.zoom, MARK);
            raster::fill_rect(sheet, hot_x + zoom, hot_y, 1, item.zoom, MARK);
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

/// Every cursor at all sizes, on a light and a dark background, with ticks
/// at the hotspot row and column, followed by the smallest size enlarged in
/// a dashed frame.
pub fn contact_sheet(cursors: &[RenderedCursor], path: &Path) -> Result<()> {
    let tiles: Vec<Vec<Item<'_>>> = cursors.iter().map(items).collect();
    let (panel_width, panel_height) = tiles
        .iter()
        .map(|items| panel_size(items))
        .fold((0, 0), |(w, h), (pw, ph)| (w.max(pw), h.max(ph)));
    let tile_width = 2 * panel_width + 1;
    let rows = tiles.len().div_ceil(COLUMNS) as u32;
    let width = COLUMNS as u32 * (tile_width + 2);
    let height = rows * (panel_height + 2);
    let mut sheet = new_sheet(width, height)?;
    for (index, items) in tiles.iter().enumerate() {
        let x = ((index % COLUMNS) as u32 * (tile_width + 2)) as i32;
        let y = ((index / COLUMNS) as u32 * (panel_height + 2)) as i32;
        // Pad short panels to the common size before drawing on them.
        raster::fill_rect(&mut sheet, x, y, panel_width, panel_height, LIGHT);
        raster::fill_rect(
            &mut sheet,
            x + panel_width as i32 + 1,
            y,
            panel_width,
            panel_height,
            DARK,
        );
        draw_panel(&mut sheet, items, x, y, LIGHT);
        draw_panel(&mut sheet, items, x + panel_width as i32 + 1, y, DARK);
    }
    raster::write_png(&sheet, path)
}

/// All frames of the animated cursors, each size on a light and a dark row.
pub fn frame_sheet(cursors: &[RenderedCursor], path: &Path) -> Result<()> {
    let rows: Vec<(&SizedImages, Rgba)> = cursors
        .iter()
        .filter(|cursor| cursor.delay > 0)
        .flat_map(|cursor| {
            cursor
                .sizes
                .iter()
                .filter(|sized| sized.size == 24 || sized.size == 48)
                .rev()
                .flat_map(|sized| [(sized, LIGHT), (sized, DARK)])
        })
        .collect();
    let row_size = |sized: &SizedImages| {
        let items: Vec<Item<'_>> = sized
            .frames
            .iter()
            .map(|image| Item {
                image,
                hotspot: sized.hotspot,
                zoom: 1,
            })
            .collect();
        panel_size(&items)
    };
    let width = rows
        .iter()
        .map(|(sized, _)| row_size(sized).0)
        .max()
        .unwrap_or(0);
    let height: u32 = rows.iter().map(|(sized, _)| row_size(sized).1 + 1).sum();
    let mut sheet = new_sheet(width, height)?;
    let mut y = 0;
    for (sized, background) in rows {
        let items: Vec<Item<'_>> = sized
            .frames
            .iter()
            .map(|image| Item {
                image,
                hotspot: sized.hotspot,
                zoom: 1,
            })
            .collect();
        let (_, row_height) = panel_size(&items);
        raster::fill_rect(&mut sheet, 0, y, width, row_height, background);
        draw_panel(&mut sheet, &items, 0, y, background);
        y += row_height as i32 + 1;
    }
    raster::write_png(&sheet, path)
}
