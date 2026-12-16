// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Application icons for the title bar, looked up in the icon theme.
//!
//! The lookup is a small subset of the freedesktop icon theme rules: the
//! desktop file of the app names the icon, PinkStarOS is searched first,
//! then hicolor, and `applications-other` is the fallback. Only PNG sizes
//! are used; the theme ships them for every size the title bar needs.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use image::imageops::FilterType;
use tiny_skia::{IntSize, Pixmap};

/// Theme searched first.
pub const THEME: &str = "PinkStarOS";
const FALLBACK: &str = "applications-other";

fn data_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    match std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        Some(d) => dirs.push(PathBuf::from(d)),
        None => {
            if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
                dirs.push(PathBuf::from(home).join(".local/share"));
            }
        }
    }
    let system = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    dirs.extend(
        system
            .split(':')
            .filter(|s| !s.is_empty())
            .map(PathBuf::from),
    );
    dirs
}

/// The desktop file that names `app_id` as its `StartupWMClass`, for
/// programs whose file is called differently.
fn by_wm_class(apps: &Path, app_id: &str) -> Option<PathBuf> {
    let names_it = |line: &str| {
        line.trim()
            .strip_prefix("StartupWMClass=")
            .is_some_and(|v| v.trim().eq_ignore_ascii_case(app_id))
    };
    std::fs::read_dir(apps)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "desktop"))
        .find(|p| std::fs::read_to_string(p).is_ok_and(|t| t.lines().any(names_it)))
}

/// `Icon=` and `Categories=` of the desktop file of an app id.
fn desktop_entry(app_id: &str, dirs: &[PathBuf]) -> (Option<String>, Vec<String>) {
    let suffix = format!(".{app_id}.desktop");
    for dir in dirs {
        let apps = dir.join("applications");
        let direct = apps.join(format!("{app_id}.desktop"));
        let file = if direct.is_file() {
            Some(direct)
        } else {
            std::fs::read_dir(&apps)
                .ok()
                .and_then(|entries| {
                    entries.filter_map(Result::ok).map(|e| e.path()).find(|p| {
                        p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                            n.to_ascii_lowercase()
                                .ends_with(&suffix.to_ascii_lowercase())
                        })
                    })
                })
                .or_else(|| by_wm_class(&apps, app_id))
        };
        let Some(text) = file.and_then(|f| std::fs::read_to_string(f).ok()) else {
            continue;
        };
        let mut icon = None;
        let mut categories = Vec::new();
        let mut in_entry = false;
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('[') {
                in_entry = line == "[Desktop Entry]";
            } else if in_entry {
                if let Some(v) = line.strip_prefix("Icon=") {
                    icon = Some(v.trim().to_owned());
                } else if let Some(v) = line.strip_prefix("Categories=") {
                    categories = v
                        .split(';')
                        .filter(|c| !c.is_empty())
                        .map(str::to_owned)
                        .collect();
                }
            }
        }
        return (icon, categories);
    }
    (None, Vec::new())
}

/// Best PNG of `name` in `theme`: the exact size or the nearest larger one.
fn find_png(theme: &str, name: &str, px: u32, dirs: &[PathBuf]) -> Option<PathBuf> {
    let mut best: Option<(u32, PathBuf)> = None;
    for dir in dirs {
        let root = dir.join("icons").join(theme);
        let Ok(sizes) = std::fs::read_dir(&root) else {
            continue;
        };
        for entry in sizes.filter_map(Result::ok) {
            let dir_name = entry.file_name();
            let Some(size) = dir_name
                .to_str()
                .and_then(|n| n.split_once('x'))
                .and_then(|(a, _)| a.parse::<u32>().ok())
            else {
                continue;
            };
            let Ok(contexts) = std::fs::read_dir(entry.path()) else {
                continue;
            };
            for context in contexts.filter_map(Result::ok) {
                let file = context.path().join(format!("{name}.png"));
                if !file.is_file() {
                    continue;
                }
                // Prefer the smallest size that is at least `px`, then the
                // largest smaller one.
                let rank = if size >= px {
                    size - px
                } else {
                    10_000 + px - size
                };
                if best.as_ref().is_none_or(|(r, _)| rank < *r) {
                    best = Some((rank, file));
                }
            }
        }
    }
    best.map(|(_, p)| p)
}

