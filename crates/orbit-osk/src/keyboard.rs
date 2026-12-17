// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The widget: five rows of plastic keys. Shift, Ctrl, Super, Alt and AltGr
//! wait for the next key after one tap and stay down after two.

use orbit_i18n::tr;
use orbit_kit::app::Cx;
use orbit_kit::event::MouseButton;
use orbit_kit::geom::{Point, Rect, Size};
use orbit_kit::painter::{Align, Painter};
use orbit_kit::theme::{PlasticKind, VisualState};
use orbit_kit::widget::{ActionKind, PaintCx, Response, Widget, WidgetEvent};

use crate::legends::Legends;

const BACKSPACE: u32 = 14;
const TAB: u32 = 15;
const ENTER: u32 = 28;
const LEFT_CTRL: u32 = 29;
const LEFT_SHIFT: u32 = 42;
const RIGHT_SHIFT: u32 = 54;
const LEFT_ALT: u32 = 56;
const SPACE: u32 = 57;
const CAPS: u32 = 58;
const ALT_GR: u32 = 100;
const SUPER: u32 = 125;

/// Width of every row in keys.
const UNITS: f32 = 15.25;
const ROWS: usize = 5;
const GAP: f32 = 4.0;
const MARGIN: f32 = 8.0;
/// Keys grow with the screen, but not without end.
const LARGEST_UNIT: f32 = 76.0;
const ROW: f32 = 46.0;

/// What a key does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Key {
    /// Sends this code of the kernel.
    Code(u32),
    /// Sends it with the next key.
    Modifier(u32),
    Layout,
    Hide,
}

/// What the program has to do after a touch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stroke {
    Key { code: u32, pressed: bool },
    Layout,
    Hide,
}

impl Stroke {
    fn command(&self) -> String {
        match self {
            Stroke::Key { code, pressed } => {
                format!("{} {code}", if *pressed { "down" } else { "up" })
            }
            Stroke::Layout => "layout".into(),
            Stroke::Hide => "hide".into(),
        }
    }

    /// Reads the action of the widget.
    pub fn of(action: &ActionKind) -> Option<Self> {
        let ActionKind::Menu(command) = action else {
            return None;
        };
        Some(match command.split_once(' ') {
            Some((way, code)) => Stroke::Key {
                code: code.parse().ok()?,
                pressed: way == "down",
            },
            None if command == "layout" => Stroke::Layout,
            None => Stroke::Hide,
        })
    }
}

/// The rows with the width of each key. Codes without a fixed name get the
/// signs of the layout.
fn rows(layouts: usize) -> [Vec<(Key, f32)>; ROWS] {
    use Key::{Code, Hide, Layout, Modifier};
    let row = |start: &[(Key, f32)], codes: &[u32], end: &[(Key, f32)]| {
        let mut keys = start.to_vec();
        keys.extend(codes.iter().map(|c| (Code(*c), 1.0)));
        keys.extend(end);
        keys
    };
    let range = |from: u32, to: u32| (from..=to).collect::<Vec<_>>();
    let mut last = vec![
        (Modifier(LEFT_CTRL), 1.25),
        (Modifier(SUPER), 1.25),
        (Modifier(LEFT_ALT), 1.25),
    ];
    if layouts > 1 {
        last.extend([(Code(SPACE), 5.0), (Modifier(ALT_GR), 1.25), (Layout, 1.25)]);
    } else {
        last.extend([(Code(SPACE), 6.25), (Modifier(ALT_GR), 1.25)]);
    }
    last.extend([
        (Code(105), 1.0),
        (Code(108), 1.0),
        (Code(106), 1.0),
        (Hide, 1.0),
    ]);
    [
        row(
            &[(Code(1), 1.0), (Code(41), 1.0)],
            &range(2, 13),
            &[(Code(BACKSPACE), 1.25)],
        ),
        row(&[(Code(TAB), 1.5)], &range(16, 27), &[(Code(111), 1.75)]),
        row(
            &[(Code(CAPS), 1.25)],
            &[range(30, 40), vec![43]].concat(),
            &[(Code(ENTER), 2.0)],
        ),
        row(
            &[(Modifier(LEFT_SHIFT), 1.25), (Code(86), 1.0)],
            &range(44, 53),
            &[(Code(103), 1.0), (Modifier(RIGHT_SHIFT), 2.0)],
        ),
        last,
    ]
}

