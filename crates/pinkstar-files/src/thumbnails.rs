// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Thumbnail Managing Standard 0.9: cache lookup and generation for raster
//! images and SVG, with a small worker pool.

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use image::ImageDecoder;
use pinkstar_xdg::basedir::BaseDirs;
use pinkstar_xdg::uri::path_to_uri;

use crate::md5;

/// Name under `fail/` that marks failures of this implementation.
const APP_ID: &str = concat!("pinkstar-files-", env!("CARGO_PKG_VERSION"));

/// Files larger than this are not decoded: a thumbnail is not worth
/// reading hundreds of megabytes in the background.
const MAX_SOURCE_BYTES: u64 = 128 << 20;

/// Standard thumbnail sizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThumbSize {
    /// 128 px, `normal/`.
    Normal,
    /// 256 px, `large/`.
    Large,
    /// 512 px, `x-large/`.
    XLarge,
    /// 1024 px, `xx-large/`.
    XxLarge,
}

impl ThumbSize {
    /// Edge length in pixels.
    pub fn pixels(self) -> u32 {
        match self {
            ThumbSize::Normal => 128,
            ThumbSize::Large => 256,
            ThumbSize::XLarge => 512,
            ThumbSize::XxLarge => 1024,
        }
    }

    /// Directory name in the cache.
    pub fn dir_name(self) -> &'static str {
        match self {
            ThumbSize::Normal => "normal",
            ThumbSize::Large => "large",
            ThumbSize::XLarge => "x-large",
            ThumbSize::XxLarge => "xx-large",
        }
    }

    /// The smallest standard size that covers `pixels` (for HiDPI views).
    pub fn for_pixels(pixels: u32) -> Self {
        match pixels {
            0..=128 => ThumbSize::Normal,
            129..=256 => ThumbSize::Large,
            257..=512 => ThumbSize::XLarge,
            _ => ThumbSize::XxLarge,
        }
    }
}

/// State of the cache for one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThumbState {
    /// An up-to-date thumbnail exists.
    Valid(PathBuf),
    /// Generation failed before for this exact file version; do not retry.
    Failed,
    /// No thumbnail, or one for an older version of the file.
    Missing,
}

/// Error while generating a thumbnail.
#[derive(Debug)]
pub enum ThumbError {
    /// Reading the source or writing the cache failed.
    Io(io::Error),
    /// The file could not be decoded; a failure marker was written.
    Decode(String),
    /// The type is not supported, or the file is inside the cache.
    Unsupported,
}

impl fmt::Display for ThumbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ThumbError::Io(e) => write!(f, "{e}"),
            ThumbError::Decode(e) => write!(f, "cannot decode image: {e}"),
            ThumbError::Unsupported => write!(f, "no thumbnail for this file type"),
        }
    }
}

impl std::error::Error for ThumbError {}

impl From<io::Error> for ThumbError {
    fn from(e: io::Error) -> Self {
        ThumbError::Io(e)
    }
}

/// True for MIME types this module can thumbnail.
pub fn is_supported(mime: &str) -> bool {
    matches!(
        mime,
        "image/png"
            | "image/jpeg"
            | "image/gif"
            | "image/webp"
            | "image/bmp"
            | "image/x-bmp"
            | "image/x-ms-bmp"
            | "image/svg+xml"
    )
}

/// The thumbnail cache below `$XDG_CACHE_HOME/thumbnails`.
#[derive(Debug, Clone)]
pub struct ThumbnailCache {
    root: PathBuf,
}

struct Source {
    uri: String,
    mtime: i64,
    size: u64,
}

impl ThumbnailCache {
    /// The cache of the current user.
    pub fn new(base: &BaseDirs) -> Self {
        Self::with_root(base.cache_home.join("thumbnails"))
    }

    /// A cache in an explicit directory.
    pub fn with_root(root: PathBuf) -> Self {
        Self { root }
    }

