// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Previews of the item views: lists, trees, icon grids, menus and the
//! file manager pane that combines them.

use std::time::Instant;

use pinkstar_kit::event::{Event, KeyEvent, Keysym, Modifiers, MouseButton};
use pinkstar_kit::geom::{Insets, Point, Size};
use pinkstar_kit::layout::{CrossAlign, Flex, Surface};
use pinkstar_kit::painter::Align;
use pinkstar_kit::widgets::{
    Button, ButtonKind, Column, GroupBox, IconGrid, Label, LabelStyle, ListView, MenuBar, MenuItem,
    Separator, Splitter, TextArea, TextField, TreeItem, TreeView, VecModel, VecRow,
};
use pinkstar_kit::{App, Widget, WidgetId};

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

fn folder(id: usize, label: &str, icon: &str) -> TreeItem {
    TreeItem::new(id, label).icon(icon)
}

/// The folder tree of the file manager previews.
fn folders() -> Vec<TreeItem> {
    vec![
        folder(1, "Persönlicher Ordner", "user-home")
            .expanded(true)
            .child(folder(2, "Bilder", "folder-pictures"))
            .child(
                folder(3, "Dokumente", "folder-documents")
                    .expanded(true)
                    .child(folder(4, "Briefe", "folder").icon_expanded("folder-open"))
                    .child(folder(5, "Rechnungen", "folder").lazy(true))
                    .child(folder(6, "Steuer 2002", "folder")),
            )
            .child(folder(7, "Downloads", "folder-download").lazy(true))
            .child(folder(8, "Musik", "folder-music"))
            .child(folder(9, "Videos", "folder-videos")),
        folder(10, "Arbeitsplatz", "computer")
            .expanded(true)
            .child(folder(11, "System", "drive-harddisk-system"))
            .child(folder(12, "USB-Stick", "drive-removable-media-usb").lazy(true))
            .child(folder(13, "CD-Laufwerk", "drive-cdrom")),
        folder(14, "Netzwerk", "network-workgroup").lazy(true),
        folder(15, "Papierkorb", "user-trash-full"),
    ]
}

fn file_menus() -> MenuBar {
    MenuBar::new()
        .menu(
            "&Datei",
            vec![
                MenuItem::action("&Neuer Ordner", "new-folder")
                    .icon("folder-new")
                    .shortcut("Strg+Umschalt+N"),
                MenuItem::action("Ö&ffnen", "open").shortcut("Strg+O"),
                MenuItem::separator(),
                MenuItem::action("&Eigenschaften", "properties").shortcut("Alt+Eingabe"),
                MenuItem::separator(),
                MenuItem::action("&Schließen", "close").shortcut("Strg+W"),
            ],
        )
        .menu(
            "&Bearbeiten",
            vec![
                MenuItem::action("&Ausschneiden", "cut").icon("edit-cut"),
                MenuItem::action("&Kopieren", "copy").icon("edit-copy"),
                MenuItem::action("&Einfügen", "paste").icon("edit-paste"),
            ],
        )
        .menu(
            "&Ansicht",
            vec![
                MenuItem::radio("&Symbole", "icons", false),
                MenuItem::radio("&Details", "details", true),
                MenuItem::separator(),
                MenuItem::check("&Versteckte Dateien", "hidden", false),
            ],
        )
        .menu(
            "&Gehe zu",
            vec![MenuItem::action("&Persönlicher Ordner", "home").icon("go-home")],
        )
        .menu(
            "&Hilfe",
            vec![MenuItem::action("Ü&ber", "about").icon("help-about")],
        )
}

/// Menu bar, tool bar, a splitter with the folder tree and `view`, and a
/// status bar; `grid` checks the icon view switch. Returns the tree and the
/// view.
fn file_manager(
    app: &mut App,
    view: impl Widget,
    grid: bool,
    status: &str,
) -> (WidgetId, WidgetId) {
    let root = app.add(Flex::column().surface(Surface::Window));
    app.add_child(root, file_menus());
    let bar = app.add_child(
        root,
        Flex::row()
            .spacing(4.0)
            .padding(Insets::xy(4.0, 4.0))
            .cross(CrossAlign::Center)
            .surface(Surface::Chrome),
    );
    for (icon, tip) in [
        ("go-previous", "Zurück"),
        ("go-next", "Vor"),
        ("go-up", "Übergeordneter Ordner"),
    ] {
        let b = app.add_child(bar, Button::tool(icon));
        app.update_props(b, |p| p.tooltip = Some(tip.to_owned()));
    }
    app.add_child(bar, Separator::vertical());
    app.add_child(bar, Button::tool("view-refresh"));
    app.add_child(bar, Separator::vertical());
    for (icon, tip, on) in [
        ("view-list", "Details", !grid),
        ("view-grid", "Symbole", grid),
    ] {
        let b = app.add_child(
            bar,
            Button::tool(icon).kind(ButtonKind::ToolToggle).checked(on),
        );
        app.update_props(b, |p| p.tooltip = Some(tip.to_owned()));
    }
    app.add_child(bar, Separator::vertical());
    app.add_child(bar, Label::new("Adresse").style(LabelStyle::Dim));
    let address = app.add_child(bar, TextField::new("~/"));
    app.update_props(address, |p| p.flex = 1.0);

    let body = app.add_child(root, Flex::row().padding(Insets::all(8.0)));
    app.update_props(body, |p| p.flex = 1.0);
    let split = app.add_child(body, Splitter::horizontal().position(212.0));
    app.update_props(split, |p| p.flex = 1.0);
    let tree = app.add_child(split, TreeView::new(folders()));
    let view = app.add_child(split, view);

    let status_bar = app.add_child(
        root,
        Flex::row()
            .spacing(12.0)
            .padding(Insets::xy(8.0, 4.0))
            .cross(CrossAlign::Center)
            .surface(Surface::Chrome),
    );
    let s = app.add_child(status_bar, Label::new(status).style(LabelStyle::Dim));
    app.update_props(s, |p| p.flex = 1.0);
    app.add_child(
        status_bar,
        Label::new("Freier Speicher: 12,4 GB").style(LabelStyle::Dim),
    );
    app.set_root(root);
    app.render();
    app.with_widget::<TreeView, _>(tree, |t, cx| t.select(cx, Some(1)));
    (tree, view)
}