/// Modifiers that are down, and whether they stay.
#[derive(Debug, Clone, Default, PartialEq)]
struct Modifiers(Vec<(u32, bool)>);

impl Modifiers {
    /// Off, for the next key, down until tapped again, off.
    fn tap(&mut self, code: u32) {
        match self.0.iter_mut().find(|(c, _)| *c == code) {
            None => self.0.push((code, false)),
            Some((_, stays)) if !*stays => *stays = true,
            Some(_) => self.0.retain(|(c, _)| *c != code),
        }
    }

    fn has(&self, codes: &[u32]) -> bool {
        self.0.iter().any(|(c, _)| codes.contains(c))
    }

    /// A key was typed: those for one key go up.
    fn used(&mut self) {
        self.0.retain(|(_, stays)| *stays);
    }
}

pub struct Keyboard {
    legends: Legends,
    layout: usize,
    rows: [Vec<(Key, f32)>; ROWS],
    modifiers: Modifiers,
    caps: bool,
    hover: Option<(usize, usize)>,
    /// The key held, and what was sent down for it in order.
    held: Option<((usize, usize), Vec<u32>)>,
}

impl Keyboard {
    pub fn new(legends: Legends) -> Self {
        Self {
            rows: rows(legends.count()),
            legends,
            layout: 0,
            modifiers: Modifiers::default(),
            caps: false,
            hover: None,
            held: None,
        }
    }

    pub fn set_layout(&mut self, cx: &mut Cx<'_>, layout: usize) {
        if self.layout != layout {
            self.layout = layout;
            cx.request_paint();
        }
    }

    pub fn set_legends(&mut self, cx: &mut Cx<'_>, legends: Legends) {
        self.rows = rows(legends.count());
        self.legends = legends;
        self.hover = None;
        cx.request_paint();
    }

    pub const HEIGHT: f32 = ROWS as f32 * ROW + 2.0 * MARGIN;

    fn level(&self) -> usize {
        let shift = self.modifiers.has(&[LEFT_SHIFT, RIGHT_SHIFT]);
        usize::from(shift) + 2 * usize::from(self.modifiers.has(&[ALT_GR]))
    }

    /// What a key writes now; empty for keys that write nothing.
    pub fn text(&self, code: u32) -> String {
        if code == SPACE {
            return " ".into();
        }
        let level = self.level();
        let plain = self.legends.get(self.layout, code, level);
        // Caps lock turns letters around and leaves the rest.
        let other = self.legends.get(self.layout, code, level ^ 1);
        if self.caps && plain != other && plain.to_lowercase() == other.to_lowercase() {
            other.to_owned()
        } else {
            plain.to_owned()
        }
    }

    fn label(&self, key: Key) -> String {
        match key {
            Key::Code(1) => "Esc".into(),
            Key::Code(TAB) => "Tab".into(),
            Key::Code(111) => tr("Entf").into(),
            Key::Code(SPACE) => String::new(),
            Key::Code(code) => self.text(code),
            Key::Modifier(LEFT_CTRL) => tr("Strg").into(),
            Key::Modifier(SUPER) => "Super".into(),
            Key::Modifier(LEFT_ALT) => "Alt".into(),
            Key::Modifier(ALT_GR) => "AltGr".into(),
            Key::Modifier(_) => String::new(),
            Key::Layout | Key::Hide => String::new(),
        }
    }

