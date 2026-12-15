// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Previews of the item views: lists, trees, icon grids, menus and the
//! file manager pane that combines them.

use std::time::Instant;

use pinkstar_kit::event::{Event, KeyEvent, Keysym, Modifiers, MouseButton};
use pinkstar_kit::geom::{Insets, Point, Size};
use pinkstar_kit::layout::{CrossAlign, Flex, Surface};
use pinkstar_kit::painter::Align;
use pinkstar_kit::widgets::{
    Column, GroupBox, IconGrid, Label, LabelStyle, ListView, VecModel, VecRow,
};
use pinkstar_kit::{App, WidgetId};

/// Name, size, kind, modification date and icon of a sample file.
const FILES: [(&str, &str, &str, &str, &str); 14] = [
    (
        "Bilder",
        "",
        "Ordner",
        "12.03.2003 09:14",
        "folder-pictures",
    ),
    (
        "Dokumente",
        "",
        "Ordner",
        "02.03.2003 17:40",
        "folder-documents",
    ),
    ("Musik", "", "Ordner", "28.02.2003 21:05", "folder-music"),
    ("Videos", "", "Ordner", "14.01.2003 11:52", "folder-videos"),
    (
        "Angebot Müller.pdf",
        "184 KB",
        "PDF-Dokument",
        "11.03.2003 16:20",
        "application-pdf",
    ),
    (
        "Bewerbungsunterlagen Firma Schulz.odt",
        "36 KB",
        "Textdokument",
        "10.03.2003 08:02",
        "x-office-document",
    ),
    (
        "Haushalt 2003.ods",
        "22 KB",
        "Tabelle",
        "09.03.2003 19:47",
        "x-office-spreadsheet",
    ),
    (
        "Katze im Schnee.png",
        "1,2 MB",
        "PNG-Bild",
        "08.03.2003 13:31",
        "image-png",
    ),
    (
        "Lieblingslied.ogg",
        "4,8 MB",
        "Audio",
        "07.03.2003 22:16",
        "audio-x-generic",
    ),
    (
        "Notizen.txt",
        "2 KB",
        "Text",
        "07.03.2003 10:09",
        "text-x-generic",
    ),
    (
        "Sicherung vom 1. März 2003.tar.gz",
        "312 MB",
        "Archiv",
        "01.03.2003 03:00",
        "package-x-generic",
    ),
    (
        "start.sh",
        "1 KB",
        "Skript",
        "27.02.2003 15:44",
        "text-x-script",
    ),
    (
        "Urlaub Ostsee.mp4",
        "86 MB",
        "Video",
        "20.02.2003 18:12",
        "video-x-generic",
    ),
    (
        "Zugticket.pdf",
        "92 KB",
        "PDF-Dokument",
        "18.02.2003 07:55",
        "application-pdf",
    ),
];

pub fn file_model() -> VecModel {
    VecModel::new(
        FILES
            .iter()
            .map(|&(name, size, kind, date, icon)| {
                VecRow::new(&[name, size, kind, date]).icon(icon)
            })
            .collect(),
    )
}

pub fn file_columns() -> Vec<Column> {
    vec![
        Column::new("Name", 200.0),
        Column::new("Größe", 72.0).align(Align::End),
        Column::new("Typ", 112.0),
        Column::new("Geändert", 128.0),
    ]
}

fn press(app: &mut App, pos: Point, mods: Modifiers, t: Instant) {
    app.handle(Event::Modifiers(mods), t);
    app.handle(Event::PointerMove(pos), t);
    for pressed in [true, false] {
        app.handle(
            Event::PointerButton {
                pos,
                button: MouseButton::Left,
                pressed,
            },
            t,
        );
    }
    app.handle(Event::Modifiers(Modifiers::NONE), t);
}

fn key(app: &mut App, k: Keysym, t: Instant) {
    app.handle(Event::Key(KeyEvent::press(k, Modifiers::NONE)), t);
}

fn center_of(app: &App, id: WidgetId) -> Point {
    app.rect(id).map_or(Point::new(0.0, 0.0), |r| r.center())
}

