// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Previews of the widgets for settings, monitors and viewers: number and
//! colour fields, the calendar, charts, a process table with a tree column,
//! the image canvas, message and about boxes and a tree item being dragged.

use std::borrow::Cow;
use std::sync::Arc;
use std::time::{Duration, Instant};

use pinkstar_kit::event::{Event, MouseButton};
use pinkstar_kit::geom::{Insets, Point, Size};
use pinkstar_kit::layout::{CrossAlign, Flex, Grid, Surface};
use pinkstar_kit::painter::Align;
use pinkstar_kit::theme::Rgba;
use pinkstar_kit::tiny_skia::{Color, Pixmap};
use pinkstar_kit::widget::DragPayload;
use pinkstar_kit::widgets::{
    AboutDialog, AboutInfo, Button, Calendar, Chart, ChartRange, ColorField, Column, Date,
    GroupBox, ImageCanvas, Label, LabelStyle, ListModel, ListView, MessageDialog, MessageKind,
    SpinBox, TreeItem, TreeView,
};
use pinkstar_kit::{App, Placement};

struct Procs;

/// Name, depth, expander, PID, CPU, memory and icon of a sample process.
type Proc = (
    &'static str,
    usize,
    Option<bool>,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
);

const PROCS: [Proc; 7] = [
    (
        "systemd",
        0,
        Some(true),
        "1",
        "0,0 %",
        "12,4 MB",
        "system-run",
    ),
    (
        "pinkstar-comp",
        1,
        Some(true),
        "812",
        "3,1 %",
        "88,2 MB",
        "preferences-desktop",
    ),
    (
        "foot",
        2,
        Some(false),
        "1204",
        "0,4 %",
        "24,0 MB",
        "utilities-terminal",
    ),
    (
        "pinkstar-files",
        2,
        None,
        "1388",
        "0,0 %",
        "41,7 MB",
        "system-file-manager",
    ),
    (
        "pinkstar-sysmon",
        2,
        None,
        "1502",
        "1,2 %",
        "18,3 MB",
        "utilities-system-monitor",
    ),
    ("pipewire", 1, None, "640", "0,8 %", "14,9 MB", "audio-card"),
    (
        "NetworkManager",
        1,
        None,
        "533",
        "0,0 %",
        "19,6 MB",
        "network-wired",
    ),
];

impl ListModel for Procs {
    fn len(&self) -> usize {
        PROCS.len()
    }

    fn text(&self, row: usize, column: usize) -> Cow<'_, str> {
        let p = PROCS[row];
        Cow::Borrowed(match column {
            0 => p.0,
            1 => p.3,
            2 => p.4,
            _ => p.5,
        })
    }

    fn icon(&self, row: usize) -> Option<&str> {
        Some(PROCS[row].6)
    }

    fn depth(&self, row: usize) -> usize {
        PROCS[row].1
    }

    fn expander(&self, row: usize) -> Option<bool> {
        PROCS[row].2
    }
}

fn chart_data(app: &mut App, chart: pinkstar_kit::WidgetId) {
    app.with_widget::<Chart, _>(chart, |c, cx| {
        for i in 0..60 {
            let x = i as f32;
            let cpu = 30.0 + 18.0 * (x / 6.0).sin() + 9.0 * (x / 2.3).cos();
            let ram = 52.0 + 4.0 * (x / 15.0).sin();
            c.push(cx, &[cpu, ram]);
        }
        c.set_caption(cx, "CPU 34 %  ·  RAM 54 %");
    });
}

pub fn widgets(app: &mut App, t: Instant) {
    let root = app.add(
        Flex::column()
            .spacing(12.0)
            .padding(Insets::all(12.0))
            .surface(Surface::Window),
    );
    app.add_child(
        root,
        Label::new("Weitere Bausteine").style(LabelStyle::Heading),
    );
    let top = app.add_child(root, Flex::row().spacing(12.0).cross(CrossAlign::Start));
    let fields = app.add_child(top, GroupBox::new("Felder"));
    let grid = app.add_child(fields, Grid::new(2).spacing(12.0, 8.0));
    app.add_child(grid, Label::new("Abstand"));
    app.add_child(grid, SpinBox::new(0.0, 64.0, 12.0).suffix(" px"));
    app.add_child(grid, Label::new("Deckkraft"));
    app.add_child(grid, SpinBox::new(0.0, 1.0, 0.85).step(0.05).decimals(2));
    app.add_child(grid, Label::new("Akzent"));
    app.add_child(grid, ColorField::new(Rgba::rgb(0xFF, 0x3D, 0x81)));
    app.add_child(grid, Label::new("Leiste"));
    app.add_child(grid, ColorField::new(Rgba::rgb(0x34, 0x34, 0x3D)));
    let cal = app.add_child(top, GroupBox::new("Kalender"));
    let today = Date::new(2026, 12, 15);
    app.add_child(cal, Calendar::new(Date::new(2026, 12, 18)).today(today));
    let chart_box = app.add_child(root, GroupBox::new("Verlauf"));
    let chart = app.add_child(
        chart_box,
        Chart::new(60)
            .series("CPU", Rgba::rgb(0xFF, 0x3D, 0x81))
            .line_series("RAM", Rgba::rgb(0x4D, 0xAB, 0xF7))
            .range(ChartRange::Fixed(0.0, 100.0))
            .unit(|v| format!("{v:.0} %")),
    );
    app.update_props(chart, |p| p.min = Size::new(0.0, 88.0));
    let table = app.add_child(
        root,
        ListView::new(Procs).tree(true).columns(vec![
            Column::new("Name", 260.0),
            Column::new("PID", 70.0).align(Align::End),
            Column::new("CPU", 70.0).align(Align::End),
            Column::new("Speicher", 90.0).align(Align::End),
        ]),
    );
    app.update_props(table, |p| p.flex = 1.0);
    app.set_root(root);
    app.render();
    chart_data(app, chart);
    app.set_focus(Some(table));
    let _ = t;
}

