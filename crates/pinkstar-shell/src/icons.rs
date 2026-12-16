// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Finding icons for programs and windows.
//!
//! The PinkStarOS theme comes first, through the kit's own icon cache, so
//! programs get the matching look. Icons only other themes or
//! `/usr/share/pixmaps` have, and absolute paths from desktop files, are
//! found with `pinkstar-xdg` and decoded once; the results are cached so
//! opening the start menu never touches the disk.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use pinkstar_kit::icons::IconCache;
use pinkstar_kit::tiny_skia::Pixmap;
use pinkstar_xdg::{BaseDirs, DesktopEntry, IconLookup};

use crate::ui::common::IconRef;

/// Generic icon for programs without one.
pub const FALLBACK_APP: &str = "application-x-executable";

pub struct IconResolver {
    theme: IconCache,
    lookup: IconLookup,
    cache: HashMap<String, IconRef>,
}

/// Decode a PNG file into a premultiplied pixmap.
pub fn load_png(path: &Path) -> Option<Pixmap> {
    let file = std::fs::File::open(path).ok()?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let px = (info.width as usize) * (info.height as usize);
    let src = buf.get(..info.buffer_size())?;
    let mut rgba = Vec::with_capacity(px * 4);
    match info.color_type {
        png::ColorType::Rgba => rgba.extend_from_slice(src),
        png::ColorType::Rgb => src
            .as_chunks::<3>()
            .0
            .iter()
            .for_each(|c| rgba.extend_from_slice(&[c[0], c[1], c[2], 255])),
        png::ColorType::GrayscaleAlpha => src
            .as_chunks::<2>()
            .0
            .iter()
            .for_each(|c| rgba.extend_from_slice(&[c[0], c[0], c[0], c[1]])),
        png::ColorType::Grayscale => src
            .iter()
            .for_each(|&g| rgba.extend_from_slice(&[g, g, g, 255])),
        png::ColorType::Indexed => return None,
    }
    for c in rgba.as_chunks_mut::<4>().0 {
        let a = u16::from(c[3]);
        for v in &mut c[..3] {
            *v = ((u16::from(*v) * a + 127) / 255) as u8;
        }
    }
    let size = pinkstar_kit::tiny_skia::IntSize::from_wh(info.width, info.height)?;
    Pixmap::from_vec(rgba, size)
}

impl IconResolver {
    pub fn new(base: &BaseDirs) -> Self {
        Self {
            theme: IconCache::new(),
            lookup: IconLookup::new(base, pinkstar_kit::icons::DEFAULT_THEME),
            cache: HashMap::new(),
        }
    }

    /// The icon for an `Icon` value of a desktop file (name or path).
    pub fn resolve(&mut self, name: Option<&str>) -> IconRef {
        let Some(name) = name.map(str::trim).filter(|n| !n.is_empty()) else {
            return IconRef::named(FALLBACK_APP);
        };
        if let Some(hit) = self.cache.get(name) {
            return hit.clone();
        }
        let icon = self
            .find(name)
            .unwrap_or_else(|| IconRef::named(FALLBACK_APP));
        self.cache.insert(name.to_owned(), icon.clone());
        icon
    }

    /// The icon of that name, if there is one.
    pub fn find(&mut self, name: &str) -> Option<IconRef> {
        if !name.starts_with('/') && self.theme.contains(name) {
            return Some(IconRef::named(name));
        }
        // Largest useful size: menus show 32 px at up to 2x.
        let path = self.lookup.lookup(name, 64, 1)?;
        from_file(&path)
    }

    /// Icon for a window: the desktop entry of its app id, if any.
    pub fn for_window(&mut self, app_id: &str, entries: &[DesktopEntry]) -> IconRef {
        match entry_for_app_id(app_id, entries) {
            Some(e) => self.resolve(e.icon.as_deref()),
            None if !app_id.is_empty() && self.theme.contains(&app_id.to_lowercase()) => {
                IconRef::Named(app_id.to_lowercase())
            }
            None => IconRef::named(FALLBACK_APP),
        }
    }

