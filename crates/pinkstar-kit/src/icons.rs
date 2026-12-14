// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Named icons from the freedesktop icon theme, rasterised once per device
//! size and cached.
//!
//! The PinkStarOS icon theme ships PNGs drawn on the pixel grid of each size
//! plus scalable SVGs. A request for an exact size uses the PNG, any other
//! size (fractional scales) rasterises the SVG, so icons stay crisp at every
//! scale. The theme directory is indexed once, on the first lookup.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use tiny_skia::{Pixmap, Transform};

/// The PinkStarOS star, the only icon the kit itself ships.
const STAR: &str = include_str!("../icons/star.svg");

/// Theme looked up first, before its fallback `hicolor`.
pub const DEFAULT_THEME: &str = "PinkStarOS";

/// Overrides the icon search path (colon separated base directories that
/// contain theme directories), for development and tests.
pub const ICON_PATH_ENV: &str = "PINKSTAR_ICON_PATH";

#[derive(Debug, Clone, PartialEq, Eq)]
enum Source {
    /// Raster file of exactly this size.
    Png(u32, PathBuf),
    Svg(PathBuf),
}

/// Parsed SVG trees, the theme index and the rasterisations.
pub struct IconCache {
    registered: HashMap<String, String>,
    bases: Vec<PathBuf>,
    themes: Vec<String>,
    /// Name to candidate files, in theme priority order.
    index: Option<HashMap<String, Vec<Source>>>,
    trees: HashMap<String, Option<resvg::usvg::Tree>>,
    raster: HashMap<(String, u32), Option<Pixmap>>,
}

impl Default for IconCache {
    fn default() -> Self {
        Self::with_theme(DEFAULT_THEME, default_bases())
    }
}

/// Icon base directories: `$PINKSTAR_ICON_PATH`, or the XDG data
/// directories with `icons` appended.
pub fn default_bases() -> Vec<PathBuf> {
    if let Some(path) = std::env::var_os(ICON_PATH_ENV) {
        return std::env::split_paths(&path).collect();
    }
    let mut bases = Vec::new();
    if let Some(home) = std::env::var_os("XDG_DATA_HOME") {
        bases.push(PathBuf::from(home).join("icons"));
    } else if let Some(home) = std::env::var_os("HOME") {
        bases.push(PathBuf::from(home).join(".local/share/icons"));
    }
    let dirs = std::env::var_os("XDG_DATA_DIRS")
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    bases.extend(std::env::split_paths(&dirs).map(|d| d.join("icons")));
    bases
}

