// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Decoding real files of every format, limits and the loader.

use std::{
    io::Cursor,
    path::{Path, PathBuf},
    time::Duration,
};

use image::{codecs::gif::GifEncoder, Delay, Frame, ImageFormat, Rgba, RgbaImage};
use pinkstar_imageview::{
    decode_bytes, decode_file, DecodeOptions, Folder, Format, ImageError, Limits, Loader,
    Orientation,
};

fn pattern(w: u32, h: u32) -> RgbaImage {
    RgbaImage::from_fn(w, h, |x, y| Rgba([(x * 7) as u8, (y * 5) as u8, 90, 255]))
}

fn encode(img: &RgbaImage, f: ImageFormat) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    let dynimg = if matches!(f, ImageFormat::Jpeg) {
        image::DynamicImage::ImageRgb8(image::DynamicImage::ImageRgba8(img.clone()).to_rgb8())
    } else {
        image::DynamicImage::ImageRgba8(img.clone())
    };
    dynimg
        .write_to(&mut out, f)
        .unwrap_or_else(|e| panic!("encode {f:?}: {e}"));
    out.into_inner()
}

fn ok(r: pinkstar_imageview::Result<pinkstar_imageview::Decoded>) -> pinkstar_imageview::Decoded {
    r.unwrap_or_else(|e| panic!("decode: {e}"))
}

#[test]
fn every_format() {
    let img = pattern(40, 30);
    for (f, fmt) in [
        (ImageFormat::Png, Format::Png),
        (ImageFormat::Jpeg, Format::Jpeg),
        (ImageFormat::Gif, Format::Gif),
        (ImageFormat::WebP, Format::WebP),
        (ImageFormat::Bmp, Format::Bmp),
        (ImageFormat::Ico, Format::Ico),
        (ImageFormat::Tiff, Format::Tiff),
    ] {
        let bytes = encode(&img, f);
        let d = ok(decode_bytes(&bytes, None, &DecodeOptions::default()));
        assert_eq!(d.format, fmt);
        assert_eq!(d.image.dimensions(), (40, 30), "{fmt:?}");
        assert_eq!(d.full_size, (40, 30));
        if matches!(fmt, Format::Png | Format::Bmp | Format::WebP | Format::Tiff) {
            assert_eq!(d.image, img, "{fmt:?} is lossless");
        }
    }
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10" fill="#ff3d81"/></svg>"##;
    let d = ok(decode_bytes(svg, Some("x.svg"), &DecodeOptions::default()));
    assert_eq!((d.format, d.image.dimensions()), (Format::Svg, (20, 10)));
    assert_eq!(d.image.get_pixel(5, 5), &Rgba([0xff, 0x3d, 0x81, 0xff]));
    let big = ok(decode_bytes(
        svg,
        None,
        &DecodeOptions {
            target: Some((400, 400)),
            ..DecodeOptions::default()
        },
    ));
    assert_eq!(big.image.dimensions(), (400, 200));
    assert_eq!(big.full_size, (20, 10));
    assert!(matches!(
        decode_bytes(b"not an image", None, &DecodeOptions::default()),
        Err(ImageError::Unsupported)
    ));
    assert!(matches!(
        decode_bytes(b"\x89PNG\r\n\x1a\ngarbage", None, &DecodeOptions::default()),
        Err(ImageError::Decode(_) | ImageError::Io(_))
    ));
}

#[test]
fn target_size_and_jpeg_scaling() {
    let bytes = encode(&pattern(1600, 1200), ImageFormat::Jpeg);
    let d = ok(decode_bytes(
        &bytes,
        None,
        &DecodeOptions {
            target: Some((200, 200)),
            ..DecodeOptions::default()
        },
    ));
    assert_eq!(d.image.dimensions(), (200, 150));
    assert_eq!(d.full_size, (1600, 1200));
    let png = encode(&pattern(300, 100), ImageFormat::Png);
    let d = ok(decode_bytes(
        &png,
        None,
        &DecodeOptions {
            target: Some((150, 150)),
            ..DecodeOptions::default()
        },
    ));
    assert_eq!(d.image.dimensions(), (150, 50));
}

