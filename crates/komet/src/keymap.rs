// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Keys: window shortcuts and the translation of the rest for the
//! emulation core.

use pinkstar_kit::event::{KeyEvent as KitKey, Keysym};
use pinkstar_term::{Key, KeyAction, KeyEvent, Modifiers};

/// Everything the user can ask the window to do, from keys and menus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Copy,
    Paste,
    PastePrimary,
    SelectAll,
    Find,
    NewTab,
    CloseTab,
    NextTab,
    PreviousTab,
    MoveTabLeft,
    MoveTabRight,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Fullscreen,
    PageUp,
    PageDown,
    ScrollTop,
    ScrollBottom,
    OpenLink,
    CopyLink,
    Settings,
}

const ALL: [Command; 22] = [
    Command::Copy,
    Command::Paste,
    Command::PastePrimary,
    Command::SelectAll,
    Command::Find,
    Command::NewTab,
    Command::CloseTab,
    Command::NextTab,
    Command::PreviousTab,
    Command::MoveTabLeft,
    Command::MoveTabRight,
    Command::ZoomIn,
    Command::ZoomOut,
    Command::ZoomReset,
    Command::Fullscreen,
    Command::PageUp,
    Command::PageDown,
    Command::ScrollTop,
    Command::ScrollBottom,
    Command::OpenLink,
    Command::CopyLink,
    Command::Settings,
];

impl Command {
    /// Name used in menu entries and widget actions.
    pub fn id(self) -> &'static str {
        match self {
            Command::Copy => "copy",
            Command::Paste => "paste",
            Command::PastePrimary => "paste-primary",
            Command::SelectAll => "select-all",
            Command::Find => "find",
            Command::NewTab => "new-tab",
            Command::CloseTab => "close-tab",
            Command::NextTab => "next-tab",
            Command::PreviousTab => "previous-tab",
            Command::MoveTabLeft => "move-tab-left",
            Command::MoveTabRight => "move-tab-right",
            Command::ZoomIn => "zoom-in",
            Command::ZoomOut => "zoom-out",
            Command::ZoomReset => "zoom-reset",
            Command::Fullscreen => "fullscreen",
            Command::PageUp => "page-up",
            Command::PageDown => "page-down",
            Command::ScrollTop => "scroll-top",
            Command::ScrollBottom => "scroll-bottom",
            Command::OpenLink => "open-link",
            Command::CopyLink => "copy-link",
            Command::Settings => "settings",
        }
    }

    pub fn from_id(id: &str) -> Option<Command> {
        ALL.into_iter().find(|c| c.id() == id)
    }
}

const INSERT: u32 = 0xff63;
const KP_INSERT: u32 = 0xff9e;
const KP_ADD: u32 = 0xffab;
const KP_SUBTRACT: u32 = 0xffad;
const KP_0: u32 = 0xffb0;
const F11: u32 = 0xffc8;

/// The window command a key press stands for, if any. Everything else
/// belongs to the program in the terminal.
pub fn shortcut(key: &KitKey) -> Option<Command> {
    if !key.pressed || key.mods.logo {
        return None;
    }
    let m = key.mods;
    let sym = key.keysym;
    let plain_shift = m.shift && !m.ctrl && !m.alt;
    let ctrl = m.ctrl && !m.shift && !m.alt;
    let ctrl_shift = m.ctrl && m.shift && !m.alt;
    if ctrl_shift {
        if let Some(c) = sym.letter() {
            return match c {
                'c' => Some(Command::Copy),
                'v' => Some(Command::Paste),
                'a' => Some(Command::SelectAll),
                'f' => Some(Command::Find),
                't' => Some(Command::NewTab),
                'w' => Some(Command::CloseTab),
                _ => None,
            };
        }
        return match sym {
            Keysym::PAGE_UP => Some(Command::MoveTabLeft),
            Keysym::PAGE_DOWN => Some(Command::MoveTabRight),
            // Shift turns the plus key of some layouts into another
            // symbol; zooming must not depend on that.
            Keysym(0x2b | 0x3d | 0x2a) => Some(Command::ZoomIn),
            _ => None,
        };
    }
    if ctrl {
        return match sym {
            Keysym::PAGE_UP => Some(Command::PreviousTab),
            Keysym::PAGE_DOWN => Some(Command::NextTab),
            Keysym(0x2b | 0x3d | KP_ADD) => Some(Command::ZoomIn),
            Keysym(0x2d | KP_SUBTRACT) => Some(Command::ZoomOut),
            Keysym(0x30 | KP_0) => Some(Command::ZoomReset),
            _ => None,
        };
    }
    if plain_shift {
        return match sym {
            Keysym(INSERT | KP_INSERT) => Some(Command::PastePrimary),
            Keysym::PAGE_UP => Some(Command::PageUp),
            Keysym::PAGE_DOWN => Some(Command::PageDown),
            Keysym::HOME => Some(Command::ScrollTop),
            Keysym::END => Some(Command::ScrollBottom),
            _ => None,
        };
    }
    if !m.ctrl && !m.alt && !m.shift && sym == Keysym(F11) {
        return Some(Command::Fullscreen);
    }
    None
}

