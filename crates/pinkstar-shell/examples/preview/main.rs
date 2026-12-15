// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Renders the shell headless with the data of this machine into PNGs,
//! plays clicks, typing and hovering through it and measures the start
//! menu.
//!
//! `cargo run --release -p pinkstar-shell --example preview -- [OUT_DIR]`
//! writes into `dist/shell` by default. With a running compositor
//! (`PINKSTAR_SOCKET`) the window list shows its windows. Files ending in
//! `-demo` use made-up data for hardware or services this machine lacks.

mod data;
mod scenes;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use pinkstar_kit::tiny_skia::{IntSize, Pixmap};

pub const SCREEN: pinkstar_kit::geom::Size = pinkstar_kit::geom::Size::new(1280.0, 800.0);
const SCALES: [f32; 2] = [1.0, 1.5];

fn main() -> ExitCode {
    let out = std::env::args_os()
        .nth(1)
        .map_or_else(|| PathBuf::from("dist/shell"), PathBuf::from);
    if let Err(e) = std::fs::create_dir_all(&out) {
        eprintln!("preview: {}: {e}", out.display());
        return ExitCode::FAILURE;
    }
    match run(&out) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("preview: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(out: &Path) -> Result<(), String> {
    let data = data::load().map_err(|e| e.to_string())?;
    let mut report = Vec::new();
    for scale in SCALES {
        let bg = background(scale)?;
        for scene in scenes::all() {
            let shots = (scene.run)(&data, scale, &bg, &mut report)?;
            for (suffix, pix) in shots {
                let name = if suffix.is_empty() {
                    scene.name.to_owned()
                } else {
                    format!("{}-{suffix}", scene.name)
                };
                save(&pix, &out.join(format!("{name}@{}x.png", fmt_scale(scale))))?;
            }
        }
    }
    report.extend(scenes::measure(&data)?);
    let text = report.join("\n") + "\n";
    std::fs::write(out.join("measurements.txt"), &text).map_err(|e| e.to_string())?;
    print!("{text}");
    Ok(())
}

fn fmt_scale(s: f32) -> String {
    if s.fract() == 0.0 {
        format!("{s:.0}")
    } else {
        format!("{s}")
    }
}

/// The desktop background as the compositor would show it.
fn background(scale: f32) -> Result<Pixmap, String> {
    use pinkstar_settings::background::render::{render, DecodeCache};
    let w = (SCREEN.w * scale).round() as u32;
    let h = (SCREEN.h * scale).round() as u32;
    let source = pinkstar_settings::background::current_background(f64::from(w) / f64::from(h));
    let mut cache = DecodeCache::default();
    let img = render(&source, (w, h), &mut cache)?;
    let (iw, ih) = (img.width(), img.height());
    let raw = img.into_raw();
    let small = Pixmap::from_vec(raw, IntSize::from_wh(iw, ih).ok_or("size")?).ok_or("pixmap")?;
    if (iw, ih) == (w, h) {
        return Ok(small);
    }
    // A plain colour or gradient comes smaller and is stretched.
    let mut full = Pixmap::new(w, h).ok_or("pixmap")?;
    let pat = pinkstar_kit::tiny_skia::Pattern::new(
        small.as_ref(),
        pinkstar_kit::tiny_skia::SpreadMode::Pad,
        pinkstar_kit::tiny_skia::FilterQuality::Bilinear,
        1.0,
        pinkstar_kit::tiny_skia::Transform::from_scale(w as f32 / iw as f32, h as f32 / ih as f32),
    );
    let paint = pinkstar_kit::tiny_skia::Paint {
        shader: pat,
        ..pinkstar_kit::tiny_skia::Paint::default()
    };
    if let Some(r) = pinkstar_kit::tiny_skia::Rect::from_xywh(0.0, 0.0, w as f32, h as f32) {
        full.fill_rect(
            r,
            &paint,
            pinkstar_kit::tiny_skia::Transform::identity(),
            None,
        );
    }
    Ok(full)
}

pub fn save(pixmap: &Pixmap, path: &Path) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut encoder = png::Encoder::new(
        std::io::BufWriter::new(file),
        pixmap.width(),
        pixmap.height(),
    );
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut data = Vec::with_capacity(pixmap.data().len());
    for px in pixmap.pixels() {
        let c = px.demultiply();
        data.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    encoder
        .write_header()
        .and_then(|mut w| w.write_image_data(&data))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    println!("{}", path.display());
    Ok(())
}

/// Cut a logical rectangle out of a screen shot.
pub fn crop(p: &Pixmap, x: f32, y: f32, w: f32, h: f32, scale: f32) -> Pixmap {
    let r = pinkstar_kit::tiny_skia::IntRect::from_xywh(
        (x * scale).round() as i32,
        (y * scale).round() as i32,
        (w * scale).round() as u32,
        (h * scale).round() as u32,
    );
    r.and_then(|r| p.clone_rect(r)).unwrap_or_else(|| p.clone())
}
