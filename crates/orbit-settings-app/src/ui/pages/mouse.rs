// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Mouse, touchpad and the stick between the keys, the size of the pointer,
//! and what swipes with three fingers do.

use orbit_i18n::{mark, tr};
use orbit_kit::widgets::{ComboBox, Label, LabelStyle, Slider, Switch};
use orbit_kit::{Action, ActionKind, App, WidgetId};
use orbit_settings::{
    CircleScroll, ClickMethod, Corner, InputSettings, Side, TouchpadScroll, TouchpadUse,
};

use super::{min_width, Ctx, Page};
use crate::model::shortcuts::action_label;
use crate::ui::form::Builder;
use crate::ui::widgets::testarea::{TestArea, Texts};

/// Pointer sizes offered, in logical pixels; Xcursor themes ship these.
pub const CURSOR_SIZES: [(u32, &str); 4] = [
    (24, mark("Normal")),
    (32, mark("Groß")),
    (48, mark("Sehr groß")),
    (64, mark("Riesig")),
];

/// The ways two fingers scroll, under their names.
const SCROLLING: [(TouchpadScroll, &str); 2] = [
    (TouchpadScroll::PinkStarOS, mark("PinkStarOS Style")),
    (TouchpadScroll::Classic, mark("Klassisch")),
];

const USES: [(TouchpadUse, &str); 3] = [
    (TouchpadUse::Always, mark("Immer an")),
    (
        TouchpadUse::WithoutMouse,
        mark("Aus, solange eine Maus angeschlossen ist"),
    ),
    (TouchpadUse::Never, mark("Aus")),
];

const CLICKS: [(ClickMethod, &str); 3] = [
    (ClickMethod::Automatic, mark("Automatisch")),
    (ClickMethod::Areas, mark("Rechte Taste rechts unten")),
    (ClickMethod::Fingers, mark("Rechte Taste mit zwei Fingern")),
];

const CIRCLES: [(CircleScroll, &str); 3] = [
    (CircleScroll::Automatic, mark("Auf runden Touchpads")),
    (CircleScroll::On, mark("Immer")),
    (CircleScroll::Off, mark("Aus")),
];

/// Two clicks belong together within this time.
const DOUBLE_CLICKS: [(u32, &str); 5] = [
    (200, mark("Sehr schnell")),
    (300, mark("Schnell")),
    (400, mark("Normal")),
    (650, mark("Langsam")),
    (1000, mark("Sehr langsam")),
];

/// What a swipe can do; others are possible in `input.toml`.
const SWIPES: [&str; 16] = [
    "",
    "desktop next",
    "desktop previous",
    "emit start-menu-toggle",
    "toggle-tiling",
    "maximize",
    "minimize",
    "unminimize",
    "fullscreen",
    "close",
    "move left",
    "move right",
    "screenshot",
    "screenshot-area",
    "emit cast-menu",
    "lock",
];

/// Rows of the gestures section: key, fingers, side.
const GESTURES: [(&str, u32, Side); 4] = [
    ("gesture.3l", 3, Side::Left),
    ("gesture.3r", 3, Side::Right),
    ("gesture.3u", 3, Side::Up),
    ("gesture.3d", 3, Side::Down),
];

/// Rows of the corners section.
const CORNERS: [(&str, Corner); 4] = [
    ("corner.tl", Corner::TopLeft),
    ("corner.tr", Corner::TopRight),
    ("corner.bl", Corner::BottomLeft),
    ("corner.br", Corner::BottomRight),
];

/// Index of the offered size closest to `size`.
pub fn cursor_index(size: u32) -> usize {
    nearest(&CURSOR_SIZES, size)
}

fn nearest(list: &[(u32, &str)], value: u32) -> usize {
    list.iter()
        .enumerate()
        .min_by_key(|(_, (v, _))| v.abs_diff(value))
        .map_or(0, |(i, _)| i)
}

/// Steps of the speed slider; libinput takes -1 to 1.
const SPEED_STEP: f64 = 0.1;
/// Scroll factors are set on a scale where each step doubles or halves.
const FACTOR: f64 = 2.0;

/// What a control changes.
enum Control {
    Switch(fn(&mut InputSettings) -> &mut bool),
    Speed(fn(&mut InputSettings) -> &mut f64),
    Factor(fn(&mut InputSettings) -> &mut f64),
    Choice(fn(&mut InputSettings, usize)),
    Swipe {
        fingers: u32,
        side: Side,
        /// An action from the file that is not among ours.
        own: Option<String>,
    },
    Corner {
        corner: Corner,
        own: Option<String>,
    },
}

#[derive(Default)]
pub struct Mouse {
    controls: Vec<(WidgetId, Control)>,
    cursor: Option<WidgetId>,
}

