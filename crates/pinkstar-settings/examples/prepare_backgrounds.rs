// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Copy the PinkStarOS retro backgrounds into `assets/backgrounds/`.
//!
//! Usage: `cargo run -p pinkstar-settings --release --example
//! prepare_backgrounds -- <retro-dir> <out-dir>`
//!
//! `<retro-dir>` is `branding/logos/08-hintergruende/retro` of the PinkStarOS
//! repository with the folders `16-9`, `16-10` and `4-3`. Every motif must
//! exist in all three aspect ratios. If the originals together stay below
//! [`LIMIT`], they are copied byte for byte; otherwise they are scaled down
//! (16:9 and 16:10 to 2560, 4:3 to 2048 pixels wide) and saved as JPEG with
//! quality 90, so the repository does not grow without need.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use pinkstar_settings::background::group_of;

/// Size budget for the originals in the repository.
const LIMIT: u64 = 120 * 1024 * 1024;

/// Folder, aspect ratio and target width when scaling down.
const FORMATS: [(&str, f64, u32); 3] = [
    ("16-9", 16.0 / 9.0, 2560),
    ("16-10", 16.0 / 10.0, 2560),
    ("4-3", 4.0 / 3.0, 2048),
];

struct Picture {
    path: PathBuf,
    bytes: u64,
    width: u32,
    target_width: u32,
}

fn collect(src: &Path) -> Result<Vec<Picture>, String> {
    let mut pictures = Vec::new();
    let mut motifs: BTreeMap<String, usize> = BTreeMap::new();
    for (folder, aspect, target_width) in FORMATS {
        let dir = src.join(folder);
        let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "jpg"))
            .collect();
        paths.sort();
        for path in paths {
            let (width, height) =
                image::image_dimensions(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let ratio = f64::from(width) / f64::from(height);
            if (ratio - aspect).abs() > 0.01 {
                return Err(format!(
                    "{}: {width}x{height} is not {folder}",
                    path.display()
                ));
            }
            let bytes = std::fs::metadata(&path)
                .map_err(|e| format!("{}: {e}", path.display()))?
                .len();
            *motifs.entry(group_of(&path)).or_default() += 1;
            pictures.push(Picture {
                path,
                bytes,
                width,
                target_width,
            });
        }
    }
    if let Some((motif, n)) = motifs.iter().find(|(_, n)| **n != FORMATS.len()) {
        return Err(format!(
            "motif {motif} exists in {n} formats, expected {}",
            FORMATS.len()
        ));
    }
    println!("{} motifs, {} files", motifs.len(), pictures.len());
    Ok(pictures)
}

fn reencode(picture: &Picture, out: &Path) -> Result<(), String> {
    let img = image::open(&picture.path)
        .map_err(|e| format!("{}: {e}", picture.path.display()))?
        .into_rgb8();
    let width = picture.target_width.min(picture.width);
    let height =
        (f64::from(img.height()) * f64::from(width) / f64::from(img.width())).round() as u32;
    let scaled = image::imageops::resize(&img, width, height, FilterType::Lanczos3);
    let stem = group_of(&picture.path);
    let target = out.join(format!("{stem}-{width}x{height}.jpg"));
    let file = std::fs::File::create(&target).map_err(|e| format!("{}: {e}", target.display()))?;
    JpegEncoder::new_with_quality(std::io::BufWriter::new(file), 90)
        .encode_image(&scaled)
        .map_err(|e| format!("{}: {e}", target.display()))
}

fn run(src: &Path, out: &Path) -> Result<(), String> {
    let pictures = collect(src)?;
    let total: u64 = pictures.iter().map(|p| p.bytes).sum();
    println!("originals: {:.1} MiB", total as f64 / 1048576.0);
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let copy = total <= LIMIT;
    if copy {
        println!("below {} MiB: copying the originals", LIMIT / 1048576);
    } else {
        println!("above {} MiB: scaling down", LIMIT / 1048576);
    }
    for picture in &pictures {
        if copy {
            let name = picture.path.file_name().ok_or("file without name")?;
            std::fs::copy(&picture.path, out.join(name))
                .map_err(|e| format!("{}: {e}", picture.path.display()))?;
        } else {
            reencode(picture, out)?;
        }
    }
    let written: u64 = std::fs::read_dir(out)
        .map_err(|e| format!("{}: {e}", out.display()))?
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().is_some_and(|x| x == "jpg"))
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum();
    println!(
        "written: {:.1} MiB to {}",
        written as f64 / 1048576.0,
        out.display()
    );
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [src, out] = args.as_slice() else {
        eprintln!("usage: prepare_backgrounds <retro-dir> <out-dir>");
        return ExitCode::FAILURE;
    };
    match run(src, out) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
