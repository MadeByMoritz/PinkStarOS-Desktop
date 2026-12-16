// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `[touchpad]` and `[gestures]` of `input.toml`.

use pinkstar_i18n::mark;
use serde::{Deserialize, Serialize};

/// When the touchpad works.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TouchpadUse {
    #[default]
    Always,
    /// Off as long as a mouse is connected.
    WithoutMouse,
    Never,
}

/// What pressing the touchpad down does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ClickMethod {
    /// What fits the device.
    #[default]
    Automatic,
    /// The lower right corner is the right button.
    Areas,
    /// Two fingers are the right button, three the middle one.
    Fingers,
}

/// Scrolling by moving a finger in circles along the rim.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CircleScroll {
    /// On round touchpads, such as those of the Let's Note series.
    #[default]
    Automatic,
    On,
    Off,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Touchpad {
    pub enabled: TouchpadUse,
    /// Acceleration from -1.0 (slow) to 1.0 (fast), like that of the mouse.
    pub speed: f64,
    /// Factor for the distance two fingers scroll.
    pub scroll_speed: f64,
    /// A palm on the touchpad does nothing while typing.
    pub disable_while_typing: bool,
    /// Tapping and then dragging moves things.
    pub tap_drag: bool,
    /// Lifting the finger for a moment does not let go.
    pub drag_lock: bool,
    pub click: ClickMethod,
    /// The right edge scrolls, instead of two fingers.
    pub edge_scroll: bool,
    pub circle_scroll: CircleScroll,
}

impl Default for Touchpad {
    fn default() -> Self {
        Self {
            enabled: TouchpadUse::Always,
            speed: 0.0,
            scroll_speed: 1.0,
            disable_while_typing: true,
            tap_drag: true,
            drag_lock: false,
            click: ClickMethod::Automatic,
            edge_scroll: false,
            circle_scroll: CircleScroll::Automatic,
        }
    }
}

/// Bounds of the scroll factors.
pub const SCROLL_SPEED: std::ops::RangeInclusive<f64> = 0.2..=5.0;

impl Touchpad {
    pub(crate) fn validate(&mut self, notes: &mut Vec<String>) {
        crate::sections::clamp_f64(&mut self.speed, -1.0..=1.0, 0.0, "[touchpad] speed", notes);
        crate::sections::clamp_f64(
            &mut self.scroll_speed,
            SCROLL_SPEED,
            1.0,
            "[touchpad] scroll_speed",
            notes,
        );
    }
}

pub(crate) const TOUCHPAD_DOCS: &[(&str, &str)] = &[
    (
        "enabled",
        mark("\"always\": immer an, \"without-mouse\": aus, solange eine Maus angeschlossen ist,\n\"never\": aus."),
    ),
    ("speed", mark("Zeigergeschwindigkeit von -1.0 (langsam) bis 1.0 (schnell).")),
    ("scroll_speed", mark("Faktor für das Scrollen, 0.2 bis 5.0.")),
    ("disable_while_typing", mark("Beim Tippen reagiert das Touchpad nicht.")),
    ("tap_drag", mark("Antippen und gleich ziehen verschiebt.")),
    ("drag_lock", mark("Kurzes Absetzen beim Ziehen lässt nicht los.")),
    (
        "click",
        mark("Drücken: \"areas\": rechts unten ist die rechte Taste, \"fingers\": zwei Finger sind\ndie rechte Taste, \"automatic\": was zum Gerät passt."),
    ),
    ("edge_scroll", mark("Am rechten Rand scrollen statt mit zwei Fingern.")),
    (
        "circle_scroll",
        mark("Mit einem Finger am Rand im Kreis scrollen: \"automatic\" (nur auf runden Touchpads),\n\"on\", \"off\"."),
    ),
];

/// What swipes do, written like the actions of key bindings; empty does
/// nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Gestures {
    pub three_left: String,
    pub three_right: String,
    pub three_up: String,
    pub three_down: String,
    pub four_left: String,
    pub four_right: String,
    pub four_up: String,
    pub four_down: String,
}

impl Default for Gestures {
    fn default() -> Self {
        let text = |t: &str| t.to_owned();
        Self {
            three_left: text("desktop next"),
            three_right: text("desktop previous"),
            three_up: text("emit start-menu-toggle"),
            three_down: text("minimize"),
            four_left: text("move right"),
            four_right: text("move left"),
            four_up: text("maximize"),
            four_down: text("unminimize"),
        }
    }
}

impl Gestures {
    /// The action for `fingers` moving to a side.
    pub fn action(&self, fingers: u32, direction: Side) -> Option<&str> {
        let text = match (fingers, direction) {
            (3, Side::Left) => &self.three_left,
            (3, Side::Right) => &self.three_right,
            (3, Side::Up) => &self.three_up,
            (3, Side::Down) => &self.three_down,
            (4, Side::Left) => &self.four_left,
            (4, Side::Right) => &self.four_right,
            (4, Side::Up) => &self.four_up,
            (4, Side::Down) => &self.four_down,
            _ => return None,
        };
        (!text.trim().is_empty()).then_some(text.as_str())
    }

    pub fn action_mut(&mut self, fingers: u32, direction: Side) -> Option<&mut String> {
        Some(match (fingers, direction) {
            (3, Side::Left) => &mut self.three_left,
            (3, Side::Right) => &mut self.three_right,
            (3, Side::Up) => &mut self.three_up,
            (3, Side::Down) => &mut self.three_down,
            (4, Side::Left) => &mut self.four_left,
            (4, Side::Right) => &mut self.four_right,
            (4, Side::Up) => &mut self.four_up,
            (4, Side::Down) => &mut self.four_down,
            _ => return None,
        })
    }
}

/// Where a swipe goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Up,
    Down,
}

impl Side {
    pub const ALL: [Side; 4] = [Side::Left, Side::Right, Side::Up, Side::Down];
}

pub(crate) const GESTURES_DOCS: &[(&str, &str)] = &[
    (
        "three_left",
        mark("Wischen mit drei oder vier Fingern. Aktionen wie bei den Tastenkürzeln in\ncompositor.toml, leer schaltet ab."),
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_swipe_has_its_place() {
        let mut g = Gestures::default();
        for fingers in [3, 4] {
            for side in Side::ALL {
                let name = format!("{fingers} {side:?}");
                if let Some(a) = g.action_mut(fingers, side) {
                    a.clone_from(&name);
                }
                assert_eq!(g.action(fingers, side), Some(name.as_str()));
            }
        }
        g.three_up.clear();
        assert_eq!(g.action(3, Side::Up), None);
        assert_eq!(g.action(5, Side::Up), None);
    }
}