/// Where to put a control and what it belongs to.
struct Form<'a, 'b> {
    b: &'a mut Builder<'b>,
    section: WidgetId,
    settings: InputSettings,
    controls: &'a mut Vec<(WidgetId, Control)>,
}

impl Form<'_, '_> {
    fn switch(&mut self, key: &'static str, hint: &str, of: fn(&mut InputSettings) -> &mut bool) {
        let row = self.b.row(self.section, key);
        let on = *of(&mut self.settings);
        let id = self.b.add(row, Switch::new("").on(on));
        if !hint.is_empty() {
            self.b.hint(row, hint);
        }
        self.controls.push((id, Control::Switch(of)));
    }

    fn slider(&mut self, key: &'static str, range: f64, value: f64) -> WidgetId {
        let row = self.b.row(self.section, key);
        let line = self.b.line(row);
        self.b
            .add(line, Label::new(tr("Langsam")).style(LabelStyle::Dim));
        let id = self
            .b
            .add(line, Slider::new(-range, range, value).step(SPEED_STEP));
        min_width(self.b.app, id, 240.0);
        self.b
            .add(line, Label::new(tr("Schnell")).style(LabelStyle::Dim));
        id
    }

    fn speed(&mut self, key: &'static str, of: fn(&mut InputSettings) -> &mut f64) {
        let value = *of(&mut self.settings);
        let id = self.slider(key, 1.0, value);
        self.controls.push((id, Control::Speed(of)));
    }

    fn factor(&mut self, key: &'static str, of: fn(&mut InputSettings) -> &mut f64) {
        let value = of(&mut self.settings).log(FACTOR);
        let id = self.slider(key, 2.0, value);
        self.controls.push((id, Control::Factor(of)));
    }

