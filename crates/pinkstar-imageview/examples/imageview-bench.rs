// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Decode times for a 24 MP JPEG and a 4K PNG.
//!
//! `cargo run --release -p pinkstar-imageview --example imageview-bench [-- FILE...]`
//!
//! Without arguments both test images are generated in a temporary folder
//! (photo-like content: gradients with noise, so the encoders cannot
//! cheat); with arguments the given files are measured.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use pinkstar_imageview::{decode_file, DecodeOptions, Mipmaps};

fn synthetic(w: u32, h: u32) -> image::RgbImage {
    let mut seed: u32 = 0x1234_5678;
    image::RgbImage::from_fn(w, h, |x, y| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let n = (seed & 31) as i32 - 16;
        let r = (x * 255 / w) as i32 + n;
        let g = (y * 255 / h) as i32 + n;
        let b = (((x / 64 + y / 64) % 2) * 120) as i32 + n;
        image::Rgb([
            r.clamp(0, 255) as u8,
            g.clamp(0, 255) as u8,
            b.clamp(0, 255) as u8,
        ])
    })
}

/// CPU time of this thread; unlike wall time it does not grow while other
/// programs keep the machine busy.
fn thread_cpu() -> Duration {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
    Duration::new(
        t.tv_sec.max(0) as u64,
        t.tv_nsec.clamp(0, 999_999_999) as u32,
    )
}

fn median(mut v: Vec<Duration>) -> Duration {
    v.sort();
    v[v.len() / 2]
}

fn measure(path: &Path) {
    let rounds = 5;
    for (label, opts) in [
        ("full", DecodeOptions::default()),
        (
            "1920×1080",
            DecodeOptions {
                target: Some((1920, 1080)),
                ..DecodeOptions::default()
            },
        ),
        (
            "256×256",
            DecodeOptions {
                target: Some((256, 256)),
                ..DecodeOptions::default()
            },
        ),
    ] {
        let mut times = Vec::new();
        let mut cpu = Vec::new();
        let mut info = String::new();
        for _ in 0..rounds {
            let t = Instant::now();
            let c = thread_cpu();
            match decode_file(path, &opts) {
                Ok(d) => {
                    times.push(t.elapsed());
                    cpu.push(thread_cpu().saturating_sub(c));
                    info = format!(
                        "{}×{} → {}×{}, {} MiB",
                        d.full_size.0,
                        d.full_size.1,
                        d.image.width(),
                        d.image.height(),
                        d.memory() >> 20
                    );
                }
                Err(e) => {
                    println!("{}: {e}", path.display());
                    return;
                }
            }
        }
        println!(
            "{:<20} {label:>10}: wall {:7.1} ms, CPU {:7.1} ms  ({info})",
            path.file_name()
                .map(|n| n.to_string_lossy())
                .unwrap_or_default(),
            median(times).as_secs_f64() * 1e3,
            median(cpu).as_secs_f64() * 1e3
        );
    }
    if let Ok(d) = decode_file(path, &DecodeOptions::default()) {
        let t = Instant::now();
        let c = thread_cpu();
        let m = Mipmaps::new(d.image, 256);
        println!(
            "{:<20} {:>10}: wall {:7.1} ms, CPU {:7.1} ms  ({} levels, {} MiB)",
            "",
            "mipmaps",
            t.elapsed().as_secs_f64() * 1e3,
            thread_cpu().saturating_sub(c).as_secs_f64() * 1e3,
            m.len(),
            m.memory() >> 20
        );
    }
}

fn main() {
    let args: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    if !args.is_empty() {
        for p in &args {
            measure(p);
        }
        return;
    }
    let dir = match tempfile::tempdir() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("tempdir: {e}");
            return;
        }
    };
    let jpeg = dir.path().join("photo-24mp.jpg");
    let png = dir.path().join("screen-4k.png");
    let t = Instant::now();
    let photo = synthetic(6000, 4000);
    let jpeg_ok = image::DynamicImage::ImageRgb8(photo)
        .save_with_format(&jpeg, image::ImageFormat::Jpeg)
        .is_ok();
    let png_ok = image::DynamicImage::ImageRgb8(synthetic(3840, 2160))
        .save_with_format(&png, image::ImageFormat::Png)
        .is_ok();
    println!("test images written in {:.1} s", t.elapsed().as_secs_f64());
    if jpeg_ok {
        measure(&jpeg);
    }
    if png_ok {
        measure(&png);
    }
}
