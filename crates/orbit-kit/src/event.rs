// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Backend independent input events.
//!
//! A backend (Wayland, tests, the gallery) translates its input into these
//! events and feeds them to [`crate::App::handle`]. Keys carry the xkb keysym
//! and the text the keymap produced, so the kit never needs xkbcommon itself.

use crate::geom::Point;
use crate::widget::DragPayload;

/// An xkb keysym. Only the symbols the kit reacts to have names here; every
/// other key still arrives with its raw value and text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Keysym(pub u32);

impl Keysym {
    pub const BACKSPACE: Keysym = Keysym(0xff08);
    pub const TAB: Keysym = Keysym(0xff09);
    /// Shift+Tab as produced by xkb.
    pub const ISO_LEFT_TAB: Keysym = Keysym(0xfe20);
    pub const RETURN: Keysym = Keysym(0xff0d);
    pub const KP_ENTER: Keysym = Keysym(0xff8d);
    pub const ESCAPE: Keysym = Keysym(0xff1b);
    pub const DELETE: Keysym = Keysym(0xffff);
    pub const HOME: Keysym = Keysym(0xff50);
    pub const LEFT: Keysym = Keysym(0xff51);
    pub const UP: Keysym = Keysym(0xff52);
    pub const RIGHT: Keysym = Keysym(0xff53);
    pub const DOWN: Keysym = Keysym(0xff54);
    pub const PAGE_UP: Keysym = Keysym(0xff55);
    pub const PAGE_DOWN: Keysym = Keysym(0xff56);
    pub const END: Keysym = Keysym(0xff57);
    pub const MENU: Keysym = Keysym(0xff67);
    pub const F10: Keysym = Keysym(0xffc7);
    pub const SPACE: Keysym = Keysym(0x0020);
    pub const ALT_L: Keysym = Keysym(0xffe9);
    pub const ALT_R: Keysym = Keysym(0xffea);
    pub const A: Keysym = Keysym(0x0061);
    pub const C: Keysym = Keysym(0x0063);
    pub const V: Keysym = Keysym(0x0076);
    pub const X: Keysym = Keysym(0x0078);
    pub const Y: Keysym = Keysym(0x0079);
    pub const Z: Keysym = Keysym(0x007a);

    pub fn is_enter(self) -> bool {
        self == Self::RETURN || self == Self::KP_ENTER
    }

    /// Lowercase letter of a Latin keysym, for shortcuts and mnemonics.
    /// Latin-1 keysyms equal their code points, so umlauts like `ü` work
    /// as mnemonics too.
    pub fn letter(self) -> Option<char> {
        match self.0 {
            0x41..=0x5a => char::from_u32(self.0 + 0x20),
            0x61..=0x7a | 0x30..=0x39 => char::from_u32(self.0),
            0xc0..=0xde if self.0 != 0xd7 => char::from_u32(self.0 + 0x20),
            0xdf..=0xff if self.0 != 0xf7 => char::from_u32(self.0),
            _ => None,
        }
    }
}

/// Modifier state at the time of an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub logo: bool,
}

impl Modifiers {
    pub const NONE: Modifiers = Modifiers {
        shift: false,
        ctrl: false,
        alt: false,
        logo: false,
    };
    pub const SHIFT: Modifiers = Modifiers {
        shift: true,
        ..Self::NONE
    };
    pub const CTRL: Modifiers = Modifiers {
        ctrl: true,
        ..Self::NONE
    };
    pub const ALT: Modifiers = Modifiers {
        alt: true,
        ..Self::NONE
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
}

/// Scroll amount. Wheels report discrete steps, touchpads report pixels that
/// are applied directly so the content follows the fingers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScrollDelta {
    Lines { x: f32, y: f32 },
    Pixels { x: f32, y: f32 },
}

/// A key press or release.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyEvent {
    pub evdev: Option<u32>,
    pub keysym: Keysym,
    /// Text produced by the keymap for this press, if any.
    pub text: Option<String>,
    pub mods: Modifiers,
    pub pressed: bool,
}

impl KeyEvent {
    /// A key press without text (navigation keys).
    pub fn press(keysym: Keysym, mods: Modifiers) -> Self {
        Self {
            evdev: None,
            keysym,
            text: None,
            mods,
            pressed: true,
        }
    }

    /// A key press that types `ch`.
    pub fn typed(ch: char) -> Self {
        Self {
            evdev: None,
            keysym: Keysym(u32::from(ch)),
            text: Some(ch.to_string()),
            mods: Modifiers::NONE,
            pressed: true,
        }
    }
}

/// Input method (preedit) events, modelled after text-input-v3.
#[derive(Debug, Clone, PartialEq)]
pub enum ImeEvent {
    /// Composition text with the cursor as a byte offset inside it.
    Preedit {
        text: String,
        cursor: usize,
    },
    Commit(String),
}

/// Everything a backend can tell the kit.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    PointerMove(Point),
    PointerLeave,
    PointerButton {
        pos: Point,
        button: MouseButton,
        pressed: bool,
    },
    Scroll {
        pos: Point,
        delta: ScrollDelta,
    },
    Key(KeyEvent),
    Modifiers(Modifiers),
    Ime(ImeEvent),
    /// The window gained or lost keyboard focus.
    WindowFocus(bool),
    /// New fractional scale factor of the window.
    Scale(f32),
    /// New logical window size.
    Resize {
        w: f32,
        h: f32,
    },
    /// A drag run by the compositor entered the window; `payload` carries
    /// the type and, for drags of this window, the data.
    DragEnter {
        pos: Point,
        payload: DragPayload,
    },
    DragMove(Point),
    DragLeave,
    /// The compositor drag was dropped on the window.
    Drop {
        pos: Point,
        payload: DragPayload,
    },
    /// The compositor drag this window started is over.
    DragEnd,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_are_lowercased() {
        assert_eq!(Keysym(0x44).letter(), Some('d'));
        assert_eq!(Keysym::A.letter(), Some('a'));
        assert_eq!(Keysym(0x35).letter(), Some('5'));
        assert_eq!(Keysym::RETURN.letter(), None);
        assert_eq!(Keysym(0xdc).letter(), Some('ü'));
        assert_eq!(Keysym(0xfc).letter(), Some('ü'));
        assert_eq!(Keysym(0xdf).letter(), Some('ß'));
        assert_eq!(Keysym(0xd7).letter(), None);
    }

    #[test]
    fn typed_key_carries_text() {
        let k = KeyEvent::typed('ä');
        assert_eq!(k.text.as_deref(), Some("ä"));
        assert!(k.pressed);
    }
}
