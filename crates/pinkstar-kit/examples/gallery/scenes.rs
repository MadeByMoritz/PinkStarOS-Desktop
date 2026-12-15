// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The window sized previews: every widget at once, a dialog and a file
//! manager pane.

use std::time::Instant;

use pinkstar_kit::event::{Event, KeyEvent, Keysym, Modifiers};
use pinkstar_kit::geom::{Insets, Size};
use pinkstar_kit::layout::{Axis, CrossAlign, Flex, Grid, Surface};
use pinkstar_kit::widgets::{
    Button, ButtonKind, CheckBox, ComboBox, Dialog, GroupBox, Image, Label, LabelStyle,
    ProgressBar, Radio, RadioGroup, ScrollArea, Separator, Slider, Spinner, Switch, Tabs, TextArea,
    TextField,
};
use pinkstar_kit::{App, WidgetId};

/// A window sized scene that builds its widget tree and plays its input.
pub struct Scene {
    pub name: &'static str,
    pub size: Size,
    /// Builds the tree and feeds scripted input; time starts at the given
    /// instant.
    pub build: fn(&mut App, Instant),
}

pub fn all() -> Vec<Scene> {
    vec![
        Scene {
            name: "widgets",
            size: Size::new(640.0, 560.0),
            build: crate::extras::widgets,
        },
        Scene {
            name: "viewer",
            size: Size::new(720.0, 400.0),
            build: crate::extras::viewer,
        },
        Scene {
            name: "message",
            size: Size::new(640.0, 400.0),
            build: crate::extras::message,
        },
        Scene {
            name: "about",
            size: Size::new(640.0, 440.0),
            build: crate::extras::about,
        },
        Scene {
            name: "controls",
            size: Size::new(640.0, 480.0),
            build: controls,
        },
        Scene {
            name: "text",
            size: Size::new(640.0, 480.0),
            build: text,
        },
        Scene {
            name: "lists",
            size: Size::new(640.0, 480.0),
            build: crate::views::lists,
        },
        Scene {
            name: "grid",
            size: Size::new(640.0, 480.0),
            build: crate::views::grid,
        },
        Scene {
            name: "files",
            size: Size::new(800.0, 520.0),
            build: crate::views::files,
        },
        Scene {
            name: "icons",
            size: Size::new(800.0, 520.0),
            build: crate::views::icons,
        },
        Scene {
            name: "menus",
            size: Size::new(640.0, 400.0),
            build: crate::views::menus,
        },
        Scene {
            name: "combo",
            size: Size::new(400.0, 200.0),
            build: combo,
        },
        Scene {
            name: "dialog",
            size: Size::new(440.0, 440.0),
            build: dialog,
        },
    ]
}

fn column(app: &mut App, parent: WidgetId, spacing: f32) -> WidgetId {
    app.add_child(parent, Flex::column().spacing(spacing))
}

fn row(app: &mut App, parent: WidgetId, spacing: f32) -> WidgetId {
    app.add_child(
        parent,
        Flex::row().spacing(spacing).cross(CrossAlign::Center),
    )
}

fn disabled(app: &mut App, id: WidgetId) {
    app.update_props(id, |p| p.disabled = true);
}