/// A gradient test picture with a pink star, standing in for a photo.
fn picture() -> Option<Pixmap> {
    let (w, h) = (480u32, 320u32);
    let mut p = Pixmap::new(w, h)?;
    for y in 0..h {
        for x in 0..w {
            let r = (40 + x * 180 / w) as u8;
            let g = (30 + y * 90 / h) as u8;
            let b = (90 + (x + y) * 120 / (w + h)) as u8;
            let i = ((y * w + x) * 4) as usize;
            p.data_mut()[i..i + 4].copy_from_slice(&[r, g, b, 255]);
        }
    }
    let mut paint = pinkstar_kit::tiny_skia::Paint::default();
    paint.set_color(Color::from_rgba8(255, 61, 129, 255));
    paint.anti_alias = true;
    if let Some(path) =
        pinkstar_kit::painter::star_path(pinkstar_kit::geom::Point::new(240.0, 160.0), 90.0, 0.0)
    {
        p.fill_path(
            &path,
            &paint,
            pinkstar_kit::tiny_skia::FillRule::Winding,
            pinkstar_kit::tiny_skia::Transform::identity(),
            None,
        );
    }
    Some(p)
}

pub fn viewer(app: &mut App, t: Instant) {
    let root = app.add(
        Flex::row()
            .spacing(12.0)
            .padding(Insets::all(12.0))
            .surface(Surface::Window),
    );
    let canvas = app.add_child(root, ImageCanvas::new());
    app.update_props(canvas, |p| p.flex = 1.0);
    let side = app.add_child(root, Flex::column().spacing(8.0));
    app.add_child(side, Label::new("Orte").style(LabelStyle::Bold));
    let payload = |name: &str| DragPayload {
        mime: "text/uri-list".into(),
        data: format!("file:///home/moritz/{name}"),
        label: name.into(),
        icon: Some("folder-pictures".into()),
    };
    let tree = app.add_child(
        side,
        TreeView::new(vec![TreeItem::new(1, "Persönlicher Ordner")
            .icon("user-home")
            .expanded(true)
            .child(
                TreeItem::new(2, "Bilder")
                    .icon("folder-pictures")
                    .drag(payload("Bilder")),
            )
            .child(
                TreeItem::new(3, "Urlaub")
                    .icon("folder")
                    .drag(payload("Urlaub")),
            )]),
    );
    app.update_props(tree, |p| p.min = Size::new(200.0, 0.0));
    app.update_props(tree, |p| p.flex = 1.0);
    app.add_child(side, Button::new("Zoom &100 %"));
    app.set_root(root);
    app.render();
    if let Some(pic) = picture() {
        app.with_widget::<ImageCanvas, _>(canvas, |c, cx| {
            c.set_image(cx, Some(Arc::new(pic)), Vec::new());
            c.set_zoom(cx, 1.5);
        });
    }
    app.render();
    // Pull "Bilder" out of the tree half way to the canvas.
    let from = app
        .widget::<TreeView>(tree)
        .and_then(|tv| tv.row_rect(2))
        .map(|r| Point::new(r.x + 60.0, r.center().y));
    if let Some(from) = from {
        let to = Point::new(from.x - 140.0, from.y + 60.0);
        app.handle(Event::PointerMove(from), t);
        app.handle(
            Event::PointerButton {
                pos: from,
                button: MouseButton::Left,
                pressed: true,
            },
            t,
        );
        for k in 1..=4 {
            let f = k as f32 / 4.0;
            let p = Point::new(from.x + (to.x - from.x) * f, from.y + (to.y - from.y) * f);
            app.handle(Event::PointerMove(p), t + Duration::from_millis(20 * k));
        }
    }
}

fn backdrop(app: &mut App) {
    let root = app.add(
        Flex::column()
            .padding(Insets::all(12.0))
            .surface(Surface::Window),
    );
    app.add_child(root, Label::new("Prozesse").style(LabelStyle::Heading));
    let list = app.add_child(
        root,
        ListView::new(Procs).tree(true).columns(vec![
            Column::new("Name", 260.0),
            Column::new("PID", 70.0).align(Align::End),
            Column::new("CPU", 70.0).align(Align::End),
            Column::new("Speicher", 90.0).align(Align::End),
        ]),
    );
    app.update_props(list, |p| p.flex = 1.0);
    app.set_root(root);
    app.render();
}

pub fn message(app: &mut App, _t: Instant) {
    backdrop(app);
    app.open_popup(
        MessageDialog::new(
            MessageKind::Question,
            "„foot“ beenden?",
            "Das Programm bekommt die Aufforderung, sich zu beenden. Nicht gespeicherte Daten können verloren gehen.",
        )
        .buttons(&["&Beenden", "&Abbrechen"])
        .default_button(1)
        .cancel_button(1),
        Placement::Center,
    );
}

pub fn about(app: &mut App, _t: Instant) {
    backdrop(app);
    app.open_popup(
        AboutDialog::new(AboutInfo {
            name: "Systemmonitor".into(),
            version: "0.1.0".into(),
            icon: "utilities-system-monitor".into(),
            description: "Zeigt Prozesse, Leistung, Datenträger und Sensoren des Rechners.".into(),
            copyright: "© 2026 Moritz Eckhard Nickel".into(),
            license: "Lizenz: MOL 1.0".into(),
            website: "github.com/MadeByMoritz/PinkStarOS-Desktop".into(),
        }),
        Placement::Center,
    );
}
