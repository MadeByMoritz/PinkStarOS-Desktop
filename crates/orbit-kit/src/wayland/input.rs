// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Translation of seat input into kit events.

use smithay_client_toolkit::reexports::client::protocol::wl_pointer::AxisSource;
use smithay_client_toolkit::seat::keyboard::{Keysym as XkbKeysym, Modifiers as XkbModifiers};
use smithay_client_toolkit::seat::pointer::{AxisScroll, CursorIcon};

use crate::event::{Keysym, Modifiers, MouseButton, ScrollDelta};
use crate::widget::CursorShape;

/// Linux input event codes of the mouse buttons.
const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const BTN_MIDDLE: u32 = 0x112;
/// One wheel step in high-resolution units.
const VALUE120_STEP: f32 = 120.0;
/// Pixels per step for wheels that only report a distance; libinput uses
/// 15 degrees per notch, which compositors pass on as 10 pixels or so.
const PIXELS_PER_STEP: f32 = 10.0;

pub(super) fn keysym(k: XkbKeysym) -> Keysym {
    Keysym(k.raw())
}

pub(super) fn modifiers(m: XkbModifiers) -> Modifiers {
    Modifiers {
        shift: m.shift,
        ctrl: m.ctrl,
        alt: m.alt,
        logo: m.logo,
    }
}

pub(super) fn button(code: u32) -> Option<MouseButton> {
    match code {
        BTN_LEFT => Some(MouseButton::Left),
        BTN_RIGHT => Some(MouseButton::Right),
        BTN_MIDDLE => Some(MouseButton::Middle),
        _ => None,
    }
}

/// Text a key press types. Control characters (Enter, Backspace, Ctrl+A
/// as `\u{1}`) are keys, not text; the kit reacts to their keysyms.
pub(super) fn key_text(utf8: Option<String>) -> Option<String> {
    let text: String = utf8?.chars().filter(|c| !c.is_control()).collect();
    (!text.is_empty()).then_some(text)
}

/// Scroll amount of one pointer frame. Wheels scroll in lines, touchpads
/// and other continuous sources in pixels.
pub(super) fn scroll(
    h: &AxisScroll,
    v: &AxisScroll,
    source: Option<AxisSource>,
) -> Option<ScrollDelta> {
    let stepped = |a: &AxisScroll| a.value120 != 0 || a.discrete != 0;
    let wheel = match source {
        Some(AxisSource::Wheel | AxisSource::WheelTilt) => true,
        Some(_) => false,
        None => stepped(h) || stepped(v),
    };
    let delta = if wheel {
        ScrollDelta::Lines {
            x: steps(h),
            y: steps(v),
        }
    } else {
        ScrollDelta::Pixels {
            x: h.absolute as f32,
            y: v.absolute as f32,
        }
    };
    let zero = match delta {
        ScrollDelta::Lines { x, y } | ScrollDelta::Pixels { x, y } => x == 0.0 && y == 0.0,
    };
    (!zero).then_some(delta)
}

fn steps(a: &AxisScroll) -> f32 {
    if a.value120 != 0 {
        a.value120 as f32 / VALUE120_STEP
    } else if a.discrete != 0 {
        a.discrete as f32
    } else {
        a.absolute as f32 / PIXELS_PER_STEP
    }
}

pub(super) fn cursor_icon(shape: CursorShape) -> CursorIcon {
    match shape {
        CursorShape::Default => CursorIcon::Default,
        CursorShape::Pointer => CursorIcon::Pointer,
        CursorShape::Text => CursorIcon::Text,
        CursorShape::ResizeHorizontal => CursorIcon::EwResize,
        CursorShape::ResizeVertical => CursorIcon::NsResize,
        CursorShape::Grabbing => CursorIcon::Grabbing,
        CursorShape::NotAllowed => CursorIcon::NotAllowed,
    }
}

/// One enter or leave of a pointer frame and the window of its surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Crossing<W> {
    Enter(W),
    Leave(W),
    Other,
}

