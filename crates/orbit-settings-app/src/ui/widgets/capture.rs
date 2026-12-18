// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! A field that records a key combination. A click or Enter starts the
//! recording; the next key with its modifiers becomes the combination,
//! Super pressed and released alone records the tap. Escape cancels,
//! Backspace asks to switch the shortcut off.
//!
//! The window inhibits compositor shortcuts only during recording.

use orbit_i18n::tr;
use orbit_kit::app::Cx;
use orbit_kit::event::{KeyEvent, Keysym, Modifiers, MouseButton};
use orbit_kit::geom::{Rect, Size};
use orbit_kit::painter::{Align, Painter};
use orbit_kit::widget::{ActionKind, PaintCx, Response, Widget, WidgetEvent};

use crate::model::keys;
use crate::model::shortcuts::Combo;

const WIDTH: f32 = 240.0;
const SUPER_L: u32 = 0xffeb;
const SUPER_R: u32 = 0xffec;

/// What a key event means for a running recording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Keep recording (a modifier went down or up).
    Wait,
    Cancel,
    Clear,
    Record(Combo),
}

/// Follows one recording from key to key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recorder {
    /// Super went down with nothing else held and nothing followed yet.
    super_alone: bool,
}

impl Recorder {
    pub fn feed(&mut self, key: &KeyEvent, layout: &str) -> Step {
        let sym = key.keysym.0;
        let m = key.mods;
        let no_mods = !(m.logo || m.ctrl || m.alt || m.shift);
        if keys::is_modifier(sym) {
            let is_super = sym == SUPER_L || sym == SUPER_R;
            if key.pressed {
                // The modifier state of a press does not include the key
                // itself yet.
                self.super_alone = is_super && no_mods;
            } else if is_super && self.super_alone {
                return Step::Record(Combo {
                    logo: false,
                    ctrl: false,
                    alt: false,
                    shift: false,
                    key: "Super".into(),
                });
            }
            return Step::Wait;
        }
        if !key.pressed {
            return Step::Wait;
        }
        self.super_alone = false;
        if no_mods && key.keysym == Keysym::ESCAPE {
            return Step::Cancel;
        }
        if no_mods && key.keysym == Keysym::BACKSPACE {
            return Step::Clear;
        }
        let sym = if m.shift {
            key.evdev
                .filter(|n| (2..=11).contains(n))
                .map(|n| u32::from(b'0') + (n - 1) % 10)
                .or_else(|| keys::unshift_digit(layout, sym))
                .unwrap_or(sym)
        } else {
            sym
        };
        match keys::name(sym) {
            Some(name) => Step::Record(Combo {
                logo: m.logo,
                ctrl: m.ctrl,
                alt: m.alt,
                shift: m.shift,
                key: name,
            }),
            None => Step::Wait,
        }
    }
}

/// The held modifiers as the start of a label, while recording.
fn held_label(m: Modifiers) -> String {
    let mut parts = Vec::new();
    for (on, name) in [
        (m.logo, "Super"),
        (m.ctrl, tr("Strg")),
        (m.alt, "Alt"),
        (m.shift, tr("Umschalt")),
    ] {
        if on {
            parts.push(name);
        }
    }
    if parts.is_empty() {
        tr("Tastenkombination drücken …").to_owned()
    } else {
        format!("{} + …", parts.join(" + "))
    }
}

#[derive(Debug, Clone)]
pub struct KeyCapture {
    physical: bool,
    text: String,
    layout: String,
    recorder: Option<Recorder>,
    held: Modifiers,
    /// What an empty field says.
    empty: &'static str,
}

impl KeyCapture {
    /// `text` is the current combination as shown; `layout` the first
    /// keyboard layout, to read shifted digits right.
    pub fn new(text: &str, layout: &str) -> Self {
        Self {
            physical: false,
            text: text.to_owned(),
            layout: layout.to_owned(),
            recorder: None,
            held: Modifiers::default(),
            empty: tr("Aus"),
        }
    }

    pub fn physical(mut self) -> Self {
        self.physical = true;
        self
    }
    pub fn placeholder(mut self, text: &'static str) -> Self {
        self.empty = text;
        self
    }

    pub fn set_text(&mut self, cx: &mut Cx<'_>, text: &str) {
        self.text = text.to_owned();
        cx.request_paint();
    }

    pub fn is_recording(&self) -> bool {
        self.recorder.is_some()
    }

    fn start(&mut self, cx: &mut Cx<'_>) {
        self.recorder = Some(Recorder::default());
        self.held = Modifiers::default();
        cx.request_focus();
        cx.request_paint();
    }

    fn stop(&mut self, cx: &mut Cx<'_>) {
        self.recorder = None;
        cx.request_paint();
    }
}

impl Widget for KeyCapture {
    fn measure(&mut self, cx: &mut Cx<'_>, _avail: Size) -> Size {
        Size::new(WIDTH, cx.theme().metrics.control_height)
    }