fn controls(app: &mut App, _t: Instant) {
    let root = app.add(
        Flex::column()
            .spacing(12.0)
            .padding(Insets::all(12.0))
            .surface(Surface::Window),
    );
    app.add_child(
        root,
        Label::new("Steuerelemente").style(LabelStyle::Heading),
    );
    let top = app.add_child(root, Flex::row().spacing(12.0).cross(CrossAlign::Start));

    let buttons = app.add_child(top, GroupBox::new("Knöpfe"));
    app.update_props(buttons, |p| p.flex = 1.0);
    let col = column(app, buttons, 8.0);
    let r = row(app, col, 8.0);
    app.add_child(r, Button::new("&Öffnen"));
    app.add_child(r, Button::new("OK").kind(ButtonKind::Default));
    app.add_child(r, Button::new("Abbrechen"));
    let r = row(app, col, 4.0);
    for icon in ["document-new", "document-open", "document-save"] {
        let b = app.add_child(r, Button::tool(icon));
        app.update_props(b, |p| p.tooltip = Some(icon.to_owned()));
    }
    app.add_child(r, Separator::vertical());
    app.add_child(
        r,
        Button::new("Fett").kind(ButtonKind::Toggle).checked(true),
    );
    app.add_child(r, Button::new("Kursiv").kind(ButtonKind::Toggle));
    let r = row(app, col, 8.0);
    let b = app.add_child(r, Button::new("Gesperrt"));
    disabled(app, b);
    app.add_child(r, Button::new("Mit Symbol").icon("edit-copy"));

    let choice = app.add_child(top, GroupBox::new("Auswahl"));
    app.update_props(choice, |p| p.flex = 1.0);
    let col = column(app, choice, 4.0);
    app.add_child(col, CheckBox::new("&Versteckte Dateien").checked(true));
    app.add_child(col, CheckBox::new("Vorschau anzeigen"));
    let c = app.add_child(col, CheckBox::new("Gesperrt").checked(true));
    disabled(app, c);
    app.add_child(col, Separator::horizontal());
    let group = app.add_child(col, RadioGroup::new(Axis::Vertical));
    app.add_child(group, Radio::new("Liste").checked(true));
    app.add_child(group, Radio::new("Symbole"));
    app.add_child(group, Radio::new("Details"));
    app.add_child(col, Separator::horizontal());
    app.add_child(col, Switch::new("WLAN").on(true));
    app.add_child(col, Switch::new("Bluetooth"));

    let values = app.add_child(root, GroupBox::new("Werte"));
    let col = column(app, values, 8.0);
    let r = row(app, col, 12.0);
    app.add_child(r, Label::new("Lautstärke"));
    let s = app.add_child(r, Slider::new(0.0, 100.0, 64.0).step(1.0));
    app.update_props(s, |p| p.flex = 1.0);
    let s = app.add_child(r, Slider::new(0.0, 100.0, 30.0));
    disabled(app, s);
    let r = row(app, col, 12.0);
    let p = app.add_child(r, ProgressBar::new(Some(0.62)));
    app.update_props(p, |p| p.flex = 1.0);
    let p = app.add_child(r, ProgressBar::new(None));
    app.update_props(p, |p| p.flex = 1.0);
    let r = row(app, col, 8.0);
    app.add_child(r, Spinner::new());
    app.add_child(r, Label::new("Wird geladen …").style(LabelStyle::Dim));
    app.set_root(root);
}

const NOTES: &str = "Einkauf für das Wochenende\n\
- Brot, Butter, Käse\n\
- Äpfel und Birnen vom Markt am Samstag früh, bevor es voll wird\n\
- Kaffee (ganze Bohnen)\n\
\n\
Termine\n\
Montag 9:00 Zahnarzt\n\
Dienstag 18:30 Chorprobe\n\
Donnerstag Werkstatt anrufen\n\
Freitag Paket abholen";

fn text(app: &mut App, t: Instant) {
    let root = app.add(
        Flex::column()
            .spacing(12.0)
            .padding(Insets::all(12.0))
            .surface(Surface::Window),
    );
    app.add_child(root, Label::new("Texteingabe").style(LabelStyle::Heading));
    let top = app.add_child(root, Flex::row().spacing(12.0).cross(CrossAlign::Start));

    let fields = app.add_child(top, GroupBox::new("Felder"));
    let grid = app.add_child(fields, Grid::new(2).spacing(8.0, 8.0).stretch(1));
    let mut first = None;
    let mut add = |app: &mut App, label: &str, field: TextField| -> WidgetId {
        app.add_child(grid, Label::new(label));
        let id = app.add_child(grid, field.width(176.0));
        first.get_or_insert(id);
        id
    };
    add(app, "Titel", TextField::new("Reisebericht Herbst"));
    add(
        app,
        "Suche",
        TextField::new("").placeholder("Dateien suchen …"),
    );
    add(app, "Kennwort", TextField::new("geheim123").password(true));
    add(
        app,
        "Ordner",
        TextField::new("~/Dokumente/Briefe").read_only(true),
    );
    let off = add(app, "Gesperrt", TextField::new("Nicht änderbar"));
    disabled(app, off);

    let list = app.add_child(top, GroupBox::new("Rollbereich"));
    app.update_props(list, |p| p.flex = 1.0);
    let area = app.add_child(list, ScrollArea::vertical());
    app.update_props(area, |p| p.max = Size::new(f32::INFINITY, 156.0));
    let col = column(app, area, 4.0);
    for (i, name) in [
        "Bilder",
        "Dokumente",
        "Downloads",
        "Musik",
        "Öffentlich",
        "Projekte",
        "Schreibtisch",
        "Videos",
        "Vorlagen",
        "Archiv",
    ]
    .iter()
    .enumerate()
    {
        app.add_child(col, CheckBox::new(name).checked(i % 3 == 0));
    }

    let notes = app.add_child(root, GroupBox::new("Notizen"));
    app.add_child(notes, TextArea::new(NOTES).rows(7));

    app.set_root(root);
    app.render();
    // Keyboard focus lands on the first field and selects its text.
    app.handle(Event::Key(KeyEvent::press(Keysym::TAB, Modifiers::NONE)), t);
}