    /// The cache directory.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Cache file for a URI and size: `<size>/<md5 of uri>.png`.
    pub fn path_for_uri(&self, uri: &str, size: ThumbSize) -> PathBuf {
        self.root
            .join(size.dir_name())
            .join(format!("{}.png", md5::hex_digest(uri.as_bytes())))
    }

    /// Failure marker for a URI.
    pub fn fail_path_for_uri(&self, uri: &str) -> PathBuf {
        self.root
            .join("fail")
            .join(APP_ID)
            .join(format!("{}.png", md5::hex_digest(uri.as_bytes())))
    }

    fn source(&self, file: &Path) -> io::Result<Source> {
        let abs = if file.is_absolute() {
            file.to_path_buf()
        } else {
            std::env::current_dir()?.join(file)
        };
        let meta = fs::metadata(&abs)?;
        let uri = path_to_uri(&abs)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a local path"))?;
        Ok(Source {
            uri,
            mtime: meta.mtime(),
            size: meta.len(),
        })
    }

    /// Checks the cache for a file.
    pub fn lookup(&self, file: &Path, size: ThumbSize) -> ThumbState {
        let Ok(src) = self.source(file) else {
            return ThumbState::Missing;
        };
        // A larger cached size is as good as the requested one: the UI scales
        // it down.
        let sizes = [
            ThumbSize::Normal,
            ThumbSize::Large,
            ThumbSize::XLarge,
            ThumbSize::XxLarge,
        ];
        for s in sizes.iter().filter(|s| s.pixels() >= size.pixels()) {
            let p = self.path_for_uri(&src.uri, *s);
            if is_valid(&p, &src) {
                return ThumbState::Valid(p);
            }
        }
        if is_valid(&self.fail_path_for_uri(&src.uri), &src) {
            return ThumbState::Failed;
        }
        ThumbState::Missing
    }

    /// Generates a thumbnail (if there is no valid one yet) and returns
    /// its path.
    pub fn generate(
        &self,
        file: &Path,
        mime: &str,
        size: ThumbSize,
    ) -> Result<PathBuf, ThumbError> {
        if !is_supported(mime) {
            return Err(ThumbError::Unsupported);
        }
        let src = self.source(file)?;
        // Thumbnails of thumbnails would grow the cache forever.
        if file.starts_with(&self.root) {
            return Err(ThumbError::Unsupported);
        }
        let target = self.path_for_uri(&src.uri, size);
        if is_valid(&target, &src) {
            return Ok(target);
        }
        if src.size > MAX_SOURCE_BYTES {
            return Err(ThumbError::Unsupported);
        }
        let decoded = if mime == "image/svg+xml" {
            render_svg(file, size.pixels())
        } else {
            decode_raster(file, size.pixels())
        };
        match decoded {
            Ok((w, h, rgba)) => {
                write_png(&target, w, h, &rgba, &src, Some(mime))?;
                Ok(target)
            }
            Err(DecodeErr::Io(e)) => Err(ThumbError::Io(e)),
            Err(DecodeErr::Bad(msg)) => {
                // Remember the failure so the file is not decoded again until
                // it changes; the spec's fail marker is a tiny PNG with the
                // same metadata.
                let _ = write_png(
                    &self.fail_path_for_uri(&src.uri),
                    1,
                    1,
                    &[0, 0, 0, 0],
                    &src,
                    None,
                );
                Err(ThumbError::Decode(msg))
            }
        }
    }

    /// Removes cached thumbnails of a file, e.g. after it was deleted.
    pub fn forget(&self, file: &Path) {
        let Ok(abs) = std::path::absolute(file) else {
            return;
        };
        let Some(uri) = path_to_uri(&abs) else {
            return;
        };
        for s in [
            ThumbSize::Normal,
            ThumbSize::Large,
            ThumbSize::XLarge,
            ThumbSize::XxLarge,
        ] {
            let _ = fs::remove_file(self.path_for_uri(&uri, s));
        }
        let _ = fs::remove_file(self.fail_path_for_uri(&uri));
    }
}

