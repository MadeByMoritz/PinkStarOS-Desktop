// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Thumbnails for the icon view.
//!
//! Worker threads take the newest request first, so the rows on screen
//! win over rows scrolled past. They look the file up in the shared
//! thumbnail cache, let the cache generate a missing one, decode the PNG
//! and scale it to the size the view paints. The window keeps the results
//! in a store with a memory bound and drops the oldest.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use pinkstar_files::thumbnails::{self, ThumbSize, ThumbState, ThumbnailCache};
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

/// Pixel memory the store may hold.
pub const STORE_BYTES: usize = 48 << 20;

/// Requests waiting at most; older ones are dropped, they were for rows
/// long scrolled past.
const QUEUE_MAX: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub path: PathBuf,
    pub mime: String,
    /// Edge in device pixels the result should fit into.
    pub px: u32,
}

#[derive(Debug)]
pub struct Done {
    pub path: PathBuf,
    pub px: u32,
    pub image: Option<Arc<Pixmap>>,
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Request>,
    quit: bool,
}

struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
}

/// The worker threads.
pub struct Thumbnailer {
    shared: Arc<Shared>,
    workers: Vec<JoinHandle<()>>,
}

impl Thumbnailer {
    /// Start `threads` workers that hand results to `sink`.
    pub fn new<F>(cache: ThumbnailCache, threads: usize, sink: F) -> std::io::Result<Self>
    where
        F: Fn(Done) -> bool + Send + Clone + 'static,
    {
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue::default()),
            wake: Condvar::new(),
        });
        let cache = Arc::new(cache);
        let mut workers = Vec::new();
        for i in 0..threads.max(1) {
            let (shared, cache, sink) = (Arc::clone(&shared), Arc::clone(&cache), sink.clone());
            workers.push(
                std::thread::Builder::new()
                    .name(format!("files-thumb-{i}"))
                    .spawn(move || work(&shared, &cache, &sink))?,
            );
        }
        Ok(Self { shared, workers })
    }

    pub fn request(&self, r: Request) {
        let Ok(mut q) = self.shared.queue.lock() else {
            return;
        };
        if q.jobs.len() >= QUEUE_MAX {
            q.jobs.pop_front();
        }
        q.jobs.push_back(r);
        drop(q);
        self.shared.wake.notify_one();
    }

    /// Forget everything not started yet, after leaving a folder.
    pub fn clear(&self) {
        if let Ok(mut q) = self.shared.queue.lock() {
            q.jobs.clear();
        }
    }
}

impl Drop for Thumbnailer {
    fn drop(&mut self) {
        if let Ok(mut q) = self.shared.queue.lock() {
            q.quit = true;
            q.jobs.clear();
        }
        self.shared.wake.notify_all();
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
    }
}

fn work(shared: &Shared, cache: &ThumbnailCache, sink: &dyn Fn(Done) -> bool) {
    loop {
        let job = {
            let Ok(mut q) = shared.queue.lock() else {
                return;
            };
            loop {
                if q.quit {
                    return;
                }
                if let Some(j) = q.jobs.pop_back() {
                    break j;
                }
                q = match shared.wake.wait(q) {
                    Ok(q) => q,
                    Err(_) => return,
                };
            }
        };
        let image = make(cache, &job).map(Arc::new);
        if !sink(Done {
            path: job.path,
            px: job.px,
            image,
        }) {
            return;
        }
    }
}

fn make(cache: &ThumbnailCache, job: &Request) -> Option<Pixmap> {
    let size = ThumbSize::for_pixels(job.px);
    let file = match cache.lookup(&job.path, size) {
        ThumbState::Valid(p) => p,
        ThumbState::Failed => return None,
        ThumbState::Missing => cache.generate(&job.path, &job.mime, size).ok()?,
    };
    let full = decode_png(&file)?;
    Some(fit(&full, job.px))
}

/// Whether a file gets a thumbnail at all: a type the cache can read, not
/// a thumbnail itself.
pub fn wanted(path: &Path, mime: &str, cache_root: &Path) -> bool {
    thumbnails::is_supported(mime) && !path.starts_with(cache_root)
}

