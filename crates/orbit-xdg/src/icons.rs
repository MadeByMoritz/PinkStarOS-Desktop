// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Icon Theme Specification 0.13: finding icon files. No rendering.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use crate::basedir::BaseDirs;
use crate::keyfile::KeyFile;

/// Extensions in order of preference. XPM is not returned: the desktop has
/// no decoder for it and every maintained theme ships PNG or SVG.
const EXTENSIONS: [&str; 2] = ["png", "svg"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DirType {
    Fixed,
    Scalable,
    Threshold,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ThemeDir {
    path: String,
    size: u32,
    scale: u32,
    min_size: u32,
    max_size: u32,
    threshold: u32,
    kind: DirType,
}

impl ThemeDir {
    fn matches_size(&self, size: u32, scale: u32) -> bool {
        if self.scale != scale {
            return false;
        }
        match self.kind {
            DirType::Fixed => self.size == size,
            DirType::Scalable => self.min_size <= size && size <= self.max_size,
            DirType::Threshold => {
                self.size.saturating_sub(self.threshold) <= size
                    && size <= self.size + self.threshold
            }
        }
    }

    fn size_distance(&self, size: u32, scale: u32) -> u32 {
        let want = size * scale;
        let (lo, hi) = match self.kind {
            DirType::Fixed => (self.size * self.scale, self.size * self.scale),
            DirType::Scalable => (self.min_size * self.scale, self.max_size * self.scale),
            DirType::Threshold => (
                self.size.saturating_sub(self.threshold) * self.scale,
                (self.size + self.threshold) * self.scale,
            ),
        };
        if want < lo {
            lo - want
        } else {
            want.saturating_sub(hi)
        }
    }
}

#[derive(Debug, Clone)]
struct Theme {
    /// Theme directories (`<base>/<theme>`) in base dir order.
    roots: Vec<PathBuf>,
    dirs: Vec<ThemeDir>,
    inherits: Vec<String>,
}

/// Icon lookup with caches for directory listings and results.
#[derive(Debug)]
pub struct IconLookup {
    base_dirs: Vec<PathBuf>,
    pixmaps: Vec<PathBuf>,
    theme: String,
    themes: HashMap<String, Option<Theme>>,
    listings: HashMap<PathBuf, HashSet<OsString>>,
    results: HashMap<(String, u32, u32), Option<PathBuf>>,
}

impl IconLookup {
    /// Lookup in the standard base directories (`~/.icons`,
    /// `$XDG_DATA_DIRS/icons`, `/usr/share/pixmaps`) for the named theme.
    pub fn new(base: &BaseDirs, theme: &str) -> Self {
        let mut dirs = vec![base.home.join(".icons")];
        dirs.extend(base.all_data_dirs().into_iter().map(|d| d.join("icons")));
        let mut pixmaps: Vec<PathBuf> = base.data_dirs.iter().map(|d| d.join("pixmaps")).collect();
        let usr = PathBuf::from("/usr/share/pixmaps");
        if !pixmaps.contains(&usr) {
            pixmaps.push(usr);
        }
        Self::with_dirs(dirs, pixmaps, theme)
    }

    /// Lookup with explicit base and fallback directories.
    pub fn with_dirs(base_dirs: Vec<PathBuf>, pixmaps: Vec<PathBuf>, theme: &str) -> Self {
        Self {
            base_dirs,
            pixmaps,
            theme: theme.to_owned(),
            themes: HashMap::new(),
            listings: HashMap::new(),
            results: HashMap::new(),
        }
    }

    /// The selected theme.
    pub fn theme(&self) -> &str {
        &self.theme
    }

    /// Switches the theme and drops the result cache.
    pub fn set_theme(&mut self, theme: &str) {
        if self.theme != theme {
            self.theme = theme.to_owned();
            self.results.clear();
        }
    }

    /// Drops all caches, e.g. after a watched directory changed.
    pub fn invalidate(&mut self) {
        self.themes.clear();
        self.listings.clear();
        self.results.clear();
    }

    /// Directories to watch for changes (the existing base directories).
    pub fn watch_paths(&self) -> Vec<PathBuf> {
        self.base_dirs
            .iter()
            .chain(&self.pixmaps)
            .filter(|p| p.is_dir())
            .cloned()
            .collect()
    }

    /// Finds an icon for a logical size and scale. Absolute paths are
    /// returned as they are if the file exists.
    pub fn lookup(&mut self, name: &str, size: u32, scale: u32) -> Option<PathBuf> {
        if name.is_empty() {
            return None;
        }
        if name.starts_with('/') {
            let p = PathBuf::from(name);
            return p.is_file().then_some(p);
        }
        let scale = scale.max(1);
        let key = (name.to_owned(), size, scale);
        if let Some(r) = self.results.get(&key) {
            return r.clone();
        }
        let result = self.find_icon(name, size, scale);
        self.results.insert(key, result.clone());
        result
    }

    /// Tries several names in order, each through the whole theme chain,
    /// e.g. the candidates of `MimeDb::icon_names`.
    pub fn lookup_first<S: AsRef<str>>(
        &mut self,
        names: &[S],
        size: u32,
        scale: u32,
    ) -> Option<PathBuf> {
        names
            .iter()
            .find_map(|n| self.lookup(n.as_ref(), size, scale))
    }

    /// Like [`lookup`](Self::lookup), but also tries shorter names by cutting
    /// dash-separated parts (`network-wireless-signal-good` ->
    /// `network-wireless-signal` -> ...), as the Icon Naming Specification
    /// suggests.
    pub fn lookup_with_fallback(&mut self, name: &str, size: u32, scale: u32) -> Option<PathBuf> {
        let mut current = name;
        loop {
            if let Some(p) = self.lookup(current, size, scale) {
                return Some(p);
            }
            current = &current[..current.rfind('-')?];
        }
    }

    fn find_icon(&mut self, name: &str, size: u32, scale: u32) -> Option<PathBuf> {
        let mut visited = HashSet::new();
        let theme = self.theme.clone();
        if let Some(p) = self.find_in_theme(&theme, name, size, scale, &mut visited) {
            return Some(p);
        }
        if let Some(p) = self.find_in_theme("hicolor", name, size, scale, &mut visited) {
            return Some(p);
        }
        self.lookup_fallback(name)
    }

    fn find_in_theme(
        &mut self,
        theme: &str,
        name: &str,
        size: u32,
        scale: u32,
        visited: &mut HashSet<String>,
    ) -> Option<PathBuf> {
        // Inherits chains may contain cycles in broken themes.
        if !visited.insert(theme.to_owned()) {
            return None;
        }
        let t = self.load_theme(theme)?;
        if let Some(p) = self.lookup_in(&t, name, size, scale) {
            return Some(p);
        }
        for parent in &t.inherits {
            if let Some(p) = self.find_in_theme(parent, name, size, scale, visited) {
                return Some(p);
            }
        }
        None
    }

    fn lookup_in(&mut self, theme: &Theme, name: &str, size: u32, scale: u32) -> Option<PathBuf> {
        for dir in &theme.dirs {
            if !dir.matches_size(size, scale) {
                continue;
            }
            for root in &theme.roots {
                if let Some(p) = self.existing(&root.join(&dir.path), name) {
                    return Some(p);
                }
            }
        }
        let mut best: Option<(u32, PathBuf)> = None;
        for dir in &theme.dirs {
            let d = dir.size_distance(size, scale);
            if best.as_ref().is_some_and(|(bd, _)| d >= *bd) {
                continue;
            }
            for root in &theme.roots {
                if let Some(p) = self.existing(&root.join(&dir.path), name) {
                    best = Some((d, p));
                    break;
                }
            }
        }
        best.map(|(_, p)| p)
    }

    fn lookup_fallback(&mut self, name: &str) -> Option<PathBuf> {
        let dirs = self.pixmaps.clone();
        dirs.iter().find_map(|d| self.existing(d, name))
    }

    /// Checks `dir/name.{png,svg}` against a cached directory listing, which
    /// turns thousands of `stat` calls per lookup into a few hash probes.
    fn existing(&mut self, dir: &Path, name: &str) -> Option<PathBuf> {
        let listing = self.listings.entry(dir.to_path_buf()).or_insert_with(|| {
            fs::read_dir(dir)
                .map(|rd| rd.flatten().map(|e| e.file_name()).collect())
                .unwrap_or_default()
        });
        EXTENSIONS.iter().find_map(|ext| {
            let file = OsString::from(format!("{name}.{ext}"));
            listing.contains(&file).then(|| dir.join(&file))
        })
    }

    fn load_theme(&mut self, name: &str) -> Option<Theme> {
        if let Some(t) = self.themes.get(name) {
            return t.clone();
        }
        let theme = self.read_theme(name);
        self.themes.insert(name.to_owned(), theme.clone());
        theme
    }

    fn read_theme(&self, name: &str) -> Option<Theme> {
        if name.is_empty() || name.contains('/') {
            return None;
        }
        let roots: Vec<PathBuf> = self
            .base_dirs
            .iter()
            .map(|b| b.join(name))
            .filter(|p| p.is_dir())
            .collect();
        // The first index.theme found defines the theme.
        let index = roots
            .iter()
            .map(|r| r.join("index.theme"))
            .find_map(|p| fs::read(p).ok())?;
        let kf = KeyFile::parse_bytes(&index).ok()?;
        let g = kf.group("Icon Theme")?;
        let split = |key: &str| -> Vec<String> {
            g.string(key)
                .map(|v| {
                    v.split(',')
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty())
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut dir_names = split("Directories");
        for d in split("ScaledDirectories") {
            if !dir_names.contains(&d) {
                dir_names.push(d);
            }
        }
        let dirs = dir_names
            .into_iter()
            .filter_map(|d| {
                let dg = kf.group(&d)?;
                let num = |k: &str| dg.string(k).and_then(|v| v.trim().parse::<u32>().ok());
                let size = num("Size")?;
                let kind = match dg.string("Type").as_deref().map(str::trim) {
                    Some("Fixed") => DirType::Fixed,
                    Some("Scalable") => DirType::Scalable,
                    _ => DirType::Threshold,
                };
                Some(ThemeDir {
                    path: d.clone(),
                    size,
                    scale: num("Scale").unwrap_or(1).max(1),
                    min_size: num("MinSize").unwrap_or(size),
                    max_size: num("MaxSize").unwrap_or(size),
                    threshold: num("Threshold").unwrap_or(2),
                    kind,
                })
            })
            .collect();
        let inherits = split("Inherits")
            .into_iter()
            .filter(|t| t != "hicolor")
            .collect();
        Some(Theme {
            roots,
            dirs,
            inherits,
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn touch(p: &Path) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, b"x").unwrap();
    }

    fn theme(base: &Path, name: &str, inherits: &str, dirs: &[(&str, &str)]) {
        let mut idx = format!(
            "[Icon Theme]\nName={name}\nInherits={inherits}\nDirectories={}\n",
            dirs.iter().map(|d| d.0).collect::<Vec<_>>().join(",")
        );
        for (d, body) in dirs {
            idx.push_str(&format!("\n[{d}]\n{body}\n"));
        }
        fs::create_dir_all(base.join(name)).unwrap();
        fs::write(base.join(name).join("index.theme"), idx).unwrap();
    }

    fn setup() -> (tempfile::TempDir, IconLookup) {
        let tmp = tempfile::tempdir().unwrap();
        let user = tmp.path().join("user");
        let sys = tmp.path().join("sys");
        let pix = tmp.path().join("pixmaps");
        theme(
            &sys,
            "Pink",
            "Parent",
            &[
                ("16x16/apps", "Size=16\nType=Fixed"),
                ("32x32/apps", "Size=32\nType=Fixed"),
                ("32x32@2/apps", "Size=32\nScale=2\nType=Fixed"),
                (
                    "scalable/apps",
                    "Size=64\nMinSize=8\nMaxSize=512\nType=Scalable",
                ),
            ],
        );
        theme(
            &sys,
            "Parent",
            "Pink,hicolor",
            &[("48x48/apps", "Size=48\nType=Threshold\nThreshold=4")],
        );
        theme(
            &sys,
            "hicolor",
            "",
            &[("48x48/apps", "Size=48"), ("256x256/apps", "Size=256")],
        );
        touch(&sys.join("Pink/16x16/apps/term.png"));
        touch(&sys.join("Pink/32x32/apps/term.png"));
        touch(&sys.join("Pink/32x32@2/apps/term.png"));
        touch(&sys.join("Pink/scalable/apps/editor.svg"));
        touch(&sys.join("Parent/48x48/apps/files.png"));
        touch(&sys.join("hicolor/256x256/apps/firefox.png"));
        touch(&sys.join("hicolor/48x48/apps/firefox.png"));
        // A user copy overrides the system file of the same theme.
        touch(&user.join("Pink/16x16/apps/term.png"));
        touch(&pix.join("legacy.png"));
        let lookup = IconLookup::with_dirs(vec![user, sys], vec![pix], "Pink");
        (tmp, lookup)
    }

    #[test]
    fn exact_and_closest() {
        let (tmp, mut l) = setup();
        let p = |s: &str| tmp.path().join(s);
        assert_eq!(
            l.lookup("term", 16, 1),
            Some(p("user/Pink/16x16/apps/term.png"))
        );
        assert_eq!(
            l.lookup("term", 32, 1),
            Some(p("sys/Pink/32x32/apps/term.png"))
        );
        assert_eq!(
            l.lookup("term", 32, 2),
            Some(p("sys/Pink/32x32@2/apps/term.png"))
        );
        assert_eq!(
            l.lookup("term", 24, 1),
            Some(p("user/Pink/16x16/apps/term.png")),
            "16 is as close as 32, first wins"
        );
        assert_eq!(
            l.lookup("term", 30, 1),
            Some(p("sys/Pink/32x32/apps/term.png"))
        );
        assert_eq!(
            l.lookup("editor", 100, 1),
            Some(p("sys/Pink/scalable/apps/editor.svg"))
        );
    }

    #[test]
    fn inheritance_hicolor_and_pixmaps() {
        let (tmp, mut l) = setup();
        let p = |s: &str| tmp.path().join(s);
        assert_eq!(
            l.lookup("files", 50, 1),
            Some(p("sys/Parent/48x48/apps/files.png"))
        );
        assert_eq!(
            l.lookup("firefox", 256, 1),
            Some(p("sys/hicolor/256x256/apps/firefox.png"))
        );
        assert_eq!(
            l.lookup("firefox", 40, 1),
            Some(p("sys/hicolor/48x48/apps/firefox.png"))
        );
        assert_eq!(l.lookup("legacy", 16, 1), Some(p("pixmaps/legacy.png")));
        assert_eq!(l.lookup("nothing", 16, 1), None);
        assert_eq!(
            l.lookup_with_fallback("files-extra-thing", 48, 1),
            Some(p("sys/Parent/48x48/apps/files.png"))
        );
        assert_eq!(
            l.lookup_first(&["nope", "firefox"], 48, 1),
            Some(p("sys/hicolor/48x48/apps/firefox.png"))
        );
        let abs = p("pixmaps/legacy.png");
        assert_eq!(l.lookup(abs.to_str().unwrap(), 16, 1), Some(abs.clone()));
    }

    #[test]
    fn missing_theme_and_cache_invalidation() {
        let (tmp, mut l) = setup();
        l.set_theme("DoesNotExist");
        assert!(l.lookup("firefox", 48, 1).is_some(), "hicolor fallback");
        assert_eq!(l.lookup("late", 48, 1), None);
        touch(&tmp.path().join("sys/hicolor/48x48/apps/late.png"));
        assert_eq!(l.lookup("late", 48, 1), None, "cached");
        l.invalidate();
        assert!(l.lookup("late", 48, 1).is_some());
        // Broken index.theme is treated like a missing theme.
        fs::write(tmp.path().join("sys/Pink/index.theme"), b"\xff\xfe").unwrap();
        l.set_theme("Pink");
        l.invalidate();
        assert!(l.lookup("firefox", 48, 1).is_some());
        assert_eq!(l.lookup("editor", 48, 1), None);
    }
}