    /// Resolve every program once, so the first opening of the start menu
    /// finds all icons in the cache.
    pub fn preload(&mut self, entries: &[DesktopEntry]) {
        for e in entries {
            self.resolve(e.icon.as_deref());
        }
    }
}

/// An icon file: SVGs go to the kit's rasteriser, PNGs are decoded now.
pub fn from_file(path: &Path) -> Option<IconRef> {
    match path.extension().and_then(|e| e.to_str()) {
        Some("svg") => {
            let source = std::fs::read_to_string(path).ok()?;
            Some(IconRef::Svg {
                key: path.to_string_lossy().into_owned(),
                source: Arc::from(source),
            })
        }
        // Profile pictures (`~/.face`, the files AccountsService keeps)
        // have no extension: whatever decodes as PNG is one.
        _ => load_png(path).map(|p| IconRef::Raster(Arc::new(p))),
    }
}

/// The desktop entry that belongs to a Wayland app id or X11 class: by
/// file ID, by the last part of a reverse-DNS ID, by `StartupWMClass`, or
/// by name, all without regard to case.
pub fn entry_for_app_id<'a>(app_id: &str, entries: &'a [DesktopEntry]) -> Option<&'a DesktopEntry> {
    let want = app_id.trim().to_lowercase();
    if want.is_empty() {
        return None;
    }
    let id_of = |e: &DesktopEntry| {
        e.id.as_deref()
            .map(|i| i.trim_end_matches(".desktop").to_lowercase())
    };
    entries
        .iter()
        .find(|e| id_of(e).as_deref() == Some(want.as_str()))
        .or_else(|| {
            entries
                .iter()
                .find(|e| id_of(e).is_some_and(|i| i.rsplit('.').next() == Some(want.as_str())))
        })
        .or_else(|| {
            entries.iter().find(|e| {
                e.startup_wm_class
                    .as_deref()
                    .is_some_and(|c| c.to_lowercase() == want)
            })
        })
        .or_else(|| entries.iter().find(|e| e.name.to_lowercase() == want))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn entry(id: &str, extra: &str) -> DesktopEntry {
        let text = format!("[Desktop Entry]\nType=Application\nName={id}\nExec=x\n{extra}");
        let mut e = DesktopEntry::parse(text.as_bytes(), Path::new("/x.desktop"), None).unwrap();
        e.id = Some(format!("{id}.desktop"));
        e
    }

    #[test]
    fn app_ids_map_to_entries() {
        let entries = vec![
            entry("org.gnome.Nautilus", ""),
            entry("foot", ""),
            entry("gimp", "StartupWMClass=Gimp-2.10\n"),
        ];
        let id = |a: &str| entry_for_app_id(a, &entries).and_then(|e| e.id.clone());
        assert_eq!(id("foot").as_deref(), Some("foot.desktop"));
        assert_eq!(id("Foot").as_deref(), Some("foot.desktop"));
        assert_eq!(
            id("nautilus").as_deref(),
            Some("org.gnome.Nautilus.desktop")
        );
        assert_eq!(
            id("org.gnome.Nautilus").as_deref(),
            Some("org.gnome.Nautilus.desktop")
        );
        assert_eq!(id("gimp-2.10").as_deref(), Some("gimp.desktop"));
        assert_eq!(id("unknown"), None);
        assert_eq!(id(""), None);
    }

    #[test]
    fn icon_files_load_by_type() {
        let dir = tempfile::tempdir().unwrap();
        let svg = dir.path().join("a.svg");
        std::fs::write(
            &svg,
            "<svg xmlns='http://www.w3.org/2000/svg' width='4' height='4'/>",
        )
        .unwrap();
        assert!(matches!(from_file(&svg), Some(IconRef::Svg { .. })));
        assert!(from_file(&dir.path().join("missing.png")).is_none());
        assert!(from_file(&dir.path().join("a.xpm")).is_none());
    }
}
