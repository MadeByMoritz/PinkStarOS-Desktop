// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! SVG icons, parsed once and rasterised once per device size.

use std::collections::HashMap;

use tiny_skia::{Pixmap, Transform};

/// Icons that ship with the kit, by name.
const BUILTIN: &[(&str, &str)] = &[
    ("star", include_str!("../icons/star.svg")),
    ("folder", include_str!("../icons/folder.svg")),
    ("file", include_str!("../icons/file.svg")),
    ("image", include_str!("../icons/image.svg")),
    ("terminal", include_str!("../icons/terminal.svg")),
    ("home", include_str!("../icons/home.svg")),
    ("trash", include_str!("../icons/trash.svg")),
    ("settings", include_str!("../icons/settings.svg")),
    ("search", include_str!("../icons/search.svg")),
    ("info", include_str!("../icons/info.svg")),
    ("warning", include_str!("../icons/warning.svg")),
    ("error", include_str!("../icons/error.svg")),
];

/// Names of the built-in icons.
pub fn builtin_names() -> impl Iterator<Item = &'static str> {
    BUILTIN.iter().map(|(name, _)| *name)
}

/// Parsed SVG trees and their rasterisations.
#[derive(Default)]
pub struct IconCache {
    sources: HashMap<String, String>,
    trees: HashMap<String, Option<resvg::usvg::Tree>>,
    raster: HashMap<(String, u32), Option<Pixmap>>,
}

impl IconCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add or replace an icon from SVG source, for app specific icons.
    pub fn register(&mut self, name: &str, svg: &str) {
        self.sources.insert(name.to_owned(), svg.to_owned());
        self.trees.remove(name);
        self.raster.retain(|(n, _), _| n != name);
    }

    fn source(&self, name: &str) -> Option<&str> {
        self.sources.get(name).map(String::as_str).or_else(|| {
            BUILTIN
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, svg)| *svg)
        })
    }

    /// Whether an icon of that name exists.
    pub fn contains(&self, name: &str) -> bool {
        self.source(name).is_some()
    }

    /// The icon rasterised into a square of `size` device pixels, or `None`
    /// for unknown names and broken SVGs.
    pub fn get(&mut self, name: &str, size: u32) -> Option<&Pixmap> {
        let key = (name.to_owned(), size);
        if !self.raster.contains_key(&key) {
            let pixmap = self.rasterise(name, size);
            self.raster.insert(key.clone(), pixmap);
        }
        self.raster.get(&key).and_then(Option::as_ref)
    }

    fn rasterise(&mut self, name: &str, size: u32) -> Option<Pixmap> {
        if !self.trees.contains_key(name) {
            let tree = self.source(name).and_then(|svg| {
                resvg::usvg::Tree::from_str(
                    svg,
                    &resvg::usvg::Options::default(),
                    &resvg::usvg::Resolvers::default(),
                )
                .ok()
            });
            self.trees.insert(name.to_owned(), tree);
        }
        let tree = self.trees.get(name)?.as_ref()?;
        let mut pixmap = Pixmap::new(size.clamp(1, 1024), size.clamp(1, 1024))?;
        let view = tree.size();
        let s = size as f32 / view.width().max(view.height());
        let dx = (size as f32 - view.width() * s) / 2.0;
        let dy = (size as f32 - view.height() * s) / 2.0;
        resvg::render(
            tree,
            Transform::from_row(s, 0.0, 0.0, s, dx, dy),
            &mut pixmap.as_mut(),
        );
        Some(pixmap)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_builtin_icon_renders_with_ink() {
        let mut cache = IconCache::new();
        for name in builtin_names() {
            for size in [16, 24, 48] {
                let Some(p) = cache.get(name, size) else {
                    panic!("{name} at {size} did not render");
                };
                assert_eq!((p.width(), p.height()), (size, size));
                let opaque = p.pixels().iter().filter(|c| c.alpha() > 200).count();
                assert!(
                    opaque as u32 > size * size / 8,
                    "{name} at {size} is too empty"
                );
            }
        }
    }

    #[test]
    fn unknown_and_broken_icons_are_none() {
        let mut cache = IconCache::new();
        assert!(cache.get("gibt-es-nicht", 16).is_none());
        cache.register("kaputt", "<svg");
        assert!(cache.contains("kaputt"));
        assert!(cache.get("kaputt", 16).is_none());
    }

    #[test]
    fn registered_icons_replace_cached_rasters() {
        let mut cache = IconCache::new();
        let red = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 4 4"><rect width="4" height="4" fill="#f00"/></svg>"##;
        let blue = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 4 4"><rect width="4" height="4" fill="#00f"/></svg>"##;
        cache.register("x", red);
        assert_eq!(
            cache
                .get("x", 8)
                .and_then(|p| p.pixel(4, 4))
                .map(|c| c.red()),
            Some(255)
        );
        cache.register("x", blue);
        assert_eq!(
            cache
                .get("x", 8)
                .and_then(|p| p.pixel(4, 4))
                .map(|c| c.blue()),
            Some(255)
        );
    }
}