    fn icon(key: Key) -> Option<&'static str> {
        Some(match key {
            Key::Code(BACKSPACE) => "osk-backspace",
            Key::Code(ENTER) => "osk-enter",
            Key::Code(CAPS) => "osk-caps",
            Key::Modifier(LEFT_SHIFT | RIGHT_SHIFT) => "osk-shift",
            Key::Code(103) => "pan-up",
            Key::Code(108) => "pan-down",
            Key::Code(105) => "pan-start",
            Key::Code(106) => "pan-end",
            Key::Layout => "osk-layout",
            Key::Hide => "osk-hide",
            _ => return None,
        })
    }

    fn rect(&self, area: Rect, row: usize, column: usize) -> Rect {
        // On wide screens the keys stay together in the middle.
        let unit = ((area.w - 2.0 * MARGIN) / UNITS).min(LARGEST_UNIT);
        let left = area.x + ((area.w - unit * UNITS) / 2.0).round();
        let height = (area.h - 2.0 * MARGIN) / ROWS as f32;
        let keys = self.rows.get(row).map(Vec::as_slice).unwrap_or_default();
        let before: f32 = keys.iter().take(column).map(|k| k.1).sum();
        let width = keys.get(column).map_or(0.0, |k| k.1);
        Rect::new(
            left + before * unit + GAP / 2.0,
            area.y + MARGIN + row as f32 * height + GAP / 2.0,
            width * unit - GAP,
            height - GAP,
        )
    }

    /// The key at a point; the gaps belong to their neighbours.
    fn at(&self, area: Rect, pos: Point) -> Option<(usize, usize)> {
        (0..ROWS)
            .flat_map(|r| (0..self.rows[r].len()).map(move |c| (r, c)))
            .find(|(r, c)| self.rect(area, *r, *c).inflate(GAP / 2.0).contains(pos))
    }

    fn press(&mut self, cx: &mut Cx<'_>, place: (usize, usize)) {
        let Some((key, _)) = self.rows[place.0].get(place.1).copied() else {
            return;
        };
        let mut sent = Vec::new();
        match key {
            Key::Modifier(code) => {
                self.modifiers.tap(code);
                // A modifier alone does something, too: Super opens the
                // start menu. It counts once it is tapped a second time.
                if code == SUPER && self.modifiers.0.contains(&(SUPER, true)) {
                    self.modifiers.tap(SUPER);
                    sent.push(SUPER);
                }
            }
            Key::Code(code) => {
                if code == CAPS {
                    self.caps = !self.caps;
                }
                sent.extend(self.modifiers.0.iter().map(|(c, _)| *c));
                sent.push(code);
            }
            Key::Layout | Key::Hide => {}
        }
        for code in &sent {
            emit(
                cx,
                Stroke::Key {
                    code: *code,
                    pressed: true,
                },
            );
        }
        self.held = Some((place, sent));
        cx.request_paint();
    }

    fn release(&mut self, cx: &mut Cx<'_>, inside: bool) {
        let Some((place, sent)) = self.held.take() else {
            return;
        };
        for code in sent.iter().rev() {
            emit(
                cx,
                Stroke::Key {
                    code: *code,
                    pressed: false,
                },
            );
        }
        match self.rows[place.0].get(place.1) {
            Some((Key::Layout, _)) if inside => emit(cx, Stroke::Layout),
            Some((Key::Hide, _)) if inside => emit(cx, Stroke::Hide),
            Some((Key::Code(_), _)) => self.modifiers.used(),
            _ => {}
        }
        cx.request_paint();
    }
}

fn emit(cx: &mut Cx<'_>, stroke: Stroke) {
    cx.emit(ActionKind::Menu(stroke.command()));
}

/// Adds the symbols of the keys to the icons of the window.
pub fn register_icons(app: &mut orbit_kit::App) {
    const ICONS: [(&str, &str); 6] = [
        ("osk-backspace", "M8 5h12v14H8l-6-7zM10.5 9l6 6M16.5 9l-6 6"),
        ("osk-enter", "M20 5v8H5M9 9l-4 4 4 4"),
        ("osk-caps", "M12 3l8 8h-4v5H8v-5H4zM8 20h8"),
        ("osk-shift", "M12 4l8 8h-4v7H8v-7H4z"),
        (
            "osk-layout",
            "M12 3a9 9 0 1 0 .01 0M3 12h18M12 3c-5 5-5 13 0 18M12 3c5 5 5 13 0 18",
        ),
        (
            "osk-hide",
            "M3 4h18v10H3zM7 8h.1M12 8h.1M17 8h.1M8 11h8M9 18l3 3 3-3",
        ),
    ];
    for (name, path) in ICONS {
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"><path d=\"{path}\" \
             fill=\"none\" stroke=\"#f2f2f6\" stroke-width=\"1.8\" stroke-linecap=\"round\" \
             stroke-linejoin=\"round\"/></svg>"
        );
        app.resources().icons.register(name, &svg);
    }
}

