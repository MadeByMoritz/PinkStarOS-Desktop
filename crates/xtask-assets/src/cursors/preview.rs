// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Contact sheets for reviewing the rendered cursors.

use std::path::Path;

use resvg::tiny_skia::Pixmap;

use super::render::{RenderedCursor, SizedImages};
use crate::sheet::{self, Item, DARK, LIGHT};
use crate::{raster, Result};

/// The smallest size is repeated enlarged by this factor, nearest neighbour
/// and in a dashed frame, to judge its pixels.
const ZOOM: u32 = 3;
const COLUMNS: usize = 3;

fn first_frame(sized: &SizedImages) -> Option<(&Pixmap, (u32, u32))> {
    sized.frames.first().map(|frame| (frame, sized.hotspot))
}

fn items(cursor: &RenderedCursor) -> Vec<Item<'_>> {
    let item = |(image, hotspot), zoom| Item {
        image,
        hotspot: Some(hotspot),
        zoom,
    };
    let mut items: Vec<Item<'_>> = cursor
        .sizes
        .iter()
        .filter_map(first_frame)
        .map(|frame| item(frame, 1))
        .collect();
    if let Some(frame) = cursor
        .sizes
        .iter()
        .min_by_key(|s| s.size)
        .and_then(first_frame)
    {
        items.push(item(frame, ZOOM));
    }
    items
}

/// Every cursor at all sizes, on a light and a dark background, with ticks
/// at the hotspot row and column, followed by the smallest size enlarged in
/// a dashed frame.
pub fn contact_sheet(cursors: &[RenderedCursor], path: &Path) -> Result<()> {
    let tiles: Vec<Vec<Item<'_>>> = cursors.iter().map(items).collect();
    raster::write_png(&sheet::grid(&tiles, COLUMNS)?, path)
}

/// All frames of the animated cursors, each size on a light and a dark row.
pub fn frame_sheet(cursors: &[RenderedCursor], path: &Path) -> Result<()> {
    let rows: Vec<(Vec<Item<'_>>, _)> = cursors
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
        .map(|(sized, background)| {
            let items = sized
                .frames
                .iter()
                .map(|image| Item {
                    image,
                    hotspot: Some(sized.hotspot),
                    zoom: 1,
                })
                .collect();
            (items, background)
        })
        .collect();
    raster::write_png(&sheet::rows(&rows)?, path)
}
