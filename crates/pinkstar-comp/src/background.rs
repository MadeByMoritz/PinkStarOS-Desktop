// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Desktop background: an image cropped to each output, or the brand
//! gradient from black to graphite.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use smithay::reexports::calloop::channel::Sender;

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

/// Results of the background worker threads.
pub enum BgMessage {
    Decoded {
        generation: u64,
        image: Option<Arc<RgbaImage>>,
    },
    Scaled {
        generation: u64,
        output: String,
        size: (u32, u32),
        image: RgbaImage,
    },
}

/// Decoding and scaling run on worker threads; until a picture is ready the
/// gradient is shown, so nothing here ever blocks a frame.
pub struct Background {
    path: Option<PathBuf>,
    generation: u64,
    source: Option<Arc<RgbaImage>>,
    loading: bool,
    sender: Sender<BgMessage>,
    per_output: HashMap<String, ((u32, u32), MemoryRenderBuffer)>,
    scaling: HashMap<String, (u32, u32)>,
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
    pub fn new(config: &BackgroundConfig, sender: Sender<BgMessage>) -> Self {
        let mut bg = Self {
            path: None,
            generation: 0,
            source: None,
            loading: false,
            sender,
            per_output: HashMap::new(),
            scaling: HashMap::new(),
            gradient: None,
        };
        bg.start(config);
        bg
    }

    fn start(&mut self, config: &BackgroundConfig) {
        self.generation += 1;
        self.path = choose(config);
        self.source = None;
        self.per_output.clear();
        self.scaling.clear();
        self.loading = self.path.is_some();
        match self.path.clone() {
            Some(p) => {
                info!(path = %p.display(), "background image");
                let tx = self.sender.clone();
                let generation = self.generation;
                std::thread::spawn(move || {
                    let image = load(&p).map(Arc::new);
                    let _ = tx.send(BgMessage::Decoded { generation, image });
                });
            }
            None => info!("no background image found, using gradient"),
        }
    }

    /// Re-read the configuration; returns whether the picture changed.
    pub fn reload(&mut self, config: &BackgroundConfig) -> bool {
        let keep = config.image.is_empty()
            && self
                .path
                .as_ref()
                .is_some_and(|p| config.directory.is_empty() || p.starts_with(&config.directory));
        if keep {
            return false;
        }
        self.start(config);
        true
    }

    /// Take a worker result. Returns whether the screen needs a redraw.
    pub fn handle(&mut self, message: BgMessage) -> bool {
        match message {
            BgMessage::Decoded { generation, image } if generation == self.generation => {
                self.loading = false;
                self.source = image;
                self.source.is_some()
            }
            BgMessage::Scaled {
                generation,
                output,
                size,
                image,
            } if generation == self.generation => {
                self.scaling.remove(&output);
                let buffer = MemoryRenderBuffer::from_slice(
                    image.as_raw(),
                    smithay::backend::allocator::Fourcc::Abgr8888,
                    (size.0 as i32, size.1 as i32),
                    1,
                    smithay::utils::Transform::Normal,
                    Some(vec![smithay::utils::Rectangle::from_size(
                        (size.0 as i32, size.1 as i32).into(),
                    )]),
                );
                self.per_output.insert(output, (size, buffer));
                true
            }
            _ => false,
        }
    }

    /// Buffer for an output of `size` physical pixels, stretched over the
    /// whole output. Shows the gradient until the picture is scaled.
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
        if let Some(source) = self.source.clone() {
            if self.scaling.get(output) != Some(&size) {
                self.scaling.insert(output.to_owned(), size);
                let tx = self.sender.clone();
                let generation = self.generation;
                let output = output.to_owned();
                std::thread::spawn(move || {
                    let image = crop_to_fill(&source, size);
                    let _ = tx.send(BgMessage::Scaled {
                        generation,
                        output,
                        size,
                        image,
                    });
                });
            }
        }
        // Keep showing an older scaled copy while a new size is prepared.
        if let Some((cached, buffer)) = self.per_output.get(output) {
            return Some((buffer.clone(), (cached.0 as i32, cached.1 as i32)));
        }
        self.gradient()
    }

    /// Forget the cached copy of an output that went away.
    pub fn forget(&mut self, output: &str) {
        self.per_output.remove(output);
        self.scaling.remove(output);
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
        assert_eq!(crop_to_fill(&src, (100, 100)).dimensions(), (100, 100));
        assert_eq!(crop_to_fill(&src, (800, 100)).dimensions(), (800, 100));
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
    fn gradient_first_then_picture() {
        let dir = std::env::temp_dir().join(format!("pinkstar-bg-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("a.png");
        let _ = RgbaImage::from_pixel(64, 32, image::Rgba([200, 10, 10, 255])).save(&file);
        let config = BackgroundConfig {
            image: String::new(),
            directory: dir.to_string_lossy().into_owned(),
        };
        let (tx, rx) = smithay::reexports::calloop::channel::channel();
        let mut bg = Background::new(&config, tx);
        // Before the worker answers the gradient strip is used.
        assert_eq!(bg.buffer("X", (100, 50)).map(|b| b.1), Some((4, 512)));
        let wait = |rx: &smithay::reexports::calloop::channel::Channel<BgMessage>| {
            let mut got = None;
            for _ in 0..200 {
                if let Ok(m) = rx.try_recv() {
                    got = Some(m);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            got
        };
        let Some(decoded) = wait(&rx) else {
            panic!("no decode result");
        };
        assert!(bg.handle(decoded));
        assert_eq!(bg.buffer("X", (100, 50)).map(|b| b.1), Some((4, 512)));
        let Some(scaled) = wait(&rx) else {
            panic!("no scale result");
        };
        assert!(bg.handle(scaled));
        assert_eq!(bg.buffer("X", (100, 50)).map(|b| b.1), Some((100, 50)));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