#[test]
fn memory_limit_refuses_bombs() {
    // A valid PNG header claiming 60000×60000 pixels (14 GB): refused
    // before any pixel buffer exists.
    let mut bomb = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut bomb, 60_000, 60_000);
        enc.set_color(png::ColorType::Rgba);
        let mut w = enc.write_header().unwrap_or_else(|e| panic!("header: {e}"));
        // A tiny compressed stream: real bombs are small files.
        w.write_chunk(png::chunk::IDAT, b"\x78\x9c\x03\x00\x00\x00\x00\x01")
            .unwrap_or_else(|e| panic!("idat: {e}"));
        drop(w);
    }
    match decode_bytes(&bomb, None, &DecodeOptions::default()) {
        Err(ImageError::TooLarge { width, height, .. }) => {
            assert_eq!((width, height), (60_000, 60_000))
        }
        other => panic!(
            "PNG bomb not refused: {:?}",
            other.map(|d| d.image.dimensions())
        ),
    }
    // The same for a JPEG whose frame header claims 65000×65000.
    let mut jpeg = encode(&pattern(16, 16), ImageFormat::Jpeg);
    let sof = jpeg
        .windows(2)
        .position(|w| w == [0xFF, 0xC0])
        .unwrap_or_else(|| panic!("no SOF0"));
    jpeg[sof + 5..sof + 7].copy_from_slice(&65_000u16.to_be_bytes());
    jpeg[sof + 7..sof + 9].copy_from_slice(&65_000u16.to_be_bytes());
    assert!(matches!(
        decode_bytes(&jpeg, None, &DecodeOptions::default()),
        Err(ImageError::TooLarge {
            width: 65_000,
            height: 65_000,
            ..
        })
    ));
    let bytes = encode(&pattern(8, 8), ImageFormat::Png);
    let tight = DecodeOptions {
        limits: Limits {
            max_bytes: 100,
            max_dimension: 65_535,
        },
        ..DecodeOptions::default()
    };
    assert!(matches!(
        decode_bytes(&bytes, None, &tight),
        Err(ImageError::TooLarge { .. })
    ));
    let msg = ImageError::TooLarge {
        width: 1,
        height: 2,
        limit: 3 << 20,
    }
    .to_string();
    assert!(msg.contains("3 MiB"));
}

#[test]
fn animated_gif() {
    let mut out = Vec::new();
    {
        let mut enc = GifEncoder::new(&mut out);
        let frames = (0..3).map(|i| {
            let img = RgbaImage::from_pixel(10, 10, Rgba([i * 80, 0, 0, 255]));
            Frame::from_parts(
                img,
                0,
                0,
                Delay::from_numer_denom_ms(if i == 0 { 0 } else { 50 }, 1),
            )
        });
        enc.encode_frames(frames)
            .unwrap_or_else(|e| panic!("gif: {e}"));
    }
    let still = ok(decode_bytes(&out, None, &DecodeOptions::default()));
    assert!(!still.is_animated());
    let anim = ok(decode_bytes(
        &out,
        None,
        &DecodeOptions {
            animate: true,
            ..DecodeOptions::default()
        },
    ));
    assert_eq!(anim.frames.len(), 3);
    assert_eq!(anim.frames[0].delay, Duration::from_millis(100));
    assert_eq!(anim.frames[1].delay, Duration::from_millis(50));
    assert_eq!(anim.frames[2].image.get_pixel(0, 0)[0], 160);
    let starved = ok(decode_bytes(
        &out,
        None,
        &DecodeOptions {
            animate: true,
            limits: Limits {
                max_bytes: 10 * 10 * 4 * 2,
                max_dimension: 100,
            },
            ..DecodeOptions::default()
        },
    ));
    assert_eq!(starved.frames.len(), 1);
}