/// Read a PNG into a premultiplied pixmap.
pub fn decode_png(path: &Path) -> Option<Pixmap> {
    let file = std::fs::File::open(path).ok()?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let (w, h) = (info.width, info.height);
    // Thumbnails are at most 1024 px; anything bigger is not one.
    if w == 0 || h == 0 || w > 2048 || h > 2048 {
        return None;
    }
    let mut pixmap = Pixmap::new(w, h)?;
    let px = pixmap.pixels_mut();
    let channels = info.color_type.samples();
    for (i, out) in px.iter_mut().enumerate() {
        let s = &buf[i * channels..(i + 1) * channels];
        let (r, g, b, a) = match channels {
            1 => (s[0], s[0], s[0], 255),
            2 => (s[0], s[0], s[0], s[1]),
            3 => (s[0], s[1], s[2], 255),
            _ => (s[0], s[1], s[2], s[3]),
        };
        *out = tiny_skia::ColorU8::from_rgba(r, g, b, a).premultiply();
    }
    Some(pixmap)
}

/// Scale `src` to fit into `edge` × `edge`, never up. Halving first keeps
/// big reductions from aliasing; the last step is bicubic.
pub fn fit(src: &Pixmap, edge: u32) -> Pixmap {
    let edge = edge.max(1);
    let mut cur = src.clone();
    while cur.width() >= edge * 4 && cur.height() >= 4 {
        let Some(half) = halve(&cur) else {
            break;
        };
        cur = half;
    }
    let scale = (edge as f32 / cur.width().max(cur.height()) as f32).min(1.0);
    if scale >= 1.0 {
        return cur;
    }
    let w = ((cur.width() as f32 * scale).round() as u32).max(1);
    let h = ((cur.height() as f32 * scale).round() as u32).max(1);
    let Some(mut out) = Pixmap::new(w, h) else {
        return cur;
    };
    let paint = PixmapPaint {
        quality: FilterQuality::Bicubic,
        ..PixmapPaint::default()
    };
    let sx = w as f32 / cur.width() as f32;
    let sy = h as f32 / cur.height() as f32;
    out.draw_pixmap(
        0,
        0,
        cur.as_ref(),
        &paint,
        Transform::from_scale(sx, sy),
        None,
    );
    out
}

/// Average 2 × 2 blocks.
fn halve(src: &Pixmap) -> Option<Pixmap> {
    let (w, h) = (src.width() / 2, src.height() / 2);
    let mut out = Pixmap::new(w.max(1), h.max(1))?;
    let sw = src.width() as usize;
    let s = src.pixels();
    let o = out.pixels_mut();
    for y in 0..h as usize {
        for x in 0..w as usize {
            let p = [
                s[2 * y * sw + 2 * x],
                s[2 * y * sw + 2 * x + 1],
                s[(2 * y + 1) * sw + 2 * x],
                s[(2 * y + 1) * sw + 2 * x + 1],
            ];
            let avg = |f: fn(&tiny_skia::PremultipliedColorU8) -> u8| {
                ((p.iter().map(|c| u32::from(f(c))).sum::<u32>() + 2) / 4) as u8
            };
            let (r, g, b, a) = (
                avg(|c| c.red()),
                avg(|c| c.green()),
                avg(|c| c.blue()),
                avg(|c| c.alpha()),
            );
            // Averages of premultiplied colours stay premultiplied.
            if let Some(c) = tiny_skia::PremultipliedColorU8::from_rgba(r, g, b, a) {
                o[y * w as usize + x] = c;
            }
        }
    }
    Some(out)
}

#[derive(Debug, Clone)]
enum Slot {
    Waiting,
    Ready(Arc<Pixmap>),
    None,
}

#[derive(Debug)]
struct Held {
    px: u32,
    slot: Slot,
    /// Clock value of the last paint that used it.
    used: u64,
}

/// Results by file, kept within a memory bound.
///
/// Lookups happen for every visible cell on every frame, so they only
/// bump a counter; the scan for the least recently used image happens
/// when a new one pushes the store over its bound.
#[derive(Debug, Default)]
pub struct ThumbStore {
    slots: HashMap<PathBuf, Held>,
    clock: u64,
    bytes: usize,
    limit: usize,
}