fn combo(app: &mut App, t: Instant) {
    let root = app.add(
        Flex::column()
            .spacing(12.0)
            .padding(Insets::all(12.0))
            .surface(Surface::Window),
    );
    let group = app.add_child(root, GroupBox::new("Darstellung"));
    let grid = app.add_child(group, Grid::new(2).spacing(8.0, 8.0).stretch(1));
    app.add_child(grid, Label::new("&Farbschema"));
    let scheme = app.add_child(
        grid,
        ComboBox::new(&["Graphit", "Graphit hell", "Tinte", "Hoher Kontrast"]).selected(0),
    );
    app.add_child(grid, Label::new("&Schriftgröße"));
    app.add_child(
        grid,
        ComboBox::new(&["Klein", "Normal", "Groß"]).selected(1),
    );
    app.add_child(grid, Label::new("&Symbole"));
    let off = app.add_child(grid, ComboBox::new(&["PinkStar"]).selected(0));
    disabled(app, off);
    app.set_root(root);
    app.render();
    // Opened with the keyboard, the pointer on another entry.
    let at = app.rect(scheme).map(|r| r.center()).unwrap_or_default();
    app.handle(Event::PointerMove(at), t);
    for pressed in [true, false] {
        app.handle(
            Event::PointerButton {
                pos: at,
                button: pinkstar_kit::event::MouseButton::Left,
                pressed,
            },
            t,
        );
    }
    app.handle(
        Event::Key(KeyEvent::press(Keysym::DOWN, Modifiers::NONE)),
        t,
    );
    app.handle(
        Event::Key(KeyEvent::press(Keysym::DOWN, Modifiers::NONE)),
        t,
    );
}

/// A label and a value in a two column form.
/// A dim label in the first column of a fact grid; the fixed width keeps
/// the value columns of grids split by separators aligned.
fn fact_label(app: &mut App, grid: WidgetId, label: &str) {
    let l = app.add_child(grid, Label::new(label).style(LabelStyle::Dim));
    app.update_props(l, |p| p.min.w = 80.0);
}

fn fact(app: &mut App, grid: WidgetId, label: &str, value: &str) {
    fact_label(app, grid, label);
    app.add_child(grid, Label::new(value));
}

fn dialog(app: &mut App, t: Instant) {
    let root = app.add(Dialog::new().default_button(0).cancel_button(1));
    let tabs = app.add_child(
        root,
        Tabs::new()
            .tab("&Allgemein")
            .tab("&Berechtigungen")
            .tab("Ö&ffnen mit"),
    );
    let page = app.add_child(tabs, Flex::column().spacing(8.0));
    let head = row(app, page, 12.0);
    app.add_child(head, Image::icon("x-office-spreadsheet", 32.0));
    let name = app.add_child(head, TextField::new("Haushalt 2003.ods"));
    app.update_props(name, |p| p.flex = 1.0);
    app.add_child(page, Separator::horizontal());
    let grid = app.add_child(page, Grid::new(2).spacing(12.0, 8.0).stretch(1));
    fact(app, grid, "Typ", "Tabelle (ODS)");
    fact(app, grid, "Ort", "~/Dokumente");
    fact(app, grid, "Größe", "22 KB (22.528 Bytes)");
    app.add_child(page, Separator::horizontal());
    let grid = app.add_child(page, Grid::new(2).spacing(12.0, 8.0).stretch(1));
    fact(app, grid, "Erstellt", "03.01.2003 10:12");
    fact(app, grid, "Geändert", "09.03.2003 19:47");
    fact_label(app, grid, "Öffnen mit");
    app.add_child(
        grid,
        ComboBox::new(&["Tabellenkalkulation", "Texteditor"]).selected(0),
    );
    app.add_child(page, Separator::horizontal());
    let flags = row(app, page, 16.0);
    app.add_child(flags, CheckBox::new("&Schreibgeschützt"));
    app.add_child(flags, CheckBox::new("&Versteckt"));

    let rights = app.add_child(tabs, Flex::column().spacing(8.0));
    app.add_child(rights, CheckBox::new("Ausführbar").checked(false));
    app.add_child(tabs, Flex::column());

    app.add_child(root, Button::new("OK").kind(ButtonKind::Default));
    app.add_child(root, Button::new("Abbrechen"));
    let apply = app.add_child(root, Button::new("Ü&bernehmen"));
    disabled(app, apply);
    app.set_root(root);
    app.render();
    // The keyboard is on the tab strip.
    app.set_focus(Some(tabs));
    app.handle(
        Event::Key(KeyEvent::press(Keysym::LEFT, Modifiers::NONE)),
        t,
    );
}