/// Reads the `tEXt` (and `iTXt`) chunks of a PNG.
pub fn read_png_text(path: &Path) -> Option<Vec<(String, String)>> {
    let f = File::open(path).ok()?;
    let decoder = png::Decoder::new(io::BufReader::new(f));
    let reader = decoder.read_info().ok()?;
    let info = reader.info();
    let mut out: Vec<(String, String)> = info
        .uncompressed_latin1_text
        .iter()
        .map(|c| (c.keyword.clone(), c.text.clone()))
        .collect();
    for c in &info.utf8_text {
        if let Ok(t) = c.get_text() {
            out.push((c.keyword.clone(), t));
        }
    }
    Some(out)
}

fn is_valid(thumb: &Path, src: &Source) -> bool {
    let Some(text) = read_png_text(thumb) else {
        return false;
    };
    let get = |k: &str| {
        text.iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.as_str())
    };
    let uri_ok = get("Thumb::URI") == Some(src.uri.as_str());
    let mtime_ok =
        get("Thumb::MTime").and_then(|v| v.trim().parse::<i64>().ok()) == Some(src.mtime);
    // Thumb::Size is optional; when present it must match too.
    let size_ok = get("Thumb::Size").is_none_or(|v| v.trim().parse::<u64>().ok() == Some(src.size));
    uri_ok && mtime_ok && size_ok
}

enum DecodeErr {
    Io(io::Error),
    Bad(String),
}

fn decode_raster(file: &Path, max: u32) -> Result<(u32, u32, Vec<u8>), DecodeErr> {
    let mut reader = image::ImageReader::open(file)
        .map_err(DecodeErr::Io)?
        .with_guessed_format()
        .map_err(DecodeErr::Io)?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(256 << 20);
    limits.max_image_width = Some(30_000);
    limits.max_image_height = Some(30_000);
    reader.limits(limits);
    let mut decoder = reader
        .into_decoder()
        .map_err(|e| DecodeErr::Bad(e.to_string()))?;
    let orientation = decoder.orientation().ok();
    let mut img =
        image::DynamicImage::from_decoder(decoder).map_err(|e| DecodeErr::Bad(e.to_string()))?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    // Never upscale: a small image is its own thumbnail.
    if img.width() > max || img.height() > max {
        img = img.thumbnail(max, max);
    }
    let rgba = img.to_rgba8();
    Ok((rgba.width(), rgba.height(), rgba.into_raw()))
}