pub fn files(app: &mut App, t: Instant) {
    let list = ListView::new(file_model())
        .columns(file_columns())
        .multi_select(true)
        .sorted(0, true);
    let (tree, list) = file_manager(app, list, false, "14 Objekte, 3 ausgewählt (1,4 MB)");
    app.render();
    let r = app.rect(list).unwrap_or_default();
    let row = |i: f32| Point::new(r.x + 60.0, r.y + 1.0 + 24.0 + 24.0 * i + 12.0);
    press(app, row(5.0), Modifiers::NONE, t);
    press(app, row(7.0), Modifiers::SHIFT, t);
    // The pointer rests on a folder in the tree.
    let hover = app
        .widget::<TreeView>(tree)
        .and_then(|tv| tv.row_rect(8))
        .map_or(Point::new(0.0, 0.0), |r| {
            Point::new(r.x + 80.0, r.center().y)
        });
    app.handle(Event::PointerMove(hover), t);
}

pub fn icons(app: &mut App, t: Instant) {
    let grid = IconGrid::new(file_model()).multi_select(true);
    let (_, grid) = file_manager(app, grid, true, "14 Objekte");
    app.render();
    // A rubber band drawn from empty space below the items, still held.
    let r = app.rect(grid).unwrap_or_default();
    let from = Point::new(r.right() - 24.0, r.bottom() - 16.0);
    let to = grid_icon(app, grid, 7);
    let to = Point::new(to.x - 8.0, to.y - 8.0);
    app.handle(Event::PointerMove(from), t);
    app.handle(
        Event::PointerButton {
            pos: from,
            button: MouseButton::Left,
            pressed: true,
        },
        t,
    );
    for k in 1..=6 {
        let f = k as f32 / 6.0;
        let p = Point::new(from.x + (to.x - from.x) * f, from.y + (to.y - from.y) * f);
        app.handle(Event::PointerMove(p), t);
    }
}

const LETTER: &str = "Liebe Oma,\n\
\n\
vielen Dank für das Paket! Die Plätzchen waren schneller weg, als ich \
schreiben kann. Am Wochenende kommen wir dich besuchen, dann bringe ich \
die Fotos vom Urlaub mit.\n\
\n\
Viele Grüße";

pub fn menus(app: &mut App, t: Instant) {
    let root = app.add(Flex::column().surface(Surface::Window));
    let bar = app.add_child(
        root,
        MenuBar::new()
            .menu(
                "&Datei",
                vec![
                    MenuItem::action("&Neu", "new")
                        .icon("document-new")
                        .shortcut("Strg+N"),
                    MenuItem::action("Ö&ffnen …", "open")
                        .icon("document-open")
                        .shortcut("Strg+O"),
                    MenuItem::submenu(
                        "&Zuletzt geöffnet",
                        vec![
                            MenuItem::action("Brief an Oma.odt", "recent-1"),
                            MenuItem::action("Haushalt 2003.ods", "recent-2"),
                            MenuItem::action("Reiseplanung Ostsee.odt", "recent-3"),
                            MenuItem::separator(),
                            MenuItem::action("Liste &leeren", "recent-clear"),
                        ],
                    ),
                    MenuItem::separator(),
                    MenuItem::action("&Speichern", "save")
                        .icon("document-save")
                        .shortcut("Strg+S"),
                    MenuItem::action("Speichern &unter …", "save-as")
                        .icon("document-save-as")
                        .shortcut("Strg+Umschalt+S"),
                    MenuItem::separator(),
                    MenuItem::action("&Drucken …", "print")
                        .icon("document-print")
                        .shortcut("Strg+P")
                        .enabled(false),
                    MenuItem::check("&Zeilenumbruch", "wrap", true),
                    MenuItem::separator(),
                    MenuItem::action("&Beenden", "quit").shortcut("Strg+Q"),
                ],
            )
            .menu(
                "&Bearbeiten",
                vec![MenuItem::action("&Rückgängig", "undo").icon("edit-undo")],
            )
            .menu("&Format", vec![MenuItem::check("&Fett", "bold", false)])
            .menu("&Hilfe", vec![MenuItem::action("Ü&ber", "about")]),
    );
    let body = app.add_child(root, Flex::column().padding(Insets::all(8.0)));
    app.update_props(body, |p| p.flex = 1.0);
    let text = app.add_child(body, TextArea::new(LETTER));
    app.update_props(text, |p| p.flex = 1.0);
    app.set_root(root);
    app.render();
    // Datei opened with the pointer, then the keyboard walks down to the
    // submenu and opens it.
    let r = app.rect(bar).unwrap_or_default();
    press(
        app,
        Point::new(r.x + 24.0, r.center().y),
        Modifiers::NONE,
        t,
    );
    for k in [
        Keysym::DOWN,
        Keysym::DOWN,
        Keysym::DOWN,
        Keysym::RIGHT,
        Keysym::DOWN,
    ] {
        key(app, k, t);
    }
}