/// A key event of the kit as the emulation core wants it.
pub fn translate(key: &KitKey) -> Option<KeyEvent> {
    let text = key.text.clone().unwrap_or_default();
    let k = match Key::from_keysym(key.keysym.0) {
        Some(k) => k,
        // Keys without a known symbol still type their text (compose
        // results, symbols of exotic layouts).
        None => Key::Char(text.chars().next()?),
    };
    Some(KeyEvent {
        key: k,
        mods: Modifiers {
            shift: key.mods.shift,
            alt: key.mods.alt,
            ctrl: key.mods.ctrl,
            super_: key.mods.logo,
            ..Modifiers::default()
        },
        text,
        action: if key.pressed {
            KeyAction::Press
        } else {
            KeyAction::Release
        },
        shifted: None,
        base_layout: None,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use pinkstar_kit::event::Modifiers as KitMods;

    fn press(sym: u32, mods: KitMods) -> KitKey {
        KitKey::press(Keysym(sym), mods)
    }

    const CTRL_SHIFT: KitMods = KitMods {
        shift: true,
        ctrl: true,
        alt: false,
        logo: false,
    };

    #[test]
    fn ids_round_trip() {
        for c in ALL {
            assert_eq!(Command::from_id(c.id()), Some(c));
        }
        assert_eq!(Command::from_id("nope"), None);
    }

    #[test]
    fn window_shortcuts() {
        // Shift makes the keysym upper case.
        assert_eq!(shortcut(&press(0x43, CTRL_SHIFT)), Some(Command::Copy));
        assert_eq!(shortcut(&press(0x56, CTRL_SHIFT)), Some(Command::Paste));
        assert_eq!(shortcut(&press(0x54, CTRL_SHIFT)), Some(Command::NewTab));
        assert_eq!(shortcut(&press(0x57, CTRL_SHIFT)), Some(Command::CloseTab));
        assert_eq!(shortcut(&press(0x46, CTRL_SHIFT)), Some(Command::Find));
        assert_eq!(
            shortcut(&press(0xff55, KitMods::CTRL)),
            Some(Command::PreviousTab)
        );
        assert_eq!(
            shortcut(&press(0xff56, KitMods::CTRL)),
            Some(Command::NextTab)
        );
        assert_eq!(
            shortcut(&press(INSERT, KitMods::SHIFT)),
            Some(Command::PastePrimary)
        );
        assert_eq!(shortcut(&press(0x2b, KitMods::CTRL)), Some(Command::ZoomIn));
        assert_eq!(
            shortcut(&press(0x2d, KitMods::CTRL)),
            Some(Command::ZoomOut)
        );
        assert_eq!(
            shortcut(&press(0x30, KitMods::CTRL)),
            Some(Command::ZoomReset)
        );
        assert_eq!(
            shortcut(&press(F11, KitMods::NONE)),
            Some(Command::Fullscreen)
        );
        assert_eq!(
            shortcut(&press(0xff55, KitMods::SHIFT)),
            Some(Command::PageUp)
        );
    }

    #[test]
    fn program_keys_are_not_shortcuts() {
        assert_eq!(
            shortcut(&press(0x63, KitMods::CTRL)),
            None,
            "Ctrl+C interrupts"
        );
        assert_eq!(shortcut(&press(0x76, KitMods::CTRL)), None);
        assert_eq!(shortcut(&press(0xff55, KitMods::NONE)), None);
        assert_eq!(shortcut(&press(INSERT, KitMods::NONE)), None);
        let mut release = press(0x43, CTRL_SHIFT);
        release.pressed = false;
        assert_eq!(shortcut(&release), None);
    }

    #[test]
    fn keys_translate_with_text_and_modifiers() {
        let mut k = KitKey::typed('ä');
        k.keysym = Keysym(0xe4);
        let ev = translate(&k).unwrap();
        assert_eq!((ev.key, ev.text.as_str()), (Key::Char('ä'), "ä"));
        let ev = translate(&press(0x41, KitMods::SHIFT)).unwrap();
        assert_eq!(ev.key, Key::Char('a'));
        assert!(ev.mods.shift);
        let ev = translate(&press(0xff52, KitMods::ALT)).unwrap();
        assert_eq!(ev.key, Key::Up);
        assert!(ev.mods.alt && !ev.mods.ctrl);
        // An unknown symbol with text still types.
        let mut odd = KitKey::typed('→');
        odd.keysym = Keysym(0x1008_ff00);
        assert_eq!(translate(&odd).unwrap().key, Key::Char('→'));
        assert!(translate(&press(0x1008_ff00, KitMods::NONE)).is_none());
    }

    #[test]
    fn release_is_marked() {
        let mut k = press(0x61, KitMods::NONE);
        k.pressed = false;
        assert_eq!(translate(&k).unwrap().action, KeyAction::Release);
    }
}
