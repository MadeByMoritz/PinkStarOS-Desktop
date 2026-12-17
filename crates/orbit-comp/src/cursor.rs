// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Pointer images: Xcursor themes with a built-in plastic arrow as fallback.

use std::collections::HashMap;

use crate::deco::paint;
use crate::deco::theme::colors;
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::memory::MemoryRenderBuffer;
use smithay::input::pointer::CursorIcon;
use smithay::utils::{Logical, Point, Transform};
use tracing::{debug, info};

use crate::config::CursorConfig;
use crate::decoration::pixmap_to_buffer_scaled;

/// A ready to draw cursor image.
#[derive(Clone)]
pub struct CursorImage {
    pub buffer: MemoryRenderBuffer,
    pub hotspot: Point<i32, Logical>,
}

/// Cursor theme of the distribution, used when nothing else is configured.
pub const DEFAULT_THEME: &str = "PinkStarOS";

pub struct CursorManager {
    theme: Option<xcursor::CursorTheme>,
    theme_name: String,
    size: u32,
    cache: HashMap<(CursorIcon, i32), CursorImage>,
}

impl CursorManager {
    pub fn new(config: &CursorConfig) -> Self {
        let name = if config.theme.is_empty() {
            std::env::var("XCURSOR_THEME")
                .ok()
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| DEFAULT_THEME.to_owned())
        } else {
            config.theme.clone()
        };
        let theme = (!name.is_empty()).then(|| {
            info!(theme = %name, "cursor theme");
            xcursor::CursorTheme::load(&name)
        });
        Self {
            theme,
            theme_name: name,
            size: config.size,
            cache: HashMap::new(),
        }
    }

    /// Name of the theme handed to started programs.
    pub fn theme_name(&self) -> &str {
        &self.theme_name
    }

    /// Image for a cursor shape at an integer buffer scale.
    pub fn image(&mut self, icon: CursorIcon, scale: i32) -> CursorImage {
        let scale = scale.clamp(1, 4);
        if let Some(image) = self.cache.get(&(icon, scale)) {
            return image.clone();
        }
        let image = self
            .load_themed(icon, scale)
            .or_else(|| {
                (icon != CursorIcon::Default)
                    .then(|| self.load_themed(CursorIcon::Default, scale))
                    .flatten()
            })
            .unwrap_or_else(|| builtin_arrow(self.size, scale));
        self.cache.insert((icon, scale), image.clone());
        image
    }

    fn load_themed(&self, icon: CursorIcon, scale: i32) -> Option<CursorImage> {
        let theme = self.theme.as_ref()?;
        let path = std::iter::once(icon.name())
            .chain(icon.alt_names().iter().copied())
            .find_map(|name| theme.load_icon(name))?;
        let data = std::fs::read(&path).ok()?;
        let images = xcursor::parser::parse_xcursor(&data)?;
        let want = self.size * scale as u32;
        let nearest = images
            .iter()
            .min_by_key(|img| (img.size as i64 - i64::from(want)).abs())?
            .size;
        // Animated cursors would need a timer; the first frame keeps the
        // compositor free of wake-ups while idle.
        let image = images.iter().find(|img| img.size == nearest)?;
        debug!(icon = icon.name(), size = image.size, "loaded cursor");
        Some(CursorImage {
            buffer: MemoryRenderBuffer::from_slice(
                &image.pixels_rgba,
                Fourcc::Argb8888,
                (image.width as i32, image.height as i32),
                scale,
                Transform::Normal,
                None,
            ),
            hotspot: Point::from((image.xhot as i32 / scale, image.yhot as i32 / scale)),
        })
    }
}

/// The built-in arrow: white glass with an ink outline.
pub fn builtin_arrow(size: u32, scale: i32) -> CursorImage {
    // The outline is designed on a 24 px grid.
    let unit = size as f32 / 24.0;
    let dim = (size as f32 * scale as f32).ceil() as i32;
    let pts = [
        (1.5, 1.5),
        (1.5, 18.5),
        (5.8, 14.6),
        (8.9, 21.5),
        (12.0, 20.2),
        (9.0, 13.5),
        (14.6, 13.5),
    ];
    let buffer = paint::pixmap_for(dim, dim, 1.0).and_then(|mut pixmap| {
        let mut pb = tiny_skia::PathBuilder::new();
        pb.move_to(pts[0].0 * unit, pts[0].1 * unit);
        for (x, y) in &pts[1..] {
            pb.line_to(x * unit, y * unit);
        }
        pb.close();
        let path = pb.finish()?;
        let s = scale as f32;
        paint::fill_path_vgradient(
            &mut pixmap,
            &path,
            0.0,
            21.5 * unit,
            &[(0.0, colors::WHITE), (1.0, colors::LIGHT_GRAY)],
            s,
        );
        paint::stroke_path(&mut pixmap, &path, colors::INK, 1.2 * unit, s);
        Some(pixmap_to_buffer_scaled(&pixmap, scale, false))
    });
    let buffer = buffer.unwrap_or_else(|| {
        MemoryRenderBuffer::from_slice(
            &[0, 0, 0, 0],
            Fourcc::Abgr8888,
            (1, 1),
            1,
            Transform::Normal,
            None,
        )
    });
    CursorImage {
        buffer,
        hotspot: Point::from(((1.5 * unit) as i32, (1.5 * unit) as i32)),
    }
}

#[cfg(test)]
mod shape_tests {
    use super::*;

    /// Every shape of wp-cursor-shape-v1 must exist in the PinkStarOS
    /// theme under its CSS name or one of the alternative names the
    /// compositor tries (`CursorIcon::alt_names`).
    #[test]
    fn every_cursor_shape_is_in_the_theme() {
        let manifest = include_str!("../../../assets/cursors/cursors.toml");
        let doc: toml::Table = toml::from_str(manifest).unwrap_or_default();
        let mut names: Vec<String> = Vec::new();
        for cursor in doc
            .get("cursor")
            .and_then(|c| c.as_array())
            .into_iter()
            .flatten()
        {
            if let Some(name) = cursor.get("name").and_then(|n| n.as_str()) {
                names.push(name.to_owned());
            }
            for alias in cursor
                .get("aliases")
                .and_then(|a| a.as_array())
                .into_iter()
                .flatten()
            {
                if let Some(a) = alias.as_str() {
                    names.push(a.to_owned());
                }
            }
        }
        assert!(names.len() > 30, "manifest not read");
        let shapes = [
            "default",
            "context-menu",
            "help",
            "pointer",
            "progress",
            "wait",
            "cell",
            "crosshair",
            "text",
            "vertical-text",
            "alias",
            "copy",
            "move",
            "no-drop",
            "not-allowed",
            "grab",
            "grabbing",
            "e-resize",
            "n-resize",
            "ne-resize",
            "nw-resize",
            "s-resize",
            "se-resize",
            "sw-resize",
            "w-resize",
            "ew-resize",
            "ns-resize",
            "nesw-resize",
            "nwse-resize",
            "col-resize",
            "row-resize",
            "all-scroll",
            "zoom-in",
            "zoom-out",
        ];
        let mut missing = Vec::new();
        for shape in shapes {
            let Ok(icon) = shape.parse::<CursorIcon>() else {
                missing.push(format!("{shape} (unknown)"));
                continue;
            };
            let found = std::iter::once(icon.name())
                .chain(icon.alt_names().iter().copied())
                .any(|n| names.iter().any(|m| m == n));
            if !found {
                missing.push(shape.to_owned());
            }
        }
        assert!(missing.is_empty(), "not in the theme: {missing:?}");
    }
}