impl Widget for Keyboard {
    fn measure(&mut self, _cx: &mut Cx<'_>, avail: Size) -> Size {
        let width = if avail.w.is_finite() { avail.w } else { 1200.0 };
        Size::new(width, Self::HEIGHT)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme().clone();
        let pal = &theme.palette;
        let radius = theme.metrics.radius;
        p.round_rect(
            cx.rect,
            0.0,
            orbit_kit::painter::Fill::Vertical(&theme.chrome_stops()),
        );
        let held = self.held.as_ref().map(|(place, _)| *place);
        for r in 0..ROWS {
            for c in 0..self.rows[r].len() {
                let (key, _) = self.rows[r][c];
                let rect = self.rect(cx.rect, r, c);
                let (waits, stays) = match key {
                    Key::Modifier(code) => {
                        let found = self.modifiers.0.iter().find(|(m, _)| *m == code);
                        (found.is_some(), found.is_some_and(|(_, stays)| *stays))
                    }
                    Key::Code(CAPS) => (self.caps, self.caps),
                    _ => (false, false),
                };
                let state = VisualState {
                    hover: if self.hover == Some((r, c)) { 1.0 } else { 0.0 },
                    pressed: held == Some((r, c)) || stays,
                    disabled: cx.disabled,
                };
                let kind = if waits {
                    PlasticKind::Accent
                } else {
                    PlasticKind::Button
                };
                p.plastic(rect, radius, &theme.plastic(kind, state));
                if let Some(icon) = Self::icon(key) {
                    let size = 18.0;
                    let at = Rect::new(
                        rect.x + (rect.w - size) / 2.0,
                        rect.y + (rect.h - size) / 2.0,
                        size,
                        size,
                    );
                    p.icon(at, icon, 1.0);
                    continue;
                }
                let label = self.label(key);
                let sign = label.chars().count() == 1;
                let font = if sign {
                    theme.fonts.heading
                } else {
                    theme.fonts.ui
                };
                p.text(rect, &label, font, pal.text, Align::Center);
                // What AltGr writes stands small in the corner.
                if let Key::Code(code) = key {
                    let third = self.legends.get(self.layout, code, 2);
                    let known = self.legends.get(self.layout, code, 0);
                    if sign && self.level() < 2 && !third.is_empty() && third != known {
                        let corner =
                            Rect::new(rect.right() - 18.0, rect.bottom() - 18.0, 14.0, 16.0);
                        p.text(corner, third, theme.fonts.small, pal.text_dim, Align::End);
                    }
                }
            }
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        let area = cx.rect();
        match event {
            WidgetEvent::PointerMove(pos) => {
                let hover = self.at(area, pos);
                if hover != self.hover {
                    self.hover = hover;
                    cx.request_paint();
                }
                Response::Handled
            }
            WidgetEvent::PointerLeave => {
                self.hover = None;
                cx.request_paint();
                Response::Handled
            }
            WidgetEvent::Press {
                pos,
                button: MouseButton::Left,
                ..
            } => match self.at(area, pos) {
                Some(place) => {
                    self.release(cx, false);
                    self.press(cx, place);
                    Response::Capture
                }
                None => Response::Handled,
            },
            WidgetEvent::Release { pos, .. } => {
                let same = self.held.as_ref().map(|(p, _)| *p) == self.at(area, pos);
                self.release(cx, same);
                Response::Handled
            }
            _ => Response::Ignored,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbit_kit::event::Event;
    use orbit_kit::theme::Theme;
    use orbit_kit::{App, WidgetId};
    use std::time::Instant;

    fn app(layouts: &[&str]) -> (App, WidgetId) {
        let settings = orbit_settings::Keyboard {
            layouts: layouts.iter().map(|l| (*l).to_owned()).collect(),
            ..orbit_settings::Keyboard::default()
        };
        let size = Size::new(1280.0, Keyboard::HEIGHT);
        let mut app = App::new(Theme::default(), size, 1.0).unwrap_or_else(|| panic!("surface"));
        let id = app.add(Keyboard::new(Legends::new(&settings)));
        app.set_root(id);
        app.render();
        (app, id)
    }

    fn tap(app: &mut App, id: WidgetId, wanted: Key) -> Vec<Stroke> {
        let area = app.rect(id).unwrap_or_else(|| panic!("no area"));
        let pos = app
            .with_widget::<Keyboard, _>(id, |k, _| {
                let place = (0..ROWS)
                    .flat_map(|r| (0..k.rows[r].len()).map(move |c| (r, c)))
                    .find(|(r, c)| k.rows[*r][*c].0 == wanted)
                    .unwrap_or_else(|| panic!("no key {wanted:?}"));
                let r = k.rect(area, place.0, place.1);
                Point::new(r.x + r.w / 2.0, r.y + r.h / 2.0)
            })
            .unwrap_or_else(|| panic!("no keyboard"));
        app.handle(Event::PointerMove(pos), Instant::now());
        for pressed in [true, false] {
            app.handle(
                Event::PointerButton {
                    pos,
                    button: MouseButton::Left,
                    pressed,
                },
                Instant::now(),
            );
        }
        app.take_actions()
            .iter()
            .filter_map(|a| Stroke::of(&a.kind))
            .collect()
    }

    fn keys(strokes: &[Stroke]) -> Vec<(u32, bool)> {
        strokes
            .iter()
            .filter_map(|s| match s {
                Stroke::Key { code, pressed } => Some((*code, *pressed)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn rows_are_equally_wide() {
        for layouts in [1, 2] {
            for row in rows(layouts) {
                let width: f32 = row.iter().map(|k| k.1).sum();
                assert!((width - UNITS).abs() < 0.001, "{row:?} is {width}");
            }
        }
    }

    #[test]
    fn shift_waits_for_one_key() {
        let (mut app, id) = app(&["de"]);
        assert_eq!(tap(&mut app, id, Key::Modifier(LEFT_SHIFT)), []);
        let text = app.with_widget::<Keyboard, _>(id, |k, _| k.text(30));
        assert_eq!(text.as_deref(), Some("A"));
        let first = tap(&mut app, id, Key::Code(30));
        assert_eq!(
            keys(&first),
            [(42, true), (30, true), (30, false), (42, false)]
        );
        let second = tap(&mut app, id, Key::Code(30));
        assert_eq!(keys(&second), [(30, true), (30, false)]);
    }

    #[test]
    fn tapped_twice_it_stays() {
        let (mut app, id) = app(&["de"]);
        for _ in 0..2 {
            tap(&mut app, id, Key::Modifier(LEFT_CTRL));
        }
        for _ in 0..2 {
            let sent = tap(&mut app, id, Key::Code(46));
            assert_eq!(keys(&sent).first(), Some(&(LEFT_CTRL, true)));
        }
        tap(&mut app, id, Key::Modifier(LEFT_CTRL));
        assert_eq!(keys(&tap(&mut app, id, Key::Code(46))).len(), 2);
    }

    #[test]
    fn super_twice_opens_the_start_menu() {
        let (mut app, id) = app(&["de"]);
        assert_eq!(tap(&mut app, id, Key::Modifier(SUPER)), []);
        let sent = tap(&mut app, id, Key::Modifier(SUPER));
        assert_eq!(keys(&sent), [(SUPER, true), (SUPER, false)]);
        assert_eq!(keys(&tap(&mut app, id, Key::Code(30))).len(), 2);
    }

    #[test]
    fn layout_key_only_with_a_choice() {
        let (mut app, id) = app(&["de", "us"]);
        assert_eq!(tap(&mut app, id, Key::Layout), [Stroke::Layout]);
        assert_eq!(tap(&mut app, id, Key::Hide), [Stroke::Hide]);
        assert!(!rows(1).concat().iter().any(|k| k.0 == Key::Layout));
    }

    #[test]
    fn caps_lock_changes_letters_only() {
        let (mut app, id) = app(&["de"]);
        tap(&mut app, id, Key::Code(CAPS));
        let text = |app: &mut App, code| {
            app.with_widget::<Keyboard, _>(id, |k, _| k.text(code))
                .unwrap_or_default()
        };
        assert_eq!(text(&mut app, 30), "A");
        assert_eq!(text(&mut app, 2), "1");
    }
}
