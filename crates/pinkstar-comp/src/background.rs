// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Desktop background: an image cropped to each output, or the brand
//! gradient from black to graphite.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::deco::paint;
use crate::deco::theme::colors;
use image::imageops::FilterType;
use image::RgbaImage;
use smithay::backend::renderer::element::memory::MemoryRenderBuffer;
use tracing::{info, warn};

use crate::config::BackgroundConfig;
use crate::decoration::pixmap_to_buffer;

/// System wide background directory of the distribution.
pub const SYSTEM_DIR: &str = "/usr/share/backgrounds/pinkstaros";

const EXTENSIONS: [&str; 3] = ["jpg", "jpeg", "png"];

pub struct Background {
    path: Option<PathBuf>,
    /// Decoded source image. It is only kept until the outputs got their
    /// scaled copy, because a 4K picture alone costs about 33 MiB.
    source: Option<RgbaImage>,
    /// Decoding runs on a thread started with the compositor, so it overlaps
    /// with the GPU and display set-up.
    pending: Option<std::sync::mpsc::Receiver<Option<RgbaImage>>>,
    failed: bool,
    per_output: HashMap<String, ((u32, u32), MemoryRenderBuffer)>,
    gradient: Option<MemoryRenderBuffer>,
}

fn user_dir() -> Option<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".local/share"))
        })?;
    Some(data.join("pinkstaros/backgrounds"))
}

fn images_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
        })
        .collect();
    files.sort();
    files
}

fn load(path: &Path) -> Option<RgbaImage> {
    match image::open(path) {
        Ok(img) => Some(img.to_rgba8()),
        Err(e) => {
            warn!(path = %path.display(), "cannot load background: {e}");
            None
        }
    }
}

/// Pick the configured image or a random one from the directories.
pub fn choose(config: &BackgroundConfig) -> Option<PathBuf> {
    if !config.image.is_empty() {
        return Some(PathBuf::from(&config.image));
    }
    let dirs: Vec<PathBuf> = if config.directory.is_empty() {
        user_dir()
            .into_iter()
            .chain([PathBuf::from(SYSTEM_DIR)])
            .collect()
    } else {
        vec![PathBuf::from(&config.directory)]
    };
    let files: Vec<PathBuf> = dirs.iter().flat_map(|d| images_in(d)).collect();
    if files.is_empty() {
        return None;
    }
    // Only a different picture per start is needed, not real randomness.
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as usize ^ std::process::id() as usize)
        .unwrap_or(0);
    files.get(seed % files.len()).cloned()
}