pub fn lists(app: &mut App, t: Instant) {
    let root = app.add(
        Flex::column()
            .spacing(12.0)
            .padding(Insets::all(12.0))
            .surface(Surface::Window),
    );
    app.add_child(root, Label::new("Listen").style(LabelStyle::Heading));
    let details = app.add_child(
        root,
        ListView::new(file_model())
            .columns(file_columns())
            .multi_select(true)
            .sorted(0, true),
    );
    app.update_props(details, |p| p.flex = 1.0);
    let bottom = app.add_child(root, Flex::row().spacing(12.0).cross(CrossAlign::Stretch));
    app.update_props(bottom, |p| p.max = Size::new(f32::INFINITY, 156.0));
    let simple = app.add_child(bottom, GroupBox::new("Einfache Liste"));
    app.update_props(simple, |p| p.flex = 1.0);
    let towns = VecModel::from_strings(&[
        "Berlin",
        "Bremen",
        "Dresden",
        "Erfurt",
        "Hamburg",
        "Hannover",
        "Kiel",
        "Magdeburg",
        "Mainz",
        "München",
        "Potsdam",
        "Saarbrücken",
        "Schwerin",
        "Stuttgart",
        "Wiesbaden",
    ]);
    let simple = app.add_child(simple, ListView::new(towns));
    let empty = app.add_child(bottom, GroupBox::new("Leer"));
    app.update_props(empty, |p| p.flex = 1.0);
    let empty = app.add_child(
        empty,
        ListView::new(VecModel::default()).placeholder("Dieser Ordner ist leer."),
    );
    app.update_props(empty, |p| p.flex = 1.0);
    app.set_root(root);
    app.render();

    // A multiple selection in the details list, then the keyboard moves
    // the focus ring to the simple list, whose selection stays pink while
    // the details selection turns graphite.
    let r = app.rect(details).unwrap_or_default();
    let row = |i: f32| Point::new(r.x + 60.0, r.y + 1.0 + 24.0 + 24.0 * i + 12.0);
    press(app, row(4.0), Modifiers::NONE, t);
    press(app, row(6.0), Modifiers::SHIFT, t);
    press(app, row(9.0), Modifiers::CTRL, t);
    app.handle(Event::PointerMove(row(2.0)), t);
    let c = center_of(app, simple);
    press(
        app,
        Point::new(c.x, app.rect(simple).map_or(0.0, |r| r.y + 13.0)),
        Modifiers::NONE,
        t,
    );
    key(app, Keysym::DOWN, t);
    key(app, Keysym::DOWN, t);
    app.handle(Event::PointerMove(row(2.0)), t);
}

/// Middle of an item's icon in an icon grid.
fn grid_icon(app: &App, grid: WidgetId, item: usize) -> Point {
    let r = app
        .widget::<IconGrid>(grid)
        .map(|g| g.item_rect(item))
        .unwrap_or_default();
    Point::new(r.center().x, r.y + 28.0)
}

pub fn grid(app: &mut App, t: Instant) {
    let root = app.add(
        Flex::column()
            .spacing(12.0)
            .padding(Insets::all(12.0))
            .surface(Surface::Window),
    );
    app.add_child(root, Label::new("Symbolansicht").style(LabelStyle::Heading));
    let grid = app.add_child(root, IconGrid::new(file_model()).multi_select(true));
    app.update_props(grid, |p| p.flex = 1.0);
    app.set_root(root);
    app.render();

    // Two items selected with the pointer, then the keyboard: the current
    // item shows its whole name and the focus cue; another item is hovered.
    press(app, grid_icon(app, grid, 4), Modifiers::NONE, t);
    press(app, grid_icon(app, grid, 5), Modifiers::SHIFT, t);
    for k in [Keysym::RIGHT, Keysym::LEFT] {
        app.handle(Event::Key(KeyEvent::press(k, Modifiers::SHIFT)), t);
    }
    app.handle(Event::PointerMove(grid_icon(app, grid, 9)), t);
}