impl IconCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// A cache that looks up `theme` (then `hicolor`) below `bases`.
    pub fn with_theme(theme: &str, bases: Vec<PathBuf>) -> Self {
        let mut themes = vec![theme.to_owned()];
        if theme != "hicolor" {
            themes.push("hicolor".to_owned());
        }
        let mut registered = HashMap::new();
        registered.insert("pinkstar".to_owned(), STAR.to_owned());
        Self {
            registered,
            bases,
            themes,
            index: None,
            trees: HashMap::new(),
            raster: HashMap::new(),
        }
    }

    /// Add or replace an icon from SVG source, for app specific icons.
    pub fn register(&mut self, name: &str, svg: &str) {
        self.registered.insert(name.to_owned(), svg.to_owned());
        self.trees.remove(&format!("@{name}"));
        self.raster.retain(|(n, _), _| n != name);
    }

    fn index(&mut self) -> &HashMap<String, Vec<Source>> {
        let (bases, themes) = (&self.bases, &self.themes);
        self.index.get_or_insert_with(|| build_index(bases, themes))
    }

    /// Whether an icon of that name (or a fallback of it) exists.
    pub fn contains(&mut self, name: &str) -> bool {
        self.resolve(name).is_some()
    }

    /// The name that actually provides `name`: itself, or a shorter
    /// fallback (`folder-documents` falls back to `folder`).
    fn resolve(&mut self, name: &str) -> Option<String> {
        let mut candidate = name;
        loop {
            if self.registered.contains_key(candidate) || self.index().contains_key(candidate) {
                return Some(candidate.to_owned());
            }
            candidate = &candidate[..candidate.rfind('-')?];
        }
    }

    /// The icon rasterised into a square of `size` device pixels, or `None`
    /// for unknown names and broken files.
    pub fn get(&mut self, name: &str, size: u32) -> Option<&Pixmap> {
        let size = size.clamp(1, 1024);
        let key = (name.to_owned(), size);
        if !self.raster.contains_key(&key) {
            let pixmap = self.resolve(name).and_then(|n| self.rasterise(&n, size));
            self.raster.insert(key.clone(), pixmap);
        }
        self.raster.get(&key).and_then(Option::as_ref)
    }

    fn rasterise(&mut self, name: &str, size: u32) -> Option<Pixmap> {
        if let Some(svg) = self.registered.get(name) {
            let svg = svg.clone();
            return self.render_svg(&format!("@{name}"), || Some(svg), size);
        }
        let sources = self.index().get(name)?.clone();
        if let Some(Source::Png(_, path)) = sources
            .iter()
            .find(|s| matches!(s, Source::Png(s, _) if *s == size))
        {
            if let Some(p) = load_png(path) {
                return Some(p);
            }
        }
        if let Some(Source::Svg(path)) = sources.iter().find(|s| matches!(s, Source::Svg(_))) {
            let key = path.to_string_lossy().into_owned();
            let path = path.clone();
            if let Some(p) = self.render_svg(&key, || std::fs::read_to_string(&path).ok(), size) {
                return Some(p);
            }
        }
        // Only raster files: scale the closest one, preferring larger.
        let best = sources
            .iter()
            .filter_map(|s| match s {
                Source::Png(s, p) => Some((*s, p)),
                Source::Svg(_) => None,
            })
            .min_by_key(|(s, _)| (*s < size, s.abs_diff(size)))?;
        let png = load_png(best.1)?;
        scale_pixmap(&png, size)
    }

    fn render_svg(
        &mut self,
        key: &str,
        source: impl FnOnce() -> Option<String>,
        size: u32,
    ) -> Option<Pixmap> {
        let tree = self.trees.entry(key.to_owned()).or_insert_with(|| {
            let svg = source()?;
            resvg::usvg::Tree::from_str(
                &svg,
                &resvg::usvg::Options::default(),
                &resvg::usvg::Resolvers::default(),
            )
            .ok()
        });
        let tree = tree.as_ref()?;
        let mut pixmap = Pixmap::new(size, size)?;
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

/// Walk `<base>/<theme>/<size dir>/<context>/<name>.{png,svg}` once.
fn build_index(bases: &[PathBuf], themes: &[String]) -> HashMap<String, Vec<Source>> {
    let mut index: HashMap<String, Vec<Source>> = HashMap::new();
    for theme in themes {
        let mut found: HashMap<String, Vec<Source>> = HashMap::new();
        for base in bases {
            let root = base.join(theme);
            for size_dir in read_dirs(&root) {
                let Some(dir_name) = size_dir.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                let size = parse_size_dir(dir_name);
                if size.is_none() && dir_name != "scalable" {
                    continue;
                }
                for context in read_dirs(&size_dir) {
                    index_files(&context, size, &mut found);
                }
            }
        }
        // A name from a higher priority theme hides all lower ones, so the
        // look of one theme never mixes with another for the same icon.
        for (name, sources) in found {
            index.entry(name).or_insert(sources);
        }
    }
    index
}

fn index_files(dir: &Path, size: Option<u32>, found: &mut HashMap<String, Vec<Source>>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let (Some(stem), Some(ext)) = (
            path.file_stem().and_then(|s| s.to_str()),
            path.extension().and_then(|s| s.to_str()),
        ) else {
            continue;
        };
        let source = match (ext, size) {
            ("png", Some(size)) => Source::Png(size, path.clone()),
            ("svg", _) => Source::Svg(path.clone()),
            _ => continue,
        };
        found.entry(stem.to_owned()).or_default().push(source);
    }
}

fn read_dirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    dirs
}

/// `"16x16"` to 16; HiDPI directories like `16x16@2` are skipped because
/// the kit picks sizes in device pixels itself.
fn parse_size_dir(name: &str) -> Option<u32> {
    let (w, h) = name.split_once('x')?;
    let w: u32 = w.parse().ok()?;
    (h.parse::<u32>().ok()? == w).then_some(w)
}

/// Decode a PNG into a premultiplied pixmap.
fn load_png(path: &Path) -> Option<Pixmap> {
    let file = std::fs::File::open(path).ok()?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let (w, h) = (info.width, info.height);
    let channels = info.color_type.samples();
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for px in buf.get(..info.buffer_size())?.chunks_exact(channels) {
        let (r, g, b, a) = match *px {
            [g, a] => (g, g, g, a),
            [g] => (g, g, g, 255),
            [r, g, b] => (r, g, b, 255),
            [r, g, b, a] => (r, g, b, a),
            _ => return None,
        };
        let pm = |c: u8| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
        rgba.extend_from_slice(&[pm(r), pm(g), pm(b), a]);
    }
    Pixmap::from_vec(rgba, tiny_skia::IntSize::from_wh(w, h)?)
}

