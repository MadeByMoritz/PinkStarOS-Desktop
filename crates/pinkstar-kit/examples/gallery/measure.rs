// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Start-up time, memory and repaint cost of the kit, measured on the
//! gallery scenes. Runs before any preview is rendered so the memory
//! baseline is that of a bare process.

use std::fmt::Write as _;
use std::path::Path;
use std::time::{Duration, Instant};

use pinkstar_kit::event::Event;
use pinkstar_kit::geom::{IRect, Point, Size};
use pinkstar_kit::theme::Theme;
use pinkstar_kit::widgets::Button;
use pinkstar_kit::{App, WidgetId};

use crate::{scenes, settle, views, Scene};

/// Frames averaged for the repaint timings.
const RUNS: u32 = 20;

/// Resident and peak memory of this process in KiB, from the kernel.
fn memory() -> (u64, u64) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |name: &str| {
        status
            .lines()
            .find_map(|l| l.strip_prefix(name))
            .and_then(|v| v.trim().trim_end_matches("kB").trim().parse().ok())
            .unwrap_or(0)
    };
    (field("VmRSS:"), field("VmHWM:"))
}

fn ms(d: Duration) -> String {
    format!("{:.2} ms", d.as_secs_f64() * 1000.0)
}

fn mib(kib: u64) -> String {
    format!("{:.1} MiB", kib as f64 / 1024.0)
}

/// Time from creating the app to its first finished frame.
fn first_frame(scene: &Scene) -> Result<Duration, String> {
    let start = Instant::now();
    let mut app = App::new(Theme::default(), scene.size, 1.0).ok_or("no frame buffer")?;
    (scene.build)(&mut app, start);
    app.render();
    Ok(start.elapsed())
}

/// A file manager window filling a 1920x1080 screen at `scale`.
fn file_manager(scale: f32) -> Result<App, String> {
    let size = Size::new(1920.0 / scale, 1080.0 / scale);
    let mut app = App::new(Theme::default(), size, scale).ok_or("no frame buffer")?;
    let t = Instant::now();
    views::files(&mut app, t);
    settle(&mut app, t);
    Ok(app)
}

/// Average time to repaint the whole window.
fn full_repaint(app: &mut App) -> Duration {
    let start = Instant::now();
    for _ in 0..RUNS {
        app.repaint_all();
        app.render();
    }
    start.elapsed() / RUNS
}

/// First button in the tree below `id`, depth first.
fn find_button(app: &App, id: WidgetId) -> Option<WidgetId> {
    if app.widget::<Button>(id).is_some() {
        return Some(id);
    }
    app.children(id).iter().find_map(|&c| find_button(app, c))
}

/// Width and height of the box around all damaged rectangles.
fn bounds(damage: &[IRect]) -> (u32, u32) {
    let Some(first) = damage.first() else {
        return (0, 0);
    };
    let (mut x0, mut y0, mut x1, mut y1) = (first.x, first.y, first.right(), first.bottom());
    for d in damage {
        x0 = x0.min(d.x);
        y0 = y0.min(d.y);
        x1 = x1.max(d.right());
        y1 = y1.max(d.bottom());
    }
    ((x1 - x0).unsigned_abs(), (y1 - y0).unsigned_abs())
}

/// Average time per frame while a tool button fades in and out under the
/// pointer, frames per fade, and the damaged area of one frame in device
/// pixels.
fn hover_repaint(app: &mut App) -> Result<(Duration, u32, (u32, u32)), String> {
    const FRAME: Duration = Duration::from_millis(16);
    let button = app
        .root()
        .and_then(|root| find_button(app, root))
        .ok_or("no button in the file manager")?;
    let r = app.rect(button).ok_or("button without a place")?;
    let on = Point::new(r.x + r.w / 2.0, r.y + r.h / 2.0);
    // Somewhere on the tool bar background, away from every control.
    let off = Point::new(r.x + r.w / 2.0, r.y - 2.0);
    let mut t = Instant::now();
    app.handle(Event::PointerMove(off), t);
    settle(app, t);
    let (mut spent, mut frames, mut area) = (Duration::ZERO, 0, (0, 0));
    for i in 0..2 * RUNS {
        // Far enough apart that no tooltip is pending from the last change.
        t += Duration::from_secs(2);
        app.handle(Event::PointerMove(if i % 2 == 0 { on } else { off }), t);
        // Frame by frame until the fade ends, well before a tooltip shows.
        for step in 1..=60 {
            let start = Instant::now();
            let damage = app.render();
            spent += start.elapsed();
            frames += 1;
            if area == (0, 0) {
                area = bounds(&damage);
            }
            if !app.animating() {
                break;
            }
            app.tick(t + FRAME * step);
        }
    }
    Ok((spent / frames, frames / (2 * RUNS), area))
}

/// Measure, print and write `measurements.txt` into `out`.
pub fn run(out: &Path) -> Result<(), String> {
    let (rss_base, _) = memory();
    let controls = scenes::all()
        .into_iter()
        .find(|s| s.name == "controls")
        .ok_or("no controls scene")?;
    let cold = first_frame(&controls)?;
    let warm = first_frame(&controls)?;
    let mut fm1 = file_manager(1.0)?;
    let (rss_fm, _) = memory();
    let full1 = full_repaint(&mut fm1);
    let (hover, fade_frames, (hover_w, hover_h)) = hover_repaint(&mut fm1)?;
    drop(fm1);
    let mut fm2 = file_manager(2.0)?;
    let full2 = full_repaint(&mut fm2);
    drop(fm2);
    let (_, peak) = memory();

    let mut text = String::new();
    let mut line = |label: &str, value: String| {
        let _ = writeln!(text, "{label:<44}{value}");
    };
    line("Erster Frame, kalt (Steuerelemente 640x480)", ms(cold));
    line("Erster Frame, warm", ms(warm));
    line("Speicher, nackter Prozess", mib(rss_base));
    line("Speicher mit Dateimanager 1920x1080", mib(rss_fm));
    line("Davon Dateimanager", mib(rss_fm.saturating_sub(rss_base)));
    line("Spitze nach allen Messungen", mib(peak));
    line("Neuzeichnen 1920x1080, Faktor 1", ms(full1));
    line("Neuzeichnen 1920x1080 Pixel, Faktor 2", ms(full2));
    line("Werkzeugknopf unter dem Zeiger, je Frame", ms(hover));
    line(
        "Dabei neu gezeichnet",
        format!("{hover_w}x{hover_h} Pixel, {fade_frames} Frames je Übergang"),
    );
    let _ = writeln!(
        text,
        "Mittel aus {RUNS} Durchläufen, Release-Build, Software-Rendering auf einem Kern."
    );
    print!("{text}");
    let path = out.join("measurements.txt");
    std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
    println!("{}", path.display());
    Ok(())
}
