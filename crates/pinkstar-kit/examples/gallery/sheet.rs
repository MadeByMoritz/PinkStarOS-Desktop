// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The state sheet: every control in a row, every interaction state in a
//! column. Each cell is a tiny app of its own, so hover, press and focus
//! can be shown side by side.

use std::time::Instant;

use pinkstar_kit::event::{Event, KeyEvent, Keysym, Modifiers, MouseButton};
use pinkstar_kit::geom::{Insets, Point, Size};
use pinkstar_kit::layout::{CrossAlign, Flex, Grid, MainAlign, Spacer, Surface};
use pinkstar_kit::theme::Theme;
use pinkstar_kit::tiny_skia::{Pixmap, PixmapPaint, Transform};
use pinkstar_kit::widgets::{
    Button, ButtonKind, CheckBox, ComboBox, Label, LabelStyle, Radio, Slider, Switch, TextField,
};
use pinkstar_kit::{App, Widget, WidgetId};

use crate::settle;

const CELL: Size = Size::new(168.0, 40.0);
/// Room below the last row, so the list of the pressed combo box in it
/// shows instead of being cut off at the cell edge.
const POPUP_ROOM: f32 = 88.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Normal,
    Hover,
    Pressed,
    Focus,
    Disabled,
}

const STATES: [(State, &str); 5] = [
    (State::Normal, "Normal"),
    (State::Hover, "Zeiger darüber"),
    (State::Pressed, "Gedrückt"),
    (State::Focus, "Tastaturfokus"),
    (State::Disabled, "Gesperrt"),
];

type Make = fn() -> Box<dyn Widget>;

fn rows() -> Vec<(&'static str, Make)> {
    vec![
        ("Knopf", || Box::new(Button::new("&Übernehmen"))),
        ("Standardknopf", || {
            Box::new(Button::new("OK").kind(ButtonKind::Default))
        }),
        ("Umschalter an", || {
            Box::new(Button::new("Fett").kind(ButtonKind::Toggle).checked(true))
        }),
        ("Werkzeug", || {
            Box::new(
                Button::new("Kopieren")
                    .icon("edit-copy")
                    .kind(ButtonKind::Tool),
            )
        }),
        ("Werkzeug an", || {
            Box::new(
                Button::tool("view-grid")
                    .kind(ButtonKind::ToolToggle)
                    .checked(true),
            )
        }),
        ("Ankreuzfeld", || Box::new(CheckBox::new("Vorschau"))),
        ("Angekreuzt", || {
            Box::new(CheckBox::new("Vorschau").checked(true))
        }),
        ("Optionsfeld", || Box::new(Radio::new("Symbole"))),
        ("Ausgewählt", || {
            Box::new(Radio::new("Liste").checked(true))
        }),
        ("Schalter aus", || Box::new(Switch::new("WLAN"))),
        ("Schalter an", || Box::new(Switch::new("WLAN").on(true))),
        ("Schieberegler", || {
            Box::new(Slider::new(0.0, 100.0, 40.0).step(1.0))
        }),
        ("Textfeld", || {
            Box::new(TextField::new("Notiz").width(144.0))
        }),
        ("Leeres Feld", || {
            Box::new(TextField::new("").placeholder("Suchen …").width(144.0))
        }),
        ("Auswahlliste", || {
            Box::new(ComboBox::new(&["Symbole", "Liste", "Spalten"]).width(144.0))
        }),
    ]
}

/// One control in one state, with `below` extra room under the cell.
fn cell(make: Make, state: State, below: f32, scale: f32) -> Result<Pixmap, String> {
    let size = Size::new(CELL.w, CELL.h + below);
    let mut app = App::new(Theme::default(), size, scale).ok_or("no frame buffer")?;
    let root = app.add(
        Flex::column()
            .padding(Insets {
                bottom: below,
                ..Insets::xy(12.0, 0.0)
            })
            .cross(CrossAlign::Start)
            .main(MainAlign::Center)
            .surface(Surface::Window),
    );
    let widget = app.add_boxed_child(root, make());
    app.set_root(root);
    app.render();
    let t = Instant::now();
    let center = app
        .rect(widget)
        .map(|r| Point::new(r.x + r.w / 2.0, r.y + r.h / 2.0))
        .unwrap_or_default();
    match state {
        State::Normal => {}
        State::Hover => app.handle(Event::PointerMove(center), t),
        State::Pressed => {
            app.handle(Event::PointerMove(center), t);
            app.handle(
                Event::PointerButton {
                    pos: center,
                    button: MouseButton::Left,
                    pressed: true,
                },
                t,
            );
        }
        State::Focus => {
            app.handle(Event::Key(KeyEvent::press(Keysym::TAB, Modifiers::NONE)), t);
        }
        State::Disabled => app.update_props(widget, |p| p.disabled = true),
    }
    settle(&mut app, t);
    Ok(app.frame().clone())
}

/// The whole sheet at `scale`.
pub fn states(scale: f32) -> Result<Pixmap, String> {
    let rows = rows();
    let label_w = 128.0;
    let size = Size::new(
        24.0 + label_w + CELL.w * STATES.len() as f32,
        24.0 + 28.0 + CELL.h * rows.len() as f32 + POPUP_ROOM,
    );
    let mut app = App::new(Theme::default(), size, scale).ok_or("no frame buffer")?;
    let root = app.add(
        Grid::new(STATES.len() + 1)
            .spacing(0.0, 0.0)
            .padding(Insets::all(12.0)),
    );
    let wrapper = |app: &mut App, root: WidgetId| -> WidgetId {
        app.add_child(root, Flex::column().surface(Surface::Window))
    };
    let corner = wrapper(&mut app, root);
    app.add_child(corner, Spacer::new(label_w, 28.0));
    for (_, title) in STATES {
        app.add_child(root, Label::new(title).style(LabelStyle::Dim));
    }
    let mut slots: Vec<Vec<WidgetId>> = Vec::new();
    for (name, _) in &rows {
        app.add_child(root, Label::new(name).style(LabelStyle::Bold));
        let mut line = Vec::new();
        for _ in STATES {
            line.push(app.add_child(root, Spacer::new(CELL.w, CELL.h)));
        }
        slots.push(line);
    }
    let window = app.add(Flex::column().surface(Surface::Window));
    app.append(window, root);
    app.set_root(window);
    app.render();
    let mut frame = app.frame().clone();
    for (i, ((_, make), line)) in rows.iter().zip(&slots).enumerate() {
        let below = if i + 1 == rows.len() { POPUP_ROOM } else { 0.0 };
        for ((state, _), slot) in STATES.iter().zip(line) {
            let pix = cell(*make, *state, below, scale)?;
            let r = app.rect(*slot).unwrap_or_default();
            frame.draw_pixmap(
                (r.x * scale).round() as i32,
                (r.y * scale).round() as i32,
                pix.as_ref(),
                &PixmapPaint::default(),
                Transform::identity(),
                None,
            );
        }
    }
    Ok(frame)
}