    fn paint(&mut self, p: &mut Painter<'_>, cx: &PaintCx) {
        let theme = p.theme().clone();
        let (pal, m, fonts) = (&theme.palette, &theme.metrics, &theme.fonts);
        let r = cx.rect;
        p.sunken(
            r,
            m.radius,
            if cx.disabled { pal.window } else { pal.field },
        );
        let area = Rect::new(r.x + 8.0, r.y, r.w - 16.0, r.h);
        let (text, color, font) = if self.recorder.is_some() {
            (held_label(self.held), pal.text, fonts.ui_bold)
        } else if self.text.is_empty() {
            (self.empty.to_owned(), pal.text_dim, fonts.ui)
        } else {
            (self.text.clone(), pal.text, fonts.ui)
        };
        p.text(area, &text, font, color, Align::Start);
        if self.recorder.is_some() {
            // Recording shows as the accent rim, like a selection.
            p.outline(r, m.radius, pal.pink);
            p.outline(r.inflate(-1.0), (m.radius - 1.0).max(0.0), pal.pink);
        }
        if cx.focus_visible {
            p.focus_ring(r, m.radius);
        }
    }

    fn event(&mut self, cx: &mut Cx<'_>, event: WidgetEvent) -> Response {
        match event {
            WidgetEvent::Press {
                button: MouseButton::Left,
                ..
            } => {
                if self.recorder.is_none() {
                    self.start(cx);
                }
                Response::Handled
            }
            WidgetEvent::Key(k) => {
                let layout = self.layout.clone();
                let Some(rec) = self.recorder.as_mut() else {
                    if k.pressed
                        && matches!(k.keysym, Keysym::RETURN | Keysym::KP_ENTER | Keysym::SPACE)
                    {
                        self.start(cx);
                        return Response::Handled;
                    }
                    return Response::Ignored;
                };
                if self.physical && k.pressed {
                    if let Some(code) = k.evdev {
                        self.text.clear();
                        self.stop(cx);
                        cx.emit(ActionKind::TextChanged(code.to_string()));
                    }
                    return Response::Handled;
                }
                let step = rec.feed(&k, &layout);
                self.held = k.mods;
                match step {
                    Step::Wait => cx.request_paint(),
                    Step::Cancel => {
                        self.stop(cx);
                        cx.emit(ActionKind::Cancelled);
                    }
                    Step::Clear => {
                        self.stop(cx);
                        cx.emit(ActionKind::TextChanged(String::new()));
                    }
                    Step::Record(combo) => {
                        self.text = combo.label();
                        self.stop(cx);
                        cx.emit(ActionKind::TextChanged(combo.to_config()));
                    }
                }
                Response::Handled
            }
            WidgetEvent::FocusOut => {
                self.stop(cx);
                Response::Ignored
            }
            WidgetEvent::FocusIn(_) => {
                cx.request_paint();
                Response::Ignored
            }
            _ => Response::Ignored,
        }
    }

    fn capturing_shortcut(&self) -> bool {
        self.is_recording()
    }
    fn focusable(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(sym: u32, mods: Modifiers, pressed: bool) -> KeyEvent {
        KeyEvent {
            evdev: None,
            keysym: Keysym(sym),
            text: None,
            mods,
            pressed,
        }
    }

    fn logo() -> Modifiers {
        Modifiers {
            logo: true,
            ..Modifiers::default()
        }
    }

    #[test]
    fn a_key_with_modifiers_is_recorded() {
        let mut r = Recorder::default();
        assert_eq!(
            r.feed(&key(SUPER_L, Modifiers::default(), true), "de"),
            Step::Wait
        );
        let Step::Record(c) = r.feed(&key(u32::from(b'E'), logo(), true), "de") else {
            panic!("no combination");
        };
        assert_eq!(c.to_config(), "Super+e");
    }

    #[test]
    fn super_alone_records_the_tap() {
        let mut r = Recorder::default();
        r.feed(&key(SUPER_L, Modifiers::default(), true), "de");
        let Step::Record(c) = r.feed(&key(SUPER_L, logo(), false), "de") else {
            panic!("no tap");
        };
        assert!(c.is_tap());
        // Super with another key in between is no tap.
        let mut r = Recorder::default();
        r.feed(&key(SUPER_L, Modifiers::default(), true), "de");
        r.feed(&key(0xffe3, logo(), true), "de");
        assert_eq!(r.feed(&key(SUPER_L, logo(), false), "de"), Step::Wait);
    }

    #[test]
    fn shifted_digits_are_read_as_their_key() {
        let mut r = Recorder::default();
        let mods = Modifiers {
            logo: true,
            shift: true,
            ..Modifiers::default()
        };
        let Step::Record(c) = r.feed(&key(u32::from(b'!'), mods, true), "de") else {
            panic!("no combination");
        };
        assert_eq!(c.to_config(), "Super+Shift+1");
    }

    #[test]
    fn escape_cancels_and_backspace_clears() {
        let mut r = Recorder::default();
        let none = Modifiers::default();
        assert_eq!(
            r.feed(&key(Keysym::ESCAPE.0, none, true), "de"),
            Step::Cancel
        );
        assert_eq!(
            r.feed(&key(Keysym::BACKSPACE.0, none, true), "de"),
            Step::Clear
        );
        assert_eq!(held_label(none), "Tastenkombination drücken …");
        assert_eq!(held_label(logo()), "Super + …");
    }
}
