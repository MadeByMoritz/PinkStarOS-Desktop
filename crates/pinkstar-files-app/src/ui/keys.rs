// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Keyboard shortcuts of the main window. They map to the same commands
//! as the menus, so a key and a menu entry always do the same.

use pinkstar_kit::event::{KeyEvent, Keysym};

const F1: Keysym = Keysym(0xffbe);
const F2: Keysym = Keysym(0xffbf);
const F6: Keysym = Keysym(0xffc3);
const F5: Keysym = Keysym(0xffc2);
const PLUS: Keysym = Keysym(0x2b);
const EQUAL: Keysym = Keysym(0x3d);
const MINUS: Keysym = Keysym(0x2d);
const KP_ADD: Keysym = Keysym(0xffab);
const KP_SUBTRACT: Keysym = Keysym(0xffad);

/// The command of a key press, if it is a shortcut.
pub fn command(k: &KeyEvent) -> Option<&'static str> {
    if !k.pressed {
        return None;
    }
    let m = k.mods;
    let key = k.keysym;
    let plain = !m.ctrl && !m.alt && !m.shift && !m.logo;
    if m.logo {
        return None;
    }
    if m.alt && !m.ctrl {
        return match key {
            Keysym::LEFT => Some("back"),
            Keysym::RIGHT => Some("forward"),
            Keysym::UP => Some("up"),
            Keysym::HOME => Some("home"),
            k if k.is_enter() => Some("properties"),
            _ => None,
        };
    }
    if plain {
        return match key {
            Keysym::DELETE => Some("trash"),
            Keysym::BACKSPACE => Some("up"),
            Keysym::ESCAPE => Some("escape"),
            F1 => Some("shortcuts"),
            F2 => Some("rename"),
            F5 => Some("reload"),
            F6 => Some("next-pane"),
            _ => None,
        };
    }
    if m.shift && !m.ctrl {
        return match key {
            Keysym::DELETE => Some("delete"),
            F6 => Some("prev-pane"),
            _ => None,
        };
    }
    // Control, with or without Shift.
    match (key, m.shift) {
        (Keysym::TAB, false) | (Keysym::PAGE_DOWN, false) => return Some("next-tab"),
        (Keysym::ISO_LEFT_TAB, true) | (Keysym::TAB, true) | (Keysym::PAGE_UP, false) => {
            return Some("prev-tab")
        }
        (PLUS | EQUAL | KP_ADD, _) => return Some("zoom-in"),
        (MINUS | KP_SUBTRACT, false) => return Some("zoom-out"),
        _ => {}
    }
    let c = key.letter()?;
    Some(match (c, m.shift) {
        ('c', false) => "copy",
        ('x', false) => "cut",
        ('v', false) => "paste",
        ('a', false) => "select-all",
        ('i', true) => "invert-selection",
        ('r', false) => "reload",
        ('l', false) => "location",
        ('t', false) => "new-tab",
        ('w', false) => "close-tab",
        ('h', false) => "hidden",
        ('1', false) => "details",
        ('2', false) => "icons",
        ('0', false) => "zoom-reset",
        ('n', true) => "new-folder",
        ('n', false) => "new-window",
        ('z', false) => "undo",
        ('z', true) | ('y', false) => "redo",
        ('f', false) => "search",
        ('d', false) => "bookmark-add",
        ('q', false) => "quit",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinkstar_kit::event::Modifiers;

    fn key(keysym: Keysym, mods: Modifiers) -> KeyEvent {
        KeyEvent::press(keysym, mods)
    }

    const CTRL_SHIFT: Modifiers = Modifiers {
        shift: true,
        ctrl: true,
        alt: false,
        logo: false,
    };

    #[test]
    fn maps_the_usual_keys() {
        assert_eq!(command(&key(Keysym::C, Modifiers::CTRL)), Some("copy"));
        assert_eq!(
            command(&key(Keysym::DELETE, Modifiers::NONE)),
            Some("trash")
        );
        assert_eq!(
            command(&key(Keysym::DELETE, Modifiers::SHIFT)),
            Some("delete")
        );
        assert_eq!(command(&key(F2, Modifiers::NONE)), Some("rename"));
        assert_eq!(command(&key(Keysym::LEFT, Modifiers::ALT)), Some("back"));
        assert_eq!(
            command(&key(Keysym::RETURN, Modifiers::ALT)),
            Some("properties")
        );
        assert_eq!(
            command(&key(Keysym::BACKSPACE, Modifiers::NONE)),
            Some("up")
        );
        assert_eq!(command(&key(F6, Modifiers::NONE)), Some("next-pane"));
        assert_eq!(command(&key(F6, Modifiers::SHIFT)), Some("prev-pane"));
        assert_eq!(command(&key(Keysym(0x66), Modifiers::CTRL)), Some("search"));
    }

    #[test]
    fn shift_changes_the_meaning() {
        // xkb reports the shifted keysym: Ctrl+Shift+N arrives as `N`.
        assert_eq!(command(&key(Keysym(0x4e), CTRL_SHIFT)), Some("new-folder"));
        assert_eq!(
            command(&key(Keysym(0x6e), Modifiers::CTRL)),
            Some("new-window")
        );
        assert_eq!(command(&key(Keysym(0x5a), CTRL_SHIFT)), Some("redo"));
        assert_eq!(command(&key(Keysym::Z, Modifiers::CTRL)), Some("undo"));
        assert_eq!(
            command(&key(Keysym::ISO_LEFT_TAB, CTRL_SHIFT)),
            Some("prev-tab")
        );
        assert_eq!(command(&key(PLUS, CTRL_SHIFT)), Some("zoom-in"));
    }

    #[test]
    fn leaves_typing_alone() {
        assert_eq!(command(&key(Keysym::A, Modifiers::NONE)), None);
        assert_eq!(command(&key(Keysym::SPACE, Modifiers::NONE)), None);
        assert_eq!(command(&key(Keysym::RETURN, Modifiers::NONE)), None);
        let mut release = key(Keysym::C, Modifiers::CTRL);
        release.pressed = false;
        assert_eq!(command(&release), None);
    }
}
