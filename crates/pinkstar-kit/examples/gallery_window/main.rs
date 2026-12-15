// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Shows a scene of the gallery in a real window.
//!
//! `cargo run --release -p pinkstar-kit --example gallery_window -- [SCENE]
//! [--stats] [--hover X,Y] [--quit-after MS]`
//!
//! opens the scene (`controls` by default) as a toplevel. `--stats` prints
//! the time to the first frame, the memory in use and the bytes copied per
//! frame; `--hover` moves the pointer to a point once the window is up, so
//! the cost of a hover shows on compositors without input injection. Given
//! more than once, the pointer visits the points one after another; the
//! first frames fill fresh buffers completely, later ones show what a
//! hover really costs.

#[path = "../gallery/extras.rs"]
mod extras;
#[path = "../gallery/scenes.rs"]
mod scenes;
#[path = "../gallery/views.rs"]
mod views;

use std::process::ExitCode;
use std::time::{Duration, Instant};

use pinkstar_kit::event::Event;
use pinkstar_kit::geom::Point;
use pinkstar_kit::wayland::{self, Repeat, Runtime, Window, WindowDesc};

/// Time between the first frame and the probes, so start-up work is over.
const SETTLE: Duration = Duration::from_millis(500);
/// Time between two hover probes, enough for a frame and its hover fade.
const HOVER_STEP: Duration = Duration::from_millis(250);

struct Options {
    scene: String,
    stats: bool,
    hover: Vec<Point>,
    quit_after: Option<Duration>,
}

fn parse(args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut o = Options {
        scene: "controls".to_owned(),
        stats: false,
        hover: Vec::new(),
        quit_after: None,
    };
    let mut args = args.peekable();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--stats" => o.stats = true,
            "--hover" => {
                let v = args.next().ok_or("--hover braucht X,Y")?;
                let (x, y) = v.split_once(',').ok_or("--hover braucht X,Y")?;
                let x = x.trim().parse().map_err(|_| format!("ungültiges X: {x}"))?;
                let y = y.trim().parse().map_err(|_| format!("ungültiges Y: {y}"))?;
                o.hover.push(Point::new(x, y));
            }
            "--quit-after" => {
                let v = args.next().ok_or("--quit-after braucht Millisekunden")?;
                let ms = v.parse().map_err(|_| format!("ungültige Dauer: {v}"))?;
                o.quit_after = Some(Duration::from_millis(ms));
            }
            s if s.starts_with("--") => return Err(format!("unbekannte Option {s}")),
            s => o.scene = s.to_owned(),
        }
    }
    Ok(o)
}

/// Resident memory of this process in KiB.
fn rss_kib() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmRSS:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

fn report(rt: &Runtime, w: Window, what: &str) {
    let Some(s) = rt.stats(w) else {
        return;
    };
    let first = s.first_commit.map_or_else(
        || "-".to_owned(),
        |d| format!("{:.1} ms", d.as_secs_f64() * 1e3),
    );
    let rss = rss_kib().map_or_else(
        || "-".to_owned(),
        |k| format!("{:.1} MiB", k as f64 / 1024.0),
    );
    println!(
        "{what}: erstes Bild {first}, Speicher {rss}, Bilder {}, kopiert {} B, letztes Bild {} B",
        s.frames, s.damage_bytes, s.last_damage_bytes
    );
}

fn setup(rt: &mut Runtime, o: &Options) -> Result<(), wayland::Error> {
    let Some(scene) = scenes::all().into_iter().find(|s| s.name == o.scene) else {
        let names: Vec<&str> = scenes::all().iter().map(|s| s.name).collect();
        eprintln!(
            "gallery_window: unbekannte Szene {}; vorhanden: {}",
            o.scene,
            names.join(", ")
        );
        rt.quit();
        return Ok(());
    };
    let title = format!("PinkStar Kit – {}", scene.name);
    let desc = WindowDesc::toplevel(&title, "org.pinkstaros.KitGallery", scene.size);
    let build = scene.build;
    let w = rt.open_window(desc, |app| build(app, Instant::now()))?;
    rt.on_action(w, |_, action| println!("{action:?}"));
    if o.stats || !o.hover.is_empty() {
        let (stats, hover) = (o.stats, o.hover.clone());
        // Probe once the first frame is out; each hover is reported just
        // before the next one starts.
        rt.add_timer(SETTLE, move |rt| {
            if rt.stats(w).and_then(|s| s.first_commit).is_none() {
                return Repeat::After(SETTLE);
            }
            if stats {
                report(rt, w, "Start");
            }
            let mut points = hover.clone().into_iter();
            let mut step = 0;
            rt.add_timer(Duration::ZERO, move |rt| {
                if step > 0 {
                    report(rt, w, &format!("Hover {step}"));
                }
                let Some(p) = points.next() else {
                    return Repeat::Stop;
                };
                step += 1;
                rt.inject(w, Event::PointerMove(p));
                Repeat::After(HOVER_STEP)
            })
            .ok();
            Repeat::Stop
        })?;
    }
    if let Some(after) = o.quit_after {
        let stats = o.stats;
        rt.add_timer(after, move |rt| {
            if stats {
                report(rt, w, "Ende");
            }
            rt.quit();
            Repeat::Stop
        })?;
    }
    Ok(())
}

fn main() -> ExitCode {
    let options = match parse(std::env::args().skip(1)) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("gallery_window: {e}");
            return ExitCode::FAILURE;
        }
    };
    match wayland::run(|rt| setup(rt, &options)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("gallery_window: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> impl Iterator<Item = String> {
        v.iter()
            .map(|s| (*s).to_owned())
            .collect::<Vec<_>>()
            .into_iter()
    }

    #[test]
    fn defaults_to_the_controls() {
        let o = parse(args(&[])).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(o.scene, "controls");
        assert!(!o.stats && o.hover.is_empty() && o.quit_after.is_none());
    }

    #[test]
    fn reads_scene_and_probes() {
        let o = parse(args(&[
            "menus",
            "--stats",
            "--hover",
            "12, 30.5",
            "--hover",
            "-4,8",
            "--quit-after",
            "900",
        ]))
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(o.scene, "menus");
        assert!(o.stats);
        assert_eq!(o.hover, [Point::new(12.0, 30.5), Point::new(-4.0, 8.0)]);
        assert_eq!(o.quit_after, Some(Duration::from_millis(900)));
    }

    #[test]
    fn rejects_broken_options() {
        assert!(parse(args(&["--hover", "12"])).is_err());
        assert!(parse(args(&["--quit-after", "bald"])).is_err());
        assert!(parse(args(&["--laut"])).is_err());
    }

    #[test]
    fn every_scene_has_a_distinct_name() {
        let all = scenes::all();
        let mut names: Vec<&str> = all.iter().map(|s| s.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), all.len());
    }
}
