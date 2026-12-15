// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Frame times of the folder view while scrolling through 100 000
//! entries, in the details and the icon view, without a compositor.
//!
//! `cargo run --release -p pinkstar-files-app --example scroll-bench --
//! [ENTRIES] [SCALE]` prints median, 95th percentile and maximum of the
//! thread CPU time `App::render` takes after each wheel step, so other
//! work on the machine does not count.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use pinkstar_files::listing::{NaturalKey, SortSpec};
use pinkstar_files::FileKind;
use pinkstar_files_app::entry::Entry;
use pinkstar_files_app::mimetext::MimeText;
use pinkstar_files_app::model::DirModel;
use pinkstar_files_app::state::ViewMode;
use pinkstar_files_app::thumbs::ThumbStore;
use pinkstar_files_app::ui::icons::Icons;
use pinkstar_files_app::ui::view::{FileView, ViewDeps};
use pinkstar_kit::event::{Event, ScrollDelta};
use pinkstar_kit::geom::{Point, Size};
use pinkstar_kit::layout::Flex;
use pinkstar_kit::theme::Theme;
use pinkstar_kit::App;
use pinkstar_xdg::{BaseDirs, MimeDb, UserDirs};

const STEPS: usize = 300;

fn thread_cpu() -> Duration {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
    Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
}

fn entries(n: usize) -> Vec<Entry> {
    let kinds = [
        ("txt", "text/plain"),
        ("png", "image/png"),
        ("pdf", "application/pdf"),
        ("ogg", "audio/ogg"),
    ];
    let mimes: Vec<Arc<str>> = kinds.iter().map(|(_, m)| Arc::from(*m)).collect();
    (0..n)
        .map(|i| {
            let k = i % kinds.len();
            let name = format!("Datei {i} vom Urlaub.{}", kinds[k].0);
            Entry {
                key: NaturalKey::new(&name),
                name: name.into_boxed_str(),
                raw: None,
                mime: mimes[k].clone(),
                size: (i as u64 * 7919) % 10_000_000,
                modified: Some(std::time::SystemTime::now()),
                mode: 0o644,
                uid: 1000,
                kind: FileKind::File,
                dir_like: false,
                hidden: false,
                symlink: false,
                broken: false,
                path: None,
                trash: None,
            }
        })
        .collect()
}

fn stats(mut v: Vec<Duration>) -> String {
    v.sort_unstable();
    let ms = |d: Duration| d.as_secs_f64() * 1e3;
    format!(
        "Median {:.2} ms, 95 % {:.2} ms, max {:.2} ms",
        ms(v[v.len() / 2]),
        ms(v[v.len() * 95 / 100]),
        ms(v[v.len() - 1])
    )
}

fn main() {
    let mut args = std::env::args().skip(1);
    let n: usize = args.next().and_then(|a| a.parse().ok()).unwrap_or(100_000);
    let scale: f32 = args.next().and_then(|a| a.parse().ok()).unwrap_or(1.0);
    let base = BaseDirs::from_process();
    let user_dirs = UserDirs::load(&base);
    let db = Arc::new(MimeDb::load(&base));
    let mut data_dirs = vec![base.data_home.clone()];
    data_dirs.extend(base.data_dirs.iter().cloned());
    let deps = ViewDeps {
        icons: Rc::new(RefCell::new(Icons::new(db, &base.home, &user_dirs))),
        describe: Rc::new(RefCell::new(MimeText::new(data_dirs))),
        thumbs: Rc::new(RefCell::new(ThumbStore::new(1 << 20))),
        thumbnailer: None,
        cache_root: base.cache_home.join("thumbnails"),
        home: base.home.clone(),
    };
    let t = Instant::now();
    let mut model = DirModel::new(SortSpec::default(), false);
    model.extend(entries(n));
    println!(
        "{n} Einträge sortiert in {:.1} ms",
        t.elapsed().as_secs_f64() * 1e3
    );
    let size = Size::new(960.0, 640.0);
    let Some(mut app) = App::new(Theme::default(), size, scale) else {
        eprintln!("scroll-bench: kein Bildpuffer");
        return;
    };
    let root = app.add(Flex::column());
    let id = app.add_child(root, FileView::new(model, deps));
    app.update_props(id, |p| p.flex = 1.0);
    app.set_root(root);
    let t = Instant::now();
    app.render();
    println!("erstes Bild in {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    let center = Point::new(size.w / 2.0, size.h / 2.0);
    for mode in [ViewMode::Details, ViewMode::Icons] {
        app.with_widget::<FileView, _>(id, |v, cx| {
            v.set_mode(cx, mode);
            v.set_scroll(cx, 0.0);
        });
        app.render();
        let mut times = Vec::with_capacity(STEPS);
        let mut now = Instant::now();
        for _ in 0..STEPS {
            app.handle(
                Event::Scroll {
                    pos: center,
                    delta: ScrollDelta::Pixels { x: 0.0, y: 90.0 },
                },
                now,
            );
            // Let the glide run to its end so every frame moves.
            now += Duration::from_millis(400);
            app.tick(now);
            let t = thread_cpu();
            app.render();
            times.push(thread_cpu().saturating_sub(t));
        }
        let name = match mode {
            ViewMode::Details => "Details",
            ViewMode::Icons => "Symbole",
        };
        println!("{name}, Maßstab {scale}: {}", stats(times));
    }
}