fn render_svg(file: &Path, max: u32) -> Result<(u32, u32, Vec<u8>), DecodeErr> {
    use resvg::tiny_skia::{Pixmap, Transform};
    let data = fs::read(file).map_err(DecodeErr::Io)?;
    let tree = resvg::usvg::Tree::from_data(
        &data,
        &resvg::usvg::Options::default(),
        &resvg::usvg::Resolvers::default(),
    )
    .map_err(|e| DecodeErr::Bad(e.to_string()))?;
    let view = tree.size();
    let (vw, vh) = (view.width(), view.height());
    if vw <= 0.0 || vh <= 0.0 {
        return Err(DecodeErr::Bad("empty SVG".into()));
    }
    // Vector graphics scale freely, so they always fill the thumbnail size.
    let scale = max as f32 / vw.max(vh);
    let w = ((vw * scale).round() as u32).clamp(1, max);
    let h = ((vh * scale).round() as u32).clamp(1, max);
    let mut pixmap = Pixmap::new(w, h).ok_or_else(|| DecodeErr::Bad("bad size".into()))?;
    resvg::render(
        &tree,
        Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    // PNG stores straight alpha; tiny-skia works premultiplied.
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for p in pixmap.pixels() {
        let c = p.demultiply();
        rgba.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    Ok((w, h, rgba))
}

fn ensure_dir(dir: &Path) -> io::Result<()> {
    // The cache is private: other users must not see what one looked at.
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

fn write_png(
    path: &Path,
    w: u32,
    h: u32,
    rgba: &[u8],
    src: &Source,
    mime: Option<&str>,
) -> Result<(), ThumbError> {
    let dir = path.parent().unwrap_or(Path::new("/"));
    ensure_dir(dir)?;
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let tmp = dir.join(format!(
        ".{}.{}-{}.tmp",
        path.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| -> Result<(), ThumbError> {
        let f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        let mut enc = png::Encoder::new(BufWriter::new(f), w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let text = |e: png::EncodingError| ThumbError::Io(io::Error::other(e));
        enc.add_text_chunk("Thumb::URI".into(), src.uri.clone())
            .map_err(text)?;
        enc.add_text_chunk("Thumb::MTime".into(), src.mtime.to_string())
            .map_err(text)?;
        enc.add_text_chunk("Thumb::Size".into(), src.size.to_string())
            .map_err(text)?;
        if let Some(m) = mime {
            enc.add_text_chunk("Thumb::Mimetype".into(), m.to_owned())
                .map_err(text)?;
        }
        enc.add_text_chunk("Software".into(), "PinkStarOS".into())
            .map_err(text)?;
        let mut writer = enc.write_header().map_err(text)?;
        writer.write_image_data(rgba).map_err(text)?;
        writer.finish().map_err(text)?;
        // Readers must never see a half-written thumbnail: write aside and
        // rename into place.
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// A request for the pool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThumbRequest {
    /// The file.
    pub path: PathBuf,
    /// Its MIME type.
    pub mime: String,
    /// Wanted size.
    pub size: ThumbSize,
}

/// A finished request.
#[derive(Debug)]
pub struct ThumbResult {
    /// The request.
    pub request: ThumbRequest,
    /// The thumbnail path, or why there is none.
    pub result: Result<PathBuf, ThumbError>,
}

struct Job {
    generation: u64,
    request: ThumbRequest,
}

/// A fixed set of worker threads generating thumbnails.
///
/// The UI submits requests for the visible files and polls finished
/// results. When the user leaves a folder, [`cancel_pending`](Self::cancel_pending)
/// drops everything still queued, so the workers move on to the new folder
/// at once.
pub struct ThumbnailPool {
    tx: Option<Sender<Job>>,
    results: Receiver<ThumbResult>,
    generation: Arc<AtomicU64>,
    workers: Vec<JoinHandle<()>>,
}

impl ThumbnailPool {
    /// Starts `threads` workers (at least one).
    pub fn new(cache: ThumbnailCache, threads: usize) -> io::Result<Self> {
        let (tx, rx) = mpsc::channel::<Job>();
        let (rtx, results) = mpsc::channel::<ThumbResult>();
        let rx = Arc::new(Mutex::new(rx));
        let generation = Arc::new(AtomicU64::new(0));
        let cache = Arc::new(cache);
        let mut workers = Vec::new();
        for i in 0..threads.max(1) {
            let rx = Arc::clone(&rx);
            let rtx = rtx.clone();
            let generation = Arc::clone(&generation);
            let cache = Arc::clone(&cache);
            let handle = std::thread::Builder::new()
                .name(format!("pinkstar-thumb-{i}"))
                .spawn(move || loop {
                    let job = {
                        let Ok(guard) = rx.lock() else {
                            return;
                        };
                        match guard.recv() {
                            Ok(j) => j,
                            Err(_) => return,
                        }
                    };
                    if job.generation != generation.load(Ordering::Relaxed) {
                        continue;
                    }
                    let r = &job.request;
                    let result = match cache.lookup(&r.path, r.size) {
                        ThumbState::Valid(p) => Ok(p),
                        ThumbState::Failed => Err(ThumbError::Decode("failed before".into())),
                        ThumbState::Missing => cache.generate(&r.path, &r.mime, r.size),
                    };
                    if rtx
                        .send(ThumbResult {
                            request: job.request,
                            result,
                        })
                        .is_err()
                    {
                        return;
                    }
                })?;
            workers.push(handle);
        }
        Ok(Self {
            tx: Some(tx),
            results,
            generation,
            workers,
        })
    }

    /// Queues a request.
    pub fn submit(&self, request: ThumbRequest) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Job {
                generation: self.generation.load(Ordering::Relaxed),
                request,
            });
        }
    }

    /// Drops all queued requests (running ones still finish).
    pub fn cancel_pending(&self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
    }

    /// A finished result, if any, without waiting.
    pub fn try_result(&self) -> Option<ThumbResult> {
        self.results.try_recv().ok()
    }

    /// Waits up to `timeout` for a finished result.
    pub fn result_timeout(&self, timeout: Duration) -> Option<ThumbResult> {
        self.results.recv_timeout(timeout).ok()
    }
}

impl Drop for ThumbnailPool {
    fn drop(&mut self) {
        self.cancel_pending();
        // Closing the queue ends the worker loops.
        self.tx = None;
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn write_test_png(path: &Path, w: u32, h: u32) {
        let img = image::RgbaImage::from_fn(w, h, |x, y| {
            image::Rgba([(x % 256) as u8, (y % 256) as u8, 128, 255])
        });
        img.save(path).unwrap();
    }

    #[test]
    fn cache_paths_follow_the_spec() {
        let c = ThumbnailCache::with_root(PathBuf::from("/cache/thumbnails"));
        assert_eq!(
            c.path_for_uri("file:///home/jens/photos/me.png", ThumbSize::Normal),
            PathBuf::from("/cache/thumbnails/normal/c6ee772d9e49320e97ec29a7eb5b1697.png")
        );
        assert!(c
            .fail_path_for_uri("file:///x")
            .to_string_lossy()
            .starts_with("/cache/thumbnails/fail/pinkstar-files-"));
        assert_eq!(ThumbSize::for_pixels(200), ThumbSize::Large);
    }

    #[test]
    fn generate_validate_and_invalidate() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = ThumbnailCache::with_root(tmp.path().join("cache"));
        let img = tmp.path().join("photo one.png");
        write_test_png(&img, 400, 200);
        assert_eq!(cache.lookup(&img, ThumbSize::Normal), ThumbState::Missing);
        let thumb = cache
            .generate(&img, "image/png", ThumbSize::Normal)
            .unwrap();
        let decoded = image::open(&thumb).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (128, 64));
        let text = read_png_text(&thumb).unwrap();
        let uri = path_to_uri(&img).unwrap();
        assert!(text.contains(&("Thumb::URI".into(), uri)));
        assert!(text.iter().any(|(k, _)| k == "Thumb::MTime"));
        assert_eq!(
            cache.lookup(&img, ThumbSize::Normal),
            ThumbState::Valid(thumb.clone())
        );
        // A large thumbnail is not covered by a normal one.
        assert_eq!(cache.lookup(&img, ThumbSize::Large), ThumbState::Missing);
        // Changing the file invalidates the thumbnail.
        let f = File::options().write(true).open(&img).unwrap();
        f.set_modified(std::time::SystemTime::now() + Duration::from_secs(10))
            .unwrap();
        assert_eq!(cache.lookup(&img, ThumbSize::Normal), ThumbState::Missing);
        cache
            .generate(&img, "image/png", ThumbSize::Normal)
            .unwrap();
        assert!(matches!(
            cache.lookup(&img, ThumbSize::Normal),
            ThumbState::Valid(_)
        ));
        let mode = fs::metadata(&thumb).unwrap().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(
            fs::metadata(thumb.parent().unwrap()).unwrap().mode() & 0o777,
            0o700
        );
        cache.forget(&img);
        assert_eq!(cache.lookup(&img, ThumbSize::Normal), ThumbState::Missing);
    }

    #[test]
    fn small_images_are_not_upscaled_and_formats() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = ThumbnailCache::with_root(tmp.path().join("cache"));
        let small = tmp.path().join("small.bmp");
        image::RgbImage::from_pixel(10, 20, image::Rgb([1, 2, 3]))
            .save(&small)
            .unwrap();
        let t = cache
            .generate(&small, "image/bmp", ThumbSize::Large)
            .unwrap();
        let d = image::open(t).unwrap();
        assert_eq!((d.width(), d.height()), (10, 20));
        let jpg = tmp.path().join("p.jpg");
        image::RgbImage::from_pixel(300, 300, image::Rgb([200, 0, 0]))
            .save(&jpg)
            .unwrap();
        let t = cache
            .generate(&jpg, "image/jpeg", ThumbSize::Normal)
            .unwrap();
        assert_eq!(image::open(t).unwrap().width(), 128);
        let gif = tmp.path().join("a.gif");
        image::RgbaImage::from_pixel(64, 32, image::Rgba([0, 0, 255, 255]))
            .save(&gif)
            .unwrap();
        assert!(cache.generate(&gif, "image/gif", ThumbSize::Normal).is_ok());
    }

    #[test]
    fn svg_thumbnail() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = ThumbnailCache::with_root(tmp.path().join("cache"));
        let svg = tmp.path().join("logo.svg");
        fs::write(&svg, br##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10" fill="#ff3d81"/></svg>"##).unwrap();
        let t = cache
            .generate(&svg, "image/svg+xml", ThumbSize::Normal)
            .unwrap();
        let d = image::open(t).unwrap().to_rgba8();
        assert_eq!((d.width(), d.height()), (128, 64));
        assert_eq!(d.get_pixel(64, 32).0, [0xff, 0x3d, 0x81, 0xff]);
    }

    #[test]
    fn broken_images_get_a_fail_marker() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = ThumbnailCache::with_root(tmp.path().join("cache"));
        let bad = tmp.path().join("bad.png");
        fs::write(&bad, b"\x89PNG\r\n\x1a\nthis is not really a png").unwrap();
        assert!(matches!(
            cache.generate(&bad, "image/png", ThumbSize::Normal),
            Err(ThumbError::Decode(_))
        ));
        assert_eq!(cache.lookup(&bad, ThumbSize::Normal), ThumbState::Failed);
        let bad_svg = tmp.path().join("bad.svg");
        fs::write(&bad_svg, b"<svg").unwrap();
        assert!(matches!(
            cache.generate(&bad_svg, "image/svg+xml", ThumbSize::Normal),
            Err(ThumbError::Decode(_))
        ));
        assert!(matches!(
            cache.generate(&bad, "application/pdf", ThumbSize::Normal),
            Err(ThumbError::Unsupported)
        ));
        assert!(cache
            .generate(
                &tmp.path().join("missing.png"),
                "image/png",
                ThumbSize::Normal
            )
            .is_err());
    }

    #[test]
    fn pool_generates_and_cancels() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = ThumbnailCache::with_root(tmp.path().join("cache"));
        let mut paths = Vec::new();
        for i in 0..6 {
            let p = tmp.path().join(format!("{i}.png"));
            write_test_png(&p, 300, 300);
            paths.push(p);
        }
        let pool = ThumbnailPool::new(cache.clone(), 2).unwrap();
        for p in &paths {
            pool.submit(ThumbRequest {
                path: p.clone(),
                mime: "image/png".into(),
                size: ThumbSize::Normal,
            });
        }
        let mut done = 0;
        while done < paths.len() {
            let r = pool
                .result_timeout(Duration::from_secs(30))
                .expect("result");
            assert!(r.result.is_ok());
            done += 1;
        }
        pool.cancel_pending();
        assert!(pool.try_result().is_none());
        drop(pool);
        for p in &paths {
            assert!(matches!(
                cache.lookup(p, ThumbSize::Normal),
                ThumbState::Valid(_)
            ));
        }
    }
}