    fn choice(
        &mut self,
        key: &'static str,
        names: &[&'static str],
        current: usize,
        hint: &str,
        set: fn(&mut InputSettings, usize),
    ) {
        let row = self.b.row(self.section, key);
        let names: Vec<&str> = names.iter().map(|n| tr(n)).collect();
        let id = self
            .b
            .add(row, ComboBox::new(&names).selected(current).width(320.0));
        if !hint.is_empty() {
            self.b.hint(row, hint);
        }
        self.controls.push((id, Control::Choice(set)));
    }
}

fn names<T, const N: usize>(list: &[(T, &'static str); N]) -> Vec<&'static str> {
    list.iter().map(|(_, n)| *n).collect()
}

fn place<T: PartialEq, const N: usize>(list: &[(T, &str); N], value: &T) -> usize {
    list.iter().position(|(v, _)| v == value).unwrap_or(0)
}

fn swipe_label(action: &str) -> String {
    if action.is_empty() {
        tr("Nichts").to_owned()
    } else {
        action_label(action)
    }
}

impl Mouse {
    fn build_mouse(&mut self, b: &mut Builder<'_>, page: WidgetId, settings: &InputSettings) {
        let p = settings.pointer.clone();
        let section = b.section(page, tr("Maus"));
        let mut f = Form {
            b,
            section,
            settings: settings.clone(),
            controls: &mut self.controls,
        };
        f.speed("mouse.speed", |s| &mut s.pointer.speed);
        f.switch(
            "mouse.acceleration",
            tr("Schnelle Bewegungen gehen weiter. Ausgeschaltet folgt der Zeiger der Hand eins zu eins."),
            |s| &mut s.pointer.acceleration,
        );
        f.factor("mouse.wheel", |s| &mut s.pointer.wheel_speed);
        f.switch(
            "mouse.natural",
            tr("Dreht die Richtung des Mausrads um."),
            |s| &mut s.pointer.natural_scroll,
        );
        f.switch(
            "mouse.left_handed",
            tr("Vertauscht die linke und die rechte Taste, auch am Touchpad."),
            |s| &mut s.pointer.left_handed,
        );
        f.switch(
            "mouse.middle",
            tr("Beide Tasten zusammen gelten als mittlere Taste."),
            |s| &mut s.pointer.middle_emulation,
        );
        f.choice(
            "mouse.double_click",
            &names(&DOUBLE_CLICKS),
            nearest(&DOUBLE_CLICKS, p.double_click_ms),
            tr("So schnell müssen zwei Klicks aufeinander folgen. Laufende Programme übernehmen es beim nächsten Start."),
            |s, i| {
                if let Some((ms, _)) = DOUBLE_CLICKS.get(i) {
                    s.pointer.double_click_ms = *ms;
                }
            },
        );
    }

    fn build_touchpad(&mut self, b: &mut Builder<'_>, page: WidgetId, settings: &InputSettings) {
        let (p, t) = (settings.pointer.clone(), settings.touchpad.clone());
        let section = b.section(page, tr("Touchpad"));
        let mut f = Form {
            b,
            section,
            settings: settings.clone(),
            controls: &mut self.controls,
        };
        f.choice(
            "touchpad.enabled",
            &names(&USES),
            place(&USES, &t.enabled),
            "",
            |s, i| {
                if let Some((v, _)) = USES.get(i) {
                    s.touchpad.enabled = *v;
                }
            },
        );
        f.speed("touchpad.speed", |s| &mut s.touchpad.speed);
        f.switch(
            "mouse.tap",
            tr("Ein kurzes Tippen auf das Touchpad klickt, mit zwei Fingern wie die rechte Taste."),
            |s| &mut s.pointer.tap_to_click,
        );
        f.switch(
            "touchpad.tap_drag",
            tr("Antippen, gleich wieder auflegen und ziehen."),
            |s| &mut s.touchpad.tap_drag,
        );
        f.switch(
            "touchpad.drag_lock",
            tr("Beim Ziehen darf der Finger kurz abheben, um weiter auszuholen."),
            |s| &mut s.touchpad.drag_lock,
        );
        f.choice(
            "touchpad.click",
            &names(&CLICKS),
            place(&CLICKS, &t.click),
            tr("Gilt, wenn das Touchpad gedrückt wird, bis es klickt."),
            |s, i| {
                if let Some((v, _)) = CLICKS.get(i) {
                    s.touchpad.click = *v;
                }
            },
        );
        f.switch(
            "touchpad.typing",
            tr("Der Handballen bewegt dann nicht den Zeiger."),
            |s| &mut s.touchpad.disable_while_typing,
        );

        let section = f.b.section(page, tr("Scrollen am Touchpad"));
        f.section = section;
        f.choice(
            "mouse.touchpad_scroll",
            &names(&SCROLLING),
            place(&SCROLLING, &p.touchpad_scroll),
            tr("PinkStarOS Style: Finger nach oben geht auf der Seite nach unten, wie unter Windows 11 und am Handy. Klassisch: genau andersherum."),
            |s, i| {
                if let Some((v, _)) = SCROLLING.get(i) {
                    s.pointer.touchpad_scroll = *v;
                }
            },
        );
        f.factor("touchpad.scroll_speed", |s| &mut s.touchpad.scroll_speed);
        f.switch(
            "touchpad.edge",
            tr("Ein Finger am rechten Rand scrollt, statt zwei Finger irgendwo."),
            |s| &mut s.touchpad.edge_scroll,
        );
        f.choice(
            "touchpad.circle",
            &names(&CIRCLES),
            place(&CIRCLES, &t.circle_scroll),
            tr("Ein Finger fährt außen am Rand im Kreis, im Uhrzeigersinn nach unten. Gedacht für runde Touchpads wie bei Panasonic Let's Note, geht aber auf jedem."),
            |s, i| {
                if let Some((v, _)) = CIRCLES.get(i) {
                    s.touchpad.circle_scroll = *v;
                }
            },
        );
    }

    fn build_gestures(&mut self, b: &mut Builder<'_>, page: WidgetId, settings: &InputSettings) {
        let section = b.section(page, tr("Wischen mit mehreren Fingern"));
        for (key, fingers, side) in GESTURES {
            let current = settings.gestures.action(fingers, side).unwrap_or("");
            let (id, own) = action_choice(b, section, key, current);
            let control = Control::Swipe { fingers, side, own };
            self.controls.push((id, control));
        }
    }

    fn build_corners(&mut self, b: &mut Builder<'_>, page: WidgetId, settings: &InputSettings) {
        let section = b.section(page, tr("Aktive Ecken"));
        for (key, corner) in CORNERS {
            let current = settings.corners.action(corner).unwrap_or("");
            let (id, own) = action_choice(b, section, key, current);
            self.controls.push((id, Control::Corner { corner, own }));
        }
        b.hint(
            section,
            tr("Geschieht, wenn der Zeiger in die Ecke stößt. Nicht bei Vollbild und nicht, wo ein weiterer Bildschirm anschließt."),
        );
    }
}

/// A row that offers the actions, with `current` chosen. One from the file
/// that is not among ours is offered too and returned.
fn action_choice(
    b: &mut Builder<'_>,
    section: WidgetId,
    key: &'static str,
    current: &str,
) -> (WidgetId, Option<String>) {
    let mut labels: Vec<String> = SWIPES.iter().map(|a| swipe_label(a)).collect();
    let index = SWIPES.iter().position(|a| *a == current);
    let own = index.is_none().then(|| current.to_owned());
    if let Some(own) = &own {
        labels.push(swipe_label(own));
    }
    let row = b.row(section, key);
    let combo = ComboBox::new(&labels)
        .selected(index.unwrap_or(SWIPES.len()))
        .width(320.0);
    (b.add(row, combo), own)
}

impl Page for Mouse {
    fn build(&mut self, b: &mut Builder<'_>, page: WidgetId, cx: &mut Ctx<'_>) {
        let settings = cx.load::<InputSettings>();
        self.controls.clear();
        self.build_mouse(b, page, &settings);
        self.build_touchpad(b, page, &settings);
        self.build_gestures(b, page, &settings);
        self.build_corners(b, page, &settings);

        let s = b.section(page, tr("Ausprobieren"));
        let row = b.row(s, "mouse.test");
        b.add(
            row,
            TestArea::new(Texts(
                [
                    tr("Hier klicken, doppelklicken und scrollen"),
                    tr("Linksklick"),
                    tr("Doppelklick"),
                    tr("Mittelklick"),
                    tr("Rechtsklick"),
                    tr("Nach oben gescrollt"),
                    tr("Nach unten gescrollt"),
                ]
                .map(str::to_owned),
            )),
        );

        let s = b.section(page, tr("Mauszeiger"));
        let row = b.row(s, "mouse.cursor_size");
        let sizes: Vec<String> = CURSOR_SIZES
            .iter()
            .map(|(px, name)| orbit_i18n::tr!("{name} ({n} px)", name = tr(name), n = px))
            .collect();
        let current = cursor_index(cx.backend.cursor_size());
        self.cursor = Some(b.add(row, ComboBox::new(&sizes).selected(current).width(200.0)));
        b.hint(
            row,
            tr("Gilt sofort für den Desktop; laufende Programme übernehmen die Größe beim nächsten Start."),
        );
    }

    fn action(&mut self, _app: &mut App, cx: &mut Ctx<'_>, a: &Action) -> bool {
        if Some(a.source) == self.cursor {
            if let ActionKind::Selected(Some(i)) = a.kind {
                if let Some(&(size, _)) = CURSOR_SIZES.get(i) {
                    let result = cx.backend.set_cursor_size(size);
                    cx.fail(result);
                }
            }
            return true;
        }
        let Some((_, control)) = self.controls.iter().find(|(id, _)| *id == a.source) else {
            return false;
        };
        match (control, &a.kind) {
            (Control::Switch(of), ActionKind::Toggled(on)) => {
                cx.save::<InputSettings>(|s| *of(s) = *on);
            }
            (Control::Speed(of), ActionKind::ValueChanged(v)) => {
                let v = (v / SPEED_STEP).round() * SPEED_STEP;
                cx.save::<InputSettings>(|s| *of(s) = v);
            }
            (Control::Factor(of), ActionKind::ValueChanged(v)) => {
                // Two digits are plenty and read well in the file.
                let v = (FACTOR.powf(*v) * 100.0).round() / 100.0;
                cx.save::<InputSettings>(|s| *of(s) = v);
            }
            (Control::Choice(set), ActionKind::Selected(Some(i))) => {
                cx.save::<InputSettings>(|s| set(s, *i));
            }
            (Control::Swipe { fingers, side, own }, ActionKind::Selected(Some(i))) => {
                let action = SWIPES.get(*i).copied().or(own.as_deref()).unwrap_or("");
                cx.save::<InputSettings>(|s| {
                    if let Some(place) = s.gestures.action_mut(*fingers, *side) {
                        action.clone_into(place);
                    }
                });
            }
            (Control::Corner { corner, own }, ActionKind::Selected(Some(i))) => {
                let action = SWIPES.get(*i).copied().or(own.as_deref()).unwrap_or("");
                cx.save::<InputSettings>(|s| action.clone_into(s.corners.action_mut(*corner)));
            }
            _ => return false,
        }
        true
    }

    fn refresh(&mut self, _app: &mut App, _cx: &mut Ctx<'_>) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_sizes_snap_to_the_nearest_choice() {
        assert_eq!(cursor_index(24), 0);
        assert_eq!(cursor_index(30), 1);
        assert_eq!(cursor_index(40), 1);
        assert_eq!(cursor_index(200), 3);
        assert_eq!(cursor_index(0), 0);
    }

    #[test]
    fn every_swipe_on_offer_is_an_action_with_a_name() {
        for action in SWIPES.iter().filter(|a| !a.is_empty()) {
            assert!(action.parse::<orbit_ipc::Action>().is_ok(), "{action}");
            assert_ne!(action_label(action), *action);
        }
        let used = orbit_settings::Gestures::default();
        for (_, fingers, side) in GESTURES {
            let action = used.action(fingers, side).unwrap_or("");
            assert!(SWIPES.contains(&action), "{action}");
        }
    }
}