impl Background {
    pub fn new(config: &BackgroundConfig) -> Self {
        let path = choose(config);
        match &path {
            Some(p) => info!(path = %p.display(), "background image"),
            None => info!("no background image found, using gradient"),
        }
        let pending = path.clone().map(|p| {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(load(&p));
            });
            rx
        });
        Self {
            path,
            source: None,
            pending,
            failed: false,
            per_output: HashMap::new(),
            gradient: None,
        }
    }

    /// Re-read the configuration; returns whether the picture changed.
    pub fn reload(&mut self, config: &BackgroundConfig) -> bool {
        let keep = config.image.is_empty()
            && self.path.as_ref().is_some_and(|p| {
                let dir = if config.directory.is_empty() {
                    None
                } else {
                    Some(PathBuf::from(&config.directory))
                };
                dir.is_none_or(|d| p.starts_with(d))
            });
        if keep {
            return false;
        }
        *self = Background::new(config);
        true
    }

    fn decode(&mut self) -> Option<&RgbaImage> {
        if let Some(rx) = self.pending.take() {
            self.source = rx.recv().ok().flatten();
            self.failed = self.source.is_none();
        }
        if self.source.is_none() && !self.failed {
            let path = self.path.clone()?;
            self.source = load(&path);
            self.failed = self.source.is_none();
        }
        self.source.as_ref()
    }

    /// Buffer for an output of `size` physical pixels. The returned buffer
    /// must be drawn stretched over the whole output.
    pub fn buffer(
        &mut self,
        output: &str,
        size: (u32, u32),
    ) -> Option<(MemoryRenderBuffer, (i32, i32))> {
        if size.0 == 0 || size.1 == 0 {
            return None;
        }
        if let Some((cached, buffer)) = self.per_output.get(output) {
            if *cached == size {
                return Some((buffer.clone(), (size.0 as i32, size.1 as i32)));
            }
        }
        let Some(source) = self.decode() else {
            return self.gradient();
        };
        let scaled = crop_to_fill(source, size);
        let buffer = MemoryRenderBuffer::from_slice(
            scaled.as_raw(),
            smithay::backend::allocator::Fourcc::Abgr8888,
            (size.0 as i32, size.1 as i32),
            1,
            smithay::utils::Transform::Normal,
            Some(vec![smithay::utils::Rectangle::from_size(
                (size.0 as i32, size.1 as i32).into(),
            )]),
        );
        self.per_output
            .insert(output.to_owned(), (size, buffer.clone()));
        self.source = None;
        Some((buffer, (size.0 as i32, size.1 as i32)))
    }

    /// Forget the cached copy of an output that went away.
    pub fn forget(&mut self, output: &str) {
        self.per_output.remove(output);
    }

    fn gradient(&mut self) -> Option<(MemoryRenderBuffer, (i32, i32))> {
        if self.gradient.is_none() {
            // A narrow strip is enough: it is stretched over the output and
            // the vertical gradient survives linear filtering unchanged.
            let mut pixmap = paint::pixmap_for(4, 512, 1.0)?;
            paint::fill_rect_vgradient(
                &mut pixmap,
                0.0,
                0.0,
                4.0,
                512.0,
                &[(0.0, colors::INK), (1.0, colors::GRAPHITE_TOP)],
                1.0,
            );
            self.gradient = Some(pixmap_to_buffer(&pixmap, true));
        }
        self.gradient.clone().map(|b| (b, (4, 512)))
    }
}

/// Scale `source` so it covers `size` and cut off what sticks out.
fn crop_to_fill(source: &RgbaImage, size: (u32, u32)) -> RgbaImage {
    let (sw, sh) = (f64::from(source.width()), f64::from(source.height()));
    let factor = (f64::from(size.0) / sw).max(f64::from(size.1) / sh);
    let crop_w = (f64::from(size.0) / factor).round().clamp(1.0, sw) as u32;
    let crop_h = (f64::from(size.1) / factor).round().clamp(1.0, sh) as u32;
    let x = (source.width() - crop_w) / 2;
    let y = (source.height() - crop_h) / 2;
    let view = image::imageops::crop_imm(source, x, y, crop_w, crop_h).to_image();
    image::imageops::resize(&view, size.0, size.1, FilterType::Triangle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_keeps_aspect_and_size() {
        let src = RgbaImage::from_fn(400, 100, |x, _| image::Rgba([(x % 256) as u8, 0, 0, 255]));
        let out = crop_to_fill(&src, (100, 100));
        assert_eq!(out.dimensions(), (100, 100));
        let out = crop_to_fill(&src, (800, 100));
        assert_eq!(out.dimensions(), (800, 100));
    }

    #[test]
    fn configured_image_wins() {
        let config = BackgroundConfig {
            image: "/nonexistent/a.jpg".into(),
            directory: String::new(),
        };
        assert_eq!(choose(&config), Some(PathBuf::from("/nonexistent/a.jpg")));
    }

    #[test]
    fn empty_directory_gives_gradient() {
        let dir = std::env::temp_dir().join(format!("pinkstar-bg-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let config = BackgroundConfig {
            image: String::new(),
            directory: dir.to_string_lossy().into_owned(),
        };
        assert_eq!(choose(&config), None);
        let mut bg = Background::new(&config);
        assert!(bg.buffer("X", (100, 50)).is_some());
        assert!(bg.buffer("X", (0, 50)).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn broken_image_falls_back_to_gradient() {
        let dir = std::env::temp_dir().join(format!("pinkstar-bg-broken-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("broken.png");
        let _ = std::fs::write(&file, b"not a png");
        let config = BackgroundConfig {
            image: String::new(),
            directory: dir.to_string_lossy().into_owned(),
        };
        assert_eq!(choose(&config), Some(file));
        let mut bg = Background::new(&config);
        assert!(bg.buffer("X", (64, 64)).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