fn load_pixmap(path: &Path, px: u32) -> Option<Pixmap> {
    let img = image::open(path).ok()?.to_rgba8();
    let img = if img.dimensions() == (px, px) {
        img
    } else {
        image::imageops::resize(&img, px, px, FilterType::Lanczos3)
    };
    let mut data = img.into_raw();
    // tiny-skia works with premultiplied alpha.
    for p in data.as_chunks_mut::<4>().0 {
        let a = u32::from(p[3]);
        for c in &mut p[..3] {
            *c = ((u32::from(*c) * a + 127) / 255) as u8;
        }
    }
    Pixmap::from_vec(data, IntSize::from_wh(px, px)?)
}

/// Icon names to try, most specific first, per theme.
fn candidates(
    app_id: &str,
    icon: Option<&str>,
    categories: &[String],
) -> Vec<(&'static str, String)> {
    let mut list = Vec::new();
    let generic = if categories.iter().any(|c| c == "TerminalEmulator") {
        Some("utilities-terminal")
    } else if categories.iter().any(|c| c == "WebBrowser") {
        Some("web-browser")
    } else if categories.iter().any(|c| c == "TextEditor") {
        Some("accessories-text-editor")
    } else if categories.iter().any(|c| c == "FileManager") {
        Some("system-file-manager")
    } else {
        None
    };
    for theme in [THEME, "hicolor"] {
        if let Some(icon) = icon {
            list.push((theme, icon.to_owned()));
        }
        if theme == THEME {
            if let Some(g) = generic {
                list.push((theme, g.to_owned()));
            }
        }
        if !app_id.is_empty() {
            list.push((theme, app_id.to_owned()));
            list.push((theme, app_id.to_ascii_lowercase()));
        }
    }
    list.push((THEME, FALLBACK.to_owned()));
    list
}

/// Cache of title bar icons by app id and pixel size.
#[derive(Default)]
pub struct IconCache {
    cache: HashMap<(String, u32), Option<Pixmap>>,
}

impl IconCache {
    pub fn get(&mut self, app_id: &str, px: u32) -> Option<&Pixmap> {
        let key = (app_id.to_owned(), px);
        if !self.cache.contains_key(&key) {
            let dirs = data_dirs();
            let (icon, categories) = if app_id.is_empty() {
                (None, Vec::new())
            } else {
                // Windows of a program with an id of their own, such as
                // `komet-settings`, show the icon of the program.
                match (desktop_entry(app_id, &dirs), app_id.rsplit_once('-')) {
                    ((None, _), Some((program, _))) => desktop_entry(program, &dirs),
                    (found, _) => found,
                }
            };
            let pixmap = candidates(app_id, icon.as_deref(), &categories)
                .into_iter()
                .find_map(|(theme, name)| find_png(theme, &name, px, &dirs))
                .and_then(|path| load_pixmap(&path, px));
            self.cache.insert(key.clone(), pixmap);
        }
        self.cache.get(&key).and_then(Option::as_ref)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidate_order() {
        let c = candidates(
            "foot",
            Some("foot"),
            &["System".into(), "TerminalEmulator".into()],
        );
        assert_eq!(c[0], (THEME, "foot".to_owned()));
        assert_eq!(c[1], (THEME, "utilities-terminal".to_owned()));
        assert!(c.iter().any(|x| *x == ("hicolor", "foot".to_owned())));
        assert_eq!(c.last(), Some(&(THEME, FALLBACK.to_owned())));
    }

    #[test]
    fn a_program_is_found_by_its_window_class() {
        let base = std::env::temp_dir().join(format!("pinkstar-class-{}", std::process::id()));
        let apps = base.join("applications");
        let _ = std::fs::create_dir_all(&apps);
        let text = "[Desktop Entry]\nIcon=utilities-terminal\nStartupWMClass=komet\n";
        let _ = std::fs::write(apps.join("pinkstaros-komet.desktop"), text);
        let dirs = std::slice::from_ref(&base);
        assert_eq!(
            desktop_entry("komet", dirs).0.as_deref(),
            Some("utilities-terminal")
        );
        assert_eq!(desktop_entry("comet", dirs).0, None);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn theme_lookup_in_custom_dir() {
        let base = std::env::temp_dir().join(format!("pinkstar-icons-{}", std::process::id()));
        let dir = base.join("icons").join(THEME).join("32x32/apps");
        let _ = std::fs::create_dir_all(&dir);
        let img = image::RgbaImage::from_pixel(32, 32, image::Rgba([255, 0, 0, 255]));
        let _ = img.save(dir.join("demo.png"));
        let found = find_png(THEME, "demo", 16, std::slice::from_ref(&base));
        assert_eq!(found, Some(dir.join("demo.png")));
        let pix = found.and_then(|p| load_pixmap(&p, 16));
        assert_eq!(pix.map(|p| (p.width(), p.height())), Some((16, 16)));
        let _ = std::fs::remove_dir_all(&base);
    }
}