impl ThumbStore {
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            ..Self::default()
        }
    }

    /// The image for `path` at `px`, if ready. `Err(true)` means ask for
    /// it, `Err(false)` means wait or give up.
    pub fn get(&mut self, path: &Path, px: u32) -> Result<Arc<Pixmap>, bool> {
        self.clock += 1;
        match self.slots.get_mut(path) {
            Some(h) if h.px == px => {
                h.used = self.clock;
                match &h.slot {
                    Slot::Ready(img) => Ok(Arc::clone(img)),
                    Slot::Waiting | Slot::None => Err(false),
                }
            }
            _ => {
                // A different size replaces the old image.
                self.forget(path);
                self.slots.insert(
                    path.to_path_buf(),
                    Held {
                        px,
                        slot: Slot::Waiting,
                        used: self.clock,
                    },
                );
                Err(true)
            }
        }
    }

    pub fn put(&mut self, done: Done) {
        self.forget(&done.path);
        self.clock += 1;
        let slot = match done.image {
            Some(img) => {
                self.bytes += img.data().len();
                Slot::Ready(img)
            }
            None => Slot::None,
        };
        self.slots.insert(
            done.path.clone(),
            Held {
                px: done.px,
                slot,
                used: self.clock,
            },
        );
        while self.bytes > self.limit {
            let oldest = self
                .slots
                .iter()
                .filter(|(p, h)| matches!(h.slot, Slot::Ready(_)) && **p != done.path)
                .min_by_key(|(_, h)| h.used)
                .map(|(p, _)| p.clone());
            match oldest {
                Some(p) => self.forget(&p),
                None => break,
            }
        }
    }

    /// Drop the entry of a changed file so it is made again.
    pub fn forget(&mut self, path: &Path) {
        if let Some(Held {
            slot: Slot::Ready(img),
            ..
        }) = self.slots.remove(path)
        {
            self.bytes = self.bytes.saturating_sub(img.data().len());
        }
    }

    /// Forget requests that never came back (the queue was cleared).
    pub fn drop_waiting(&mut self) {
        self.slots.retain(|_, h| !matches!(h.slot, Slot::Waiting));
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32) -> Pixmap {
        let mut p = Pixmap::new(w, h).unwrap_or_else(|| panic!("pixmap"));
        p.fill(tiny_skia::Color::from_rgba8(200, 40, 80, 255));
        p
    }

    #[test]
    fn fits_without_enlarging() {
        let p = fit(&solid(256, 128), 64);
        assert_eq!((p.width(), p.height()), (64, 32));
        let c = p.pixel(30, 15).unwrap_or_else(|| panic!("pixel"));
        assert!((i32::from(c.red()) - 200).abs() <= 2 && c.alpha() == 255);
        let p = fit(&solid(40, 20), 64);
        assert_eq!((p.width(), p.height()), (40, 20));
        let p = fit(&solid(1024, 3), 48);
        assert_eq!((p.width(), p.height()), (48, 1));
    }

    #[test]
    fn store_asks_once_and_stays_bounded() {
        let mut s = ThumbStore::new(64 * 64 * 4 * 2);
        let a = Path::new("/a.png");
        assert_eq!(s.get(a, 64).err(), Some(true));
        assert_eq!(s.get(a, 64).err(), Some(false));
        let img = Arc::new(solid(64, 64));
        for name in ["/a.png", "/b.png", "/c.png"] {
            s.put(Done {
                path: PathBuf::from(name),
                px: 64,
                image: Some(Arc::clone(&img)),
            });
        }
        assert_eq!(s.bytes(), 64 * 64 * 4 * 2);
        assert!(s.get(Path::new("/c.png"), 64).is_ok());
        // The oldest went first.
        assert_eq!(s.get(a, 64).err(), Some(true));
        // Another size is another request.
        assert_eq!(s.get(Path::new("/c.png"), 96).err(), Some(true));
        s.forget(Path::new("/b.png"));
        assert_eq!(s.bytes(), 0);
    }

    #[test]
    fn generates_through_the_cache() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let src = dir.path().join("bild.png");
        let file = std::fs::File::create(&src).unwrap_or_else(|e| panic!("{e}"));
        let mut enc = png::Encoder::new(file, 300, 200);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().unwrap_or_else(|e| panic!("{e}"));
        w.write_image_data(&vec![90u8; 300 * 200 * 3])
            .unwrap_or_else(|e| panic!("{e}"));
        drop(w);
        let cache = ThumbnailCache::with_root(dir.path().join("cache"));
        let (tx, rx) = std::sync::mpsc::channel();
        let t = Thumbnailer::new(cache, 1, move |d| tx.send(d).is_ok())
            .unwrap_or_else(|e| panic!("{e}"));
        t.request(Request {
            path: src.clone(),
            mime: "image/png".into(),
            px: 96,
        });
        let done = rx
            .recv_timeout(std::time::Duration::from_secs(20))
            .unwrap_or_else(|e| panic!("{e}"));
        let img = done.image.unwrap_or_else(|| panic!("no image"));
        assert_eq!((img.width(), img.height()), (96, 64));
        assert!(wanted(&src, "image/png", &dir.path().join("cache")));
        assert!(!wanted(
            &dir.path().join("cache/x.png"),
            "image/png",
            &dir.path().join("cache")
        ));
    }
}