/// For each event of a pointer frame, whether a leave only moves the
/// pointer to another surface of the same window (a popup and its parent).
/// The kit must not see such a leave, or the hovered menu entry would
/// flicker and open submenus would close.
pub(super) fn transfers<W: PartialEq + Copy>(events: &[Crossing<W>]) -> Vec<bool> {
    events
        .iter()
        .enumerate()
        .map(|(i, e)| match e {
            Crossing::Leave(w) => events[i + 1..].contains(&Crossing::Enter(*w)),
            _ => false,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn axis(absolute: f64, discrete: i32, value120: i32) -> AxisScroll {
        AxisScroll {
            absolute,
            discrete,
            value120,
            relative_direction: None,
            stop: false,
        }
    }

    #[test]
    fn wheel_scrolls_lines_touchpad_pixels() {
        let none = AxisScroll::default();
        assert_eq!(
            scroll(&none, &axis(15.0, 1, 120), Some(AxisSource::Wheel)),
            Some(ScrollDelta::Lines { x: 0.0, y: 1.0 })
        );
        // High-resolution wheels report fractions of a step.
        assert_eq!(
            scroll(&none, &axis(-5.0, 0, -60), Some(AxisSource::Wheel)),
            Some(ScrollDelta::Lines { x: 0.0, y: -0.5 })
        );
        assert_eq!(
            scroll(
                &axis(3.5, 0, 0),
                &axis(-7.0, 0, 0),
                Some(AxisSource::Finger)
            ),
            Some(ScrollDelta::Pixels { x: 3.5, y: -7.0 })
        );
        // Without a source, discrete steps still mean a wheel.
        assert_eq!(
            scroll(&none, &axis(10.0, 1, 0), None),
            Some(ScrollDelta::Lines { x: 0.0, y: 1.0 })
        );
        assert_eq!(
            scroll(&none, &axis(20.0, 0, 0), Some(AxisSource::Wheel)),
            Some(ScrollDelta::Lines { x: 0.0, y: 2.0 })
        );
    }

    #[test]
    fn stop_events_do_not_scroll() {
        let none = AxisScroll::default();
        assert_eq!(scroll(&none, &none, Some(AxisSource::Finger)), None);
    }

    #[test]
    fn buttons_and_cursors_map() {
        assert_eq!(button(0x110), Some(MouseButton::Left));
        assert_eq!(button(0x111), Some(MouseButton::Right));
        assert_eq!(button(0x112), Some(MouseButton::Middle));
        assert_eq!(button(0x113), None);
        assert_eq!(
            cursor_icon(CursorShape::ResizeHorizontal),
            CursorIcon::EwResize
        );
        assert_eq!(
            cursor_icon(CursorShape::ResizeVertical),
            CursorIcon::NsResize
        );
    }

    #[test]
    fn control_characters_are_not_text() {
        assert_eq!(key_text(Some("a".into())).as_deref(), Some("a"));
        assert_eq!(key_text(Some("\r".into())), None);
        assert_eq!(key_text(Some("\u{1}".into())), None);
        assert_eq!(key_text(Some("\u{7f}".into())), None);
        assert_eq!(key_text(Some("ü".into())).as_deref(), Some("ü"));
        assert_eq!(key_text(None), None);
    }

    #[test]
    fn modifiers_map() {
        let m = XkbModifiers {
            ctrl: true,
            shift: true,
            ..XkbModifiers::default()
        };
        assert_eq!(
            modifiers(m),
            Modifiers {
                ctrl: true,
                shift: true,
                ..Modifiers::NONE
            }
        );
        assert_eq!(keysym(XkbKeysym::Return), Keysym::RETURN);
    }

    #[test]
    fn leave_into_own_popup_is_a_transfer() {
        use Crossing::*;
        assert_eq!(
            transfers(&[Leave(1), Enter(1), Other]),
            vec![true, false, false]
        );
        assert_eq!(transfers(&[Leave(1), Enter(2)]), vec![false, false]);
        assert_eq!(transfers(&[Enter(1), Leave(1)]), vec![false, false]);
    }
}