#[test]
fn exif_orientation_is_applied() {
    let bytes = encode(&pattern(40, 20), ImageFormat::Jpeg);
    let pinkstar_imageview::exif::OrientationEdit::Done(rotated) =
        pinkstar_imageview::exif::set_jpeg_orientation(&bytes, Orientation::Rotate90)
    else {
        panic!("edit failed");
    };
    let d = ok(decode_bytes(&rotated, None, &DecodeOptions::default()));
    assert_eq!(d.orientation, Orientation::Rotate90);
    assert_eq!(d.image.dimensions(), (20, 40));
    assert_eq!(d.full_size, (20, 40));
    assert_eq!(d.metadata.orientation, Some(Orientation::Rotate90));
    let small = ok(decode_bytes(
        &rotated,
        None,
        &DecodeOptions {
            target: Some((10, 20)),
            ..DecodeOptions::default()
        },
    ));
    assert_eq!(small.image.dimensions(), (10, 20));
}

fn write_set(dir: &Path) -> Vec<PathBuf> {
    (1..=4)
        .map(|i| {
            let p = dir.join(format!("p{i}.png"));
            std::fs::write(&p, encode(&pattern(16 * i, 8), ImageFormat::Png))
                .unwrap_or_else(|e| panic!("write: {e}"));
            p
        })
        .collect()
}

#[test]
fn loader_shows_and_preloads() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let paths = write_set(dir.path());
    let folder = Folder::open(&paths[1]).unwrap_or_else(|e| panic!("{e}"));
    let (loader, events) = Loader::new(2, 64 << 20).unwrap_or_else(|e| panic!("{e}"));
    let opts = DecodeOptions::default();
    loader.show(&paths[1], &opts);
    let first = events
        .recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|| panic!("no result"));
    assert!(first.shown);
    assert_eq!(first.path, paths[1]);
    assert_eq!(first.result.map(|d| d.image.width()).ok(), Some(32));
    loader.preload(&folder.neighbours(2, false), &opts);
    let mut got = Vec::new();
    while got.len() < 2 {
        let e = events
            .recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|| panic!("preload missing"));
        assert!(!e.shown);
        got.push(e.path);
    }
    got.sort();
    assert_eq!(got, [paths[0].clone(), paths[2].clone()]);
    assert!(loader.cached(&paths[2], &opts).is_some());
    // From the cache: answered at once.
    loader.show(&paths[2], &opts);
    let again = events
        .recv_timeout(Duration::from_secs(1))
        .unwrap_or_else(|| panic!("cached result missing"));
    assert!(again.shown && again.result.is_ok());
    // An edited file is not served stale.
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(&paths[2], encode(&pattern(5, 5), ImageFormat::Png))
        .unwrap_or_else(|e| panic!("{e}"));
    let later = std::time::SystemTime::now() + Duration::from_secs(5);
    let f = std::fs::File::options()
        .write(true)
        .open(&paths[2])
        .unwrap_or_else(|e| panic!("{e}"));
    f.set_modified(later).unwrap_or_else(|e| panic!("{e}"));
    assert!(loader.cached(&paths[2], &opts).is_none());
    loader.forget(&paths[0]);
    assert!(loader.cached(&paths[0], &opts).is_none());
    // Errors arrive as results too.
    let missing = dir.path().join("missing.png");
    loader.show(&missing, &opts);
    let e = events
        .recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|| panic!("error missing"));
    assert!(e.result.is_err());
    let _ = decode_file(&paths[3], &opts);
}

#[test]
fn cache_respects_budget() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let paths = write_set(dir.path());
    // Room for roughly two of the images.
    let (loader, events) = Loader::new(1, 16 * 8 * 4 * 5).unwrap_or_else(|e| panic!("{e}"));
    let opts = DecodeOptions::default();
    for p in &paths {
        loader.show(p, &opts);
        let _ = events.recv_timeout(Duration::from_secs(10));
    }
    assert!(loader.cache_bytes() <= 16 * 8 * 4 * 5);
    assert!(loader.cached(&paths[3], &opts).is_none() || loader.cached(&paths[0], &opts).is_none());
}
