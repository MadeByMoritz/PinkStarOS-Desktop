// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Renders the widgets of the kit into PNG previews and measures the cost
//! of the common operations.
//!
//! `cargo run --release -p pinkstar-kit --example gallery -- [OUT_DIR]`
//! writes into `dist/kit` by default. Icons come from `$PINKSTAR_ICON_PATH`
//! or the installed theme.

mod measure;
mod scenes;
mod sheet;
mod views;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use pinkstar_kit::geom::Size;
use pinkstar_kit::theme::Theme;
use pinkstar_kit::tiny_skia::Pixmap;
use pinkstar_kit::App;

/// Scales every preview is rendered at.
const SCALES: [f32; 3] = [1.0, 1.5, 2.0];

/// A window sized scene that builds its widget tree and plays its input.
pub struct Scene {
    pub name: &'static str,
    pub size: Size,
    /// Builds the tree and feeds scripted input; time starts at the given
    /// instant.
    pub build: fn(&mut App, Instant),
}

fn main() -> ExitCode {
    let out = std::env::args_os()
        .nth(1)
        .map_or_else(|| PathBuf::from("dist/kit"), PathBuf::from);
    if let Err(e) = std::fs::create_dir_all(&out) {
        eprintln!("gallery: {}: {e}", out.display());
        return ExitCode::FAILURE;
    }
    match run(&out) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("gallery: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(out: &Path) -> Result<(), String> {
    measure::run(out)?;
    for scene in scenes::all() {
        for scale in SCALES {
            let pixmap = render_scene(&scene, scale)?;
            save(&pixmap, &out.join(file_name(scene.name, scale)))?;
        }
    }
    for scale in SCALES {
        let pixmap = sheet::states(scale)?;
        save(&pixmap, &out.join(file_name("states", scale)))?;
    }
    Ok(())
}

fn file_name(name: &str, scale: f32) -> String {
    format!("{name}@{}x.png", format_scale(scale))
}

fn format_scale(scale: f32) -> String {
    if scale.fract() == 0.0 {
        format!("{scale:.0}")
    } else {
        format!("{scale}")
    }
}

/// Build a scene at `scale`, let its animations settle and render it.
pub fn render_scene(scene: &Scene, scale: f32) -> Result<Pixmap, String> {
    let mut app = App::new(Theme::default(), scene.size, scale)
        .ok_or_else(|| format!("{}: no frame buffer", scene.name))?;
    let t = Instant::now();
    (scene.build)(&mut app, t);
    settle(&mut app, t);
    Ok(app.frame().clone())
}

/// Run the animations to their end, as if a second had passed.
pub fn settle(app: &mut App, t: Instant) {
    app.tick(t + Duration::from_millis(1000));
    app.render();
}

/// Write a frame as an 8 bit RGBA PNG.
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