fn scale_pixmap(src: &Pixmap, size: u32) -> Option<Pixmap> {
    let mut out = Pixmap::new(size, size)?;
    let s = size as f32 / src.width().max(src.height()) as f32;
    let paint = tiny_skia::PixmapPaint {
        quality: tiny_skia::FilterQuality::Bicubic,
        ..Default::default()
    };
    out.draw_pixmap(
        0,
        0,
        src.as_ref(),
        &paint,
        Transform::from_scale(s, s),
        None,
    );
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 4 4"><rect width="4" height="4" fill="#f00"/></svg>"##;
    const BLUE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 4 4"><rect width="4" height="4" fill="#00f"/></svg>"##;

    fn empty_cache() -> IconCache {
        IconCache::with_theme(DEFAULT_THEME, Vec::new())
    }

    fn write_png(path: &Path, size: u32, rgba: [u8; 4]) {
        let Ok(file) = std::fs::File::create(path) else {
            panic!("create {path:?}");
        };
        let mut enc = png::Encoder::new(file, size, size);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let data: Vec<u8> = (0..size * size).flat_map(|_| rgba).collect();
        let ok = enc
            .write_header()
            .and_then(|mut w| w.write_image_data(&data));
        assert!(ok.is_ok());
    }

    #[test]
    fn star_is_built_in() {
        let mut cache = empty_cache();
        for size in [16, 24, 48] {
            let Some(p) = cache.get("pinkstar", size) else {
                panic!("star at {size}");
            };
            assert_eq!((p.width(), p.height()), (size, size));
            let opaque = p.pixels().iter().filter(|c| c.alpha() > 200).count();
            assert!(opaque as u32 > size * size / 8);
        }
    }

    #[test]
    fn unknown_and_broken_icons_are_none() {
        let mut cache = empty_cache();
        assert!(cache.get("gibt-es-nicht", 16).is_none());
        cache.register("kaputt", "<svg");
        assert!(cache.contains("kaputt"));
        assert!(cache.get("kaputt", 16).is_none());
    }

    #[test]
    fn registered_icons_replace_cached_rasters() {
        let mut cache = empty_cache();
        cache.register("x", RED);
        let red = cache.get("x", 8).and_then(|p| p.pixel(4, 4));
        assert_eq!(red.map(|c| c.red()), Some(255));
        cache.register("x", BLUE);
        let blue = cache.get("x", 8).and_then(|p| p.pixel(4, 4));
        assert_eq!(blue.map(|c| c.blue()), Some(255));
    }

    #[test]
    fn theme_lookup_prefers_exact_png_then_svg_and_falls_back() {
        let base = std::env::temp_dir().join(format!("pinkstar-icons-{}", std::process::id()));
        let png_dir = base.join("PinkStarOS/16x16/places");
        let svg_dir = base.join("PinkStarOS/scalable/places");
        let hicolor = base.join("hicolor/16x16/apps");
        for d in [&png_dir, &svg_dir, &hicolor] {
            assert!(std::fs::create_dir_all(d).is_ok());
        }
        write_png(&png_dir.join("folder.png"), 16, [0, 255, 0, 255]);
        assert!(std::fs::write(svg_dir.join("folder.svg"), RED).is_ok());
        write_png(&hicolor.join("only-hicolor.png"), 16, [0, 0, 255, 128]);
        let mut cache = IconCache::with_theme(DEFAULT_THEME, vec![base.clone()]);
        let px = |c: &mut IconCache, name: &str, size| {
            c.get(name, size)
                .and_then(|p| p.pixel(size / 2, size / 2))
                .map(|c| (c.red(), c.green(), c.blue(), c.alpha()))
        };
        assert_eq!(px(&mut cache, "folder", 16), Some((0, 255, 0, 255)));
        assert_eq!(px(&mut cache, "folder", 24), Some((255, 0, 0, 255)));
        assert_eq!(
            px(&mut cache, "folder-documents", 16),
            Some((0, 255, 0, 255))
        );
        // Premultiplied and scaled from the only size there is.
        assert_eq!(px(&mut cache, "only-hicolor", 16), Some((0, 0, 128, 128)));
        assert!(cache.get("only-hicolor", 32).is_some());
        assert!(!cache.contains("nothing"));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn size_dirs_parse() {
        assert_eq!(parse_size_dir("16x16"), Some(16));
        assert_eq!(parse_size_dir("16x24"), None);
        assert_eq!(parse_size_dir("scalable"), None);
        assert_eq!(parse_size_dir("16x16@2"), None);
    }
}
