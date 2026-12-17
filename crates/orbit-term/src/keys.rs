// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Keyboard encoding: from a key press to the bytes a program expects.
//!
//! Supports the legacy xterm encoding (with cursor/keypad application
//! modes and `modifyOtherKeys` levels 1 and 2) and the kitty keyboard
//! protocol with all progressive enhancement flags.

use std::fmt::Write as _;

/// Modifier state of a key event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modifiers {
    /// Shift.
    pub shift: bool,
    /// Alt (Mod1).
    pub alt: bool,
    /// Control.
    pub ctrl: bool,
    /// Super (the Windows key).
    pub super_: bool,
    /// Caps Lock is active.
    pub caps_lock: bool,
    /// Num Lock is active.
    pub num_lock: bool,
}

impl Modifiers {
    /// No modifier.
    pub const NONE: Modifiers = Modifiers {
        shift: false,
        alt: false,
        ctrl: false,
        super_: false,
        caps_lock: false,
        num_lock: false,
    };
    /// Only Shift.
    pub const SHIFT: Modifiers = Modifiers {
        shift: true,
        ..Modifiers::NONE
    };
    /// Only Control.
    pub const CTRL: Modifiers = Modifiers {
        ctrl: true,
        ..Modifiers::NONE
    };
    /// Only Alt.
    pub const ALT: Modifiers = Modifiers {
        alt: true,
        ..Modifiers::NONE
    };

    /// xterm modifier parameter (1 + shift + 2 alt + 4 ctrl + 8 meta).
    fn xterm_param(self) -> u32 {
        1 + u32::from(self.shift)
            + 2 * u32::from(self.alt)
            + 4 * u32::from(self.ctrl)
            + 8 * u32::from(self.super_)
    }

    /// kitty modifier parameter; lock keys only when asked for.
    fn kitty_param(self, with_locks: bool) -> u32 {
        let mut v = u32::from(self.shift)
            + 2 * u32::from(self.alt)
            + 4 * u32::from(self.ctrl)
            + 8 * u32::from(self.super_);
        if with_locks {
            v += 64 * u32::from(self.caps_lock) + 128 * u32::from(self.num_lock);
        }
        v + 1
    }

    fn any_ctrl_alt_super(self) -> bool {
        self.ctrl || self.alt || self.super_
    }
}

/// Keys of the numeric keypad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KpKey {
    /// A digit key 0-9.
    Digit(u8),
    /// The decimal point.
    Decimal,
    /// `/`.
    Divide,
    /// `*`.
    Multiply,
    /// `-`.
    Subtract,
    /// `+`.
    Add,
    /// Enter.
    Enter,
    /// `=`.
    Equal,
    /// Separator (`,`).
    Separator,
    /// Keypad arrows and navigation (Num Lock off).
    Left,
    /// Keypad right.
    Right,
    /// Keypad up.
    Up,
    /// Keypad down.
    Down,
    /// Keypad Home.
    Home,
    /// Keypad End.
    End,
    /// Keypad Page Up.
    PageUp,
    /// Keypad Page Down.
    PageDown,
    /// Keypad Insert.
    Insert,
    /// Keypad Delete.
    Delete,
    /// Keypad 5 with Num Lock off.
    Begin,
}

/// Modifier keys (reported on their own only by the kitty protocol).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModKey {
    /// Left Shift.
    LeftShift,
    /// Left Control.
    LeftCtrl,
    /// Left Alt.
    LeftAlt,
    /// Left Super.
    LeftSuper,
    /// Right Shift.
    RightShift,
    /// Right Control.
    RightCtrl,
    /// Right Alt.
    RightAlt,
    /// Right Super.
    RightSuper,
    /// AltGr (ISO Level 3 Shift).
    Level3Shift,
}

/// A key, independent of the layout's shift level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// A key that produces a character; holds the unshifted character
    /// (lower-case letter for letter keys).
    Char(char),
    /// Return.
    Enter,
    /// Tab.
    Tab,
    /// Backspace.
    Backspace,
    /// Escape.
    Escape,
    /// Arrow up.
    Up,
    /// Arrow down.
    Down,
    /// Arrow left.
    Left,
    /// Arrow right.
    Right,
    /// Home.
    Home,
    /// End.
    End,
    /// Page Up.
    PageUp,
    /// Page Down.
    PageDown,
    /// Insert.
    Insert,
    /// Delete.
    Delete,
    /// Function key 1 to 35.
    F(u8),
    /// Keypad key.
    Kp(KpKey),
    /// Menu key.
    Menu,
    /// Print Screen.
    PrintScreen,
    /// Pause.
    Pause,
    /// Scroll Lock.
    ScrollLock,
    /// Caps Lock.
    CapsLock,
    /// Num Lock.
    NumLock,
    /// A modifier key.
    Modifier(ModKey),
}

impl Key {
    /// Maps an X11/xkb keysym. The frontend should pass the keysym of the
    /// key's first shift level (e.g. from `xkb_keymap_key_get_syms_by_level`
    /// with level 0) so that Shift+a is `Char('a')` with Shift set.
    pub fn from_keysym(sym: u32) -> Option<Key> {
        let k = match sym {
            0xff08 => Key::Backspace,
            0xff09 | 0xfe20 => Key::Tab,
            0xff0d => Key::Enter,
            0xff1b => Key::Escape,
            0xffff => Key::Delete,
            0xff50 => Key::Home,
            0xff51 => Key::Left,
            0xff52 => Key::Up,
            0xff53 => Key::Right,
            0xff54 => Key::Down,
            0xff55 => Key::PageUp,
            0xff56 => Key::PageDown,
            0xff57 => Key::End,
            0xff63 => Key::Insert,
            0xff67 => Key::Menu,
            0xff61 => Key::PrintScreen,
            0xff13 => Key::Pause,
            0xff14 => Key::ScrollLock,
            0xff7f => Key::NumLock,
            0xffe5 => Key::CapsLock,
            0xffe1 => Key::Modifier(ModKey::LeftShift),
            0xffe2 => Key::Modifier(ModKey::RightShift),
            0xffe3 => Key::Modifier(ModKey::LeftCtrl),
            0xffe4 => Key::Modifier(ModKey::RightCtrl),
            0xffe9 | 0xffe7 => Key::Modifier(ModKey::LeftAlt),
            0xffea | 0xffe8 => Key::Modifier(ModKey::RightAlt),
            0xffeb => Key::Modifier(ModKey::LeftSuper),
            0xffec => Key::Modifier(ModKey::RightSuper),
            0xfe03 => Key::Modifier(ModKey::Level3Shift),
            0xffbe..=0xffe0 => Key::F((sym - 0xffbe + 1) as u8),
            0xff80 => Key::Char(' '),
            0xff89 => Key::Tab,
            0xff8d => Key::Kp(KpKey::Enter),
            0xff95 => Key::Kp(KpKey::Home),
            0xff96 => Key::Kp(KpKey::Left),
            0xff97 => Key::Kp(KpKey::Up),
            0xff98 => Key::Kp(KpKey::Right),
            0xff99 => Key::Kp(KpKey::Down),
            0xff9a => Key::Kp(KpKey::PageUp),
            0xff9b => Key::Kp(KpKey::PageDown),
            0xff9c => Key::Kp(KpKey::End),
            0xff9d => Key::Kp(KpKey::Begin),
            0xff9e => Key::Kp(KpKey::Insert),
            0xff9f => Key::Kp(KpKey::Delete),
            0xffbd => Key::Kp(KpKey::Equal),
            0xffaa => Key::Kp(KpKey::Multiply),
            0xffab => Key::Kp(KpKey::Add),
            0xffac => Key::Kp(KpKey::Separator),
            0xffad => Key::Kp(KpKey::Subtract),
            0xffae => Key::Kp(KpKey::Decimal),
            0xffaf => Key::Kp(KpKey::Divide),
            0xffb0..=0xffb9 => Key::Kp(KpKey::Digit((sym - 0xffb0) as u8)),
            0x20..=0x7e | 0xa0..=0xff => Key::Char(char::from_u32(sym)?.to_ascii_lowercase()),
            0x0100_0000..=0x0110_ffff => Key::Char(char::from_u32(sym - 0x0100_0000)?),
            _ => return None,
        };
        Some(k)
    }
}

/// Press, repeat or release.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KeyAction {
    /// The key went down.
    #[default]
    Press,
    /// Auto-repeat.
    Repeat,
    /// The key went up.
    Release,
}

/// A key event as delivered by the frontend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyEvent {
    /// The key.
    pub key: Key,
    /// Active modifiers.
    pub mods: Modifiers,
    /// The text the layout produces for this event (after Shift, AltGr,
    /// dead keys and compose), empty if none.
    pub text: String,
    /// Press, repeat or release.
    pub action: KeyAction,
    /// The shifted character of the key, for kitty's alternate keys.
    pub shifted: Option<char>,
    /// The key in the standard US layout, for kitty's alternate keys.
    pub base_layout: Option<char>,
}

impl KeyEvent {
    /// A key press with text.
    pub fn new(key: Key, mods: Modifiers, text: &str) -> KeyEvent {
        KeyEvent {
            key,
            mods,
            text: text.to_string(),
            action: KeyAction::Press,
            shifted: None,
            base_layout: None,
        }
    }

    /// A press of a key that produces no text.
    pub fn key(key: Key, mods: Modifiers) -> KeyEvent {
        KeyEvent::new(key, mods, "")
    }
}

/// Terminal modes that influence key encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct KeyModes {
    /// DECCKM: cursor keys send SS3 sequences.
    pub app_cursor: bool,
    /// DECKPAM: keypad sends application sequences.
    pub app_keypad: bool,
    /// LNM: Enter sends CR LF.
    pub newline: bool,
    /// DECBKM: Backspace sends BS instead of DEL.
    pub backspace_sends_bs: bool,
    /// Alt prefixes the key with ESC (xterm `metaSendsEscape`).
    pub alt_sends_escape: bool,
    /// xterm `modifyOtherKeys` level (0, 1 or 2).
    pub modify_other_keys: u8,
    /// Active kitty keyboard flags (0 = legacy).
    pub kitty_flags: u8,
}

/// kitty flag: disambiguate escape codes.
pub const KITTY_DISAMBIGUATE: u8 = 1;
/// kitty flag: report press, repeat and release.
pub const KITTY_EVENT_TYPES: u8 = 2;
/// kitty flag: report shifted and base layout keys.
pub const KITTY_ALTERNATE_KEYS: u8 = 4;
/// kitty flag: report all keys as escape codes.
pub const KITTY_ALL_KEYS: u8 = 8;
/// kitty flag: report the associated text.
pub const KITTY_TEXT: u8 = 16;
/// All defined kitty flags.
pub const KITTY_ALL_FLAGS: u8 = 31;

/// Encodes a key event. Returns the bytes to send to the program (empty
/// if the event produces nothing, e.g. a release in legacy mode).
pub fn encode_key(ev: &KeyEvent, modes: &KeyModes) -> Vec<u8> {
    if modes.kitty_flags != 0 {
        return encode_kitty(ev, modes);
    }
    if ev.action == KeyAction::Release {
        return Vec::new();
    }
    encode_legacy(ev, modes)
}

fn csi_mod(out: &mut Vec<u8>, num: u32, m: u32, fin: char) {
    let mut s = String::from("\x1b[");
    if m > 1 {
        let _ = write!(s, "{num};{m}{fin}");
    } else if num == 1 && fin != '~' {
        s.push(fin);
    } else {
        let _ = write!(s, "{num}{fin}");
    }
    out.extend_from_slice(s.as_bytes());
}

fn modify_other(out: &mut Vec<u8>, m: u32, code: u32) {
    out.extend_from_slice(format!("\x1b[27;{m};{code}~").as_bytes());
}

/// The C0 control a Ctrl+key produces in xterm, if any.
fn ctrl_byte(c: char) -> Option<u8> {
    Some(match c {
        'a'..='z' => c as u8 - b'a' + 1,
        '@' | ' ' | '2' | '`' => 0,
        '[' | '3' => 0x1b,
        '\\' | '4' => 0x1c,
        ']' | '5' => 0x1d,
        '^' | '6' | '~' => 0x1e,
        '_' | '7' | '/' | '-' => 0x1f,
        '8' | '?' => 0x7f,
        _ => return None,
    })
}

fn encode_legacy(ev: &KeyEvent, modes: &KeyModes) -> Vec<u8> {
    let mut out = Vec::new();
    let mods = ev.mods;
    let m = mods.xterm_param();
    let mok = modes.modify_other_keys;
    let esc_prefix = |out: &mut Vec<u8>| {
        if mods.alt && modes.alt_sends_escape {
            out.push(0x1b);
        }
    };
    match ev.key {
        Key::Enter => {
            if mok >= 2 && (mods.any_ctrl_alt_super() || mods.shift) {
                modify_other(&mut out, m, 13);
            } else {
                esc_prefix(&mut out);
                out.push(b'\r');
                if modes.newline {
                    out.push(b'\n');
                }
            }
        }
        Key::Tab => {
            if mods.shift && !mods.ctrl && !mods.alt {
                out.extend_from_slice(b"\x1b[Z");
            } else if (mok >= 1 && mods.ctrl) || (mok >= 2 && mods.any_ctrl_alt_super()) {
                modify_other(&mut out, m, 9);
            } else {
                esc_prefix(&mut out);
                out.push(b'\t');
            }
        }
        Key::Backspace => {
            if mok >= 2 && mods.any_ctrl_alt_super() {
                modify_other(&mut out, m, 127);
            } else {
                esc_prefix(&mut out);
                let bs = mods.ctrl != modes.backspace_sends_bs;
                out.push(if bs { 0x08 } else { 0x7f });
            }
        }
        Key::Escape => {
            if mok >= 2 && mods.any_ctrl_alt_super() {
                modify_other(&mut out, m, 27);
            } else {
                esc_prefix(&mut out);
                out.push(0x1b);
            }
        }
        Key::Up | Key::Down | Key::Right | Key::Left | Key::Home | Key::End => {
            cursor_key(&mut out, ev.key, m, modes.app_cursor);
        }
        Key::Insert => csi_mod(&mut out, 2, m, '~'),
        Key::Delete => csi_mod(&mut out, 3, m, '~'),
        Key::PageUp => csi_mod(&mut out, 5, m, '~'),
        Key::PageDown => csi_mod(&mut out, 6, m, '~'),
        Key::F(n @ 1..=4) => {
            let fin = (b'P' + n - 1) as char;
            if m > 1 {
                csi_mod(&mut out, 1, m, fin);
            } else {
                out.extend_from_slice(&[0x1b, b'O', fin as u8]);
            }
        }
        Key::F(n @ 5..=20) => {
            const CODES: [u32; 16] = [
                15, 17, 18, 19, 20, 21, 23, 24, 25, 26, 28, 29, 31, 32, 33, 34,
            ];
            csi_mod(&mut out, CODES[(n - 5) as usize], m, '~');
        }
        Key::Kp(kp) => keypad_legacy(&mut out, kp, ev, modes, m),
        Key::Char(c) => {
            let text_char = single_char(&ev.text);
            if mods.ctrl || mods.alt || mods.super_ {
                let code = text_char.unwrap_or(c) as u32;
                let ctrl = if mods.ctrl { ctrl_byte(c) } else { None };
                let plain_shift_text = mods.shift && !mods.ctrl;
                let level2 = mok >= 2 && !(plain_shift_text && !mods.alt && !mods.super_);
                let level1 = mok >= 1 && mods.ctrl && (ctrl.is_none() || mods.shift);
                if level2 || level1 {
                    modify_other(&mut out, m, code);
                } else if let Some(b) = ctrl {
                    esc_prefix(&mut out);
                    out.push(b);
                } else {
                    esc_prefix(&mut out);
                    if ev.text.is_empty() {
                        let mut b = [0; 4];
                        out.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
                    } else {
                        out.extend_from_slice(ev.text.as_bytes());
                    }
                }
            } else if !ev.text.is_empty() {
                out.extend_from_slice(ev.text.as_bytes());
            } else {
                let mut b = [0; 4];
                let c = if mods.shift {
                    c.to_uppercase().next().unwrap_or(c)
                } else {
                    c
                };
                out.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
            }
        }
        Key::Menu => csi_mod(&mut out, 29, m, '~'),
        _ => {
            if !ev.text.is_empty() {
                out.extend_from_slice(ev.text.as_bytes());
            }
        }
    }
    out
}

fn single_char(s: &str) -> Option<char> {
    let mut it = s.chars();
    let c = it.next()?;
    it.next().is_none().then_some(c)
}

fn cursor_key(out: &mut Vec<u8>, key: Key, m: u32, app: bool) {
    let fin = match key {
        Key::Up => b'A',
        Key::Down => b'B',
        Key::Right => b'C',
        Key::Left => b'D',
        Key::Home => b'H',
        _ => b'F',
    };
    if m > 1 {
        csi_mod(out, 1, m, fin as char);
    } else if app {
        out.extend_from_slice(&[0x1b, b'O', fin]);
    } else {
        out.extend_from_slice(&[0x1b, b'[', fin]);
    }
}

fn keypad_legacy(out: &mut Vec<u8>, kp: KpKey, ev: &KeyEvent, modes: &KeyModes, m: u32) {
    let nav = match kp {
        KpKey::Left => Some(Key::Left),
        KpKey::Right => Some(Key::Right),
        KpKey::Up => Some(Key::Up),
        KpKey::Down => Some(Key::Down),
        KpKey::Home => Some(Key::Home),
        KpKey::End => Some(Key::End),
        _ => None,
    };
    if let Some(k) = nav {
        cursor_key(out, k, m, modes.app_cursor);
        return;
    }
    match kp {
        KpKey::PageUp => return csi_mod(out, 5, m, '~'),
        KpKey::PageDown => return csi_mod(out, 6, m, '~'),
        KpKey::Insert => return csi_mod(out, 2, m, '~'),
        KpKey::Delete => return csi_mod(out, 3, m, '~'),
        KpKey::Begin => return csi_mod(out, 1, m, 'E'),
        _ => {}
    }
    if modes.app_keypad && !ev.mods.num_lock {
        let fin = match kp {
            KpKey::Digit(d) => b'p' + d.min(9),
            KpKey::Decimal => b'n',
            KpKey::Divide => b'o',
            KpKey::Multiply => b'j',
            KpKey::Subtract => b'm',
            KpKey::Add => b'k',
            KpKey::Enter => b'M',
            KpKey::Equal => b'X',
            KpKey::Separator => b'l',
            _ => return,
        };
        out.extend_from_slice(&[0x1b, b'O', fin]);
        return;
    }
    if kp == KpKey::Enter {
        out.push(b'\r');
        if modes.newline {
            out.push(b'\n');
        }
        return;
    }
    let text = if ev.text.is_empty() {
        match kp {
            KpKey::Digit(d) => ((b'0' + d.min(9)) as char).to_string(),
            KpKey::Decimal => ".".into(),
            KpKey::Divide => "/".into(),
            KpKey::Multiply => "*".into(),
            KpKey::Subtract => "-".into(),
            KpKey::Add => "+".into(),
            KpKey::Equal => "=".into(),
            KpKey::Separator => ",".into(),
            _ => String::new(),
        }
    } else {
        ev.text.clone()
    };
    if ev.mods.alt && modes.alt_sends_escape {
        out.push(0x1b);
    }
    out.extend_from_slice(text.as_bytes());
}

/// kitty key code and the legacy-compatible final byte for functional keys.
fn kitty_code(key: Key) -> Option<(u32, char)> {
    Some(match key {
        Key::Char(c) => (c as u32, 'u'),
        Key::Escape => (27, 'u'),
        Key::Enter => (13, 'u'),
        Key::Tab => (9, 'u'),
        Key::Backspace => (127, 'u'),
        Key::Insert => (2, '~'),
        Key::Delete => (3, '~'),
        Key::Left => (1, 'D'),
        Key::Right => (1, 'C'),
        Key::Up => (1, 'A'),
        Key::Down => (1, 'B'),
        Key::PageUp => (5, '~'),
        Key::PageDown => (6, '~'),
        Key::Home => (1, 'H'),
        Key::End => (1, 'F'),
        Key::CapsLock => (57358, 'u'),
        Key::ScrollLock => (57359, 'u'),
        Key::NumLock => (57360, 'u'),
        Key::PrintScreen => (57361, 'u'),
        Key::Pause => (57362, 'u'),
        Key::Menu => (57363, 'u'),
        Key::F(1) => (1, 'P'),
        Key::F(2) => (1, 'Q'),
        Key::F(3) => (13, '~'),
        Key::F(4) => (1, 'S'),
        Key::F(n @ 5..=12) => {
            const CODES: [u32; 8] = [15, 17, 18, 19, 20, 21, 23, 24];
            (CODES[(n - 5) as usize], '~')
        }
        Key::F(n @ 13..=35) => (57376 + u32::from(n - 13), 'u'),
        Key::F(_) => return None,
        Key::Kp(kp) => (
            match kp {
                KpKey::Digit(d) => 57399 + u32::from(d.min(9)),
                KpKey::Decimal => 57409,
                KpKey::Divide => 57410,
                KpKey::Multiply => 57411,
                KpKey::Subtract => 57412,
                KpKey::Add => 57413,
                KpKey::Enter => 57414,
                KpKey::Equal => 57415,
                KpKey::Separator => 57416,
                KpKey::Left => 57417,
                KpKey::Right => 57418,
                KpKey::Up => 57419,
                KpKey::Down => 57420,
                KpKey::PageUp => 57421,
                KpKey::PageDown => 57422,
                KpKey::Home => 57423,
                KpKey::End => 57424,
                KpKey::Insert => 57425,
                KpKey::Delete => 57426,
                KpKey::Begin => 57427,
            },
            'u',
        ),
        Key::Modifier(m) => (
            match m {
                ModKey::LeftShift => 57441,
                ModKey::LeftCtrl => 57442,
                ModKey::LeftAlt => 57443,
                ModKey::LeftSuper => 57444,
                ModKey::RightShift => 57447,
                ModKey::RightCtrl => 57448,
                ModKey::RightAlt => 57449,
                ModKey::RightSuper => 57450,
                ModKey::Level3Shift => 57453,
            },
            'u',
        ),
    })
}

fn encode_kitty(ev: &KeyEvent, modes: &KeyModes) -> Vec<u8> {
    let flags = modes.kitty_flags;
    let all_keys = flags & KITTY_ALL_KEYS != 0;
    let report_events = flags & KITTY_EVENT_TYPES != 0;
    let mods = ev.mods;
    let is_text_key = matches!(ev.key, Key::Char(_));
    let is_modifier_key = matches!(
        ev.key,
        Key::Modifier(_) | Key::CapsLock | Key::NumLock | Key::ScrollLock
    );

    if ev.action == KeyAction::Release && !report_events {
        return Vec::new();
    }
    if is_modifier_key && !all_keys {
        return Vec::new();
    }
    // Enter, Tab and Backspace keep their legacy bytes unless all keys are
    // reported, so a shell stays usable after a crashed program left the
    // protocol on. Releases of them are only sent with all keys reported.
    let legacy_ctl = matches!(ev.key, Key::Enter | Key::Tab | Key::Backspace);
    if legacy_ctl && !all_keys {
        if ev.action == KeyAction::Release {
            return Vec::new();
        }
        if !mods.any_ctrl_alt_super() && !mods.shift {
            return encode_legacy(
                ev,
                &KeyModes {
                    modify_other_keys: 0,
                    ..*modes
                },
            );
        }
    }
    // Plain text without modifiers (or with Shift only) stays text.
    if is_text_key && !all_keys && !mods.any_ctrl_alt_super() && ev.action != KeyAction::Release {
        if !ev.text.is_empty() {
            return ev.text.as_bytes().to_vec();
        }
        if let Key::Char(c) = ev.key {
            let c = if mods.shift {
                c.to_uppercase().next().unwrap_or(c)
            } else {
                c
            };
            return c.to_string().into_bytes();
        }
    }
    // Functional keys without modifiers keep the legacy form unless event
    // types or all keys are reported.
    let functional_legacy = matches!(
        ev.key,
        Key::Up
            | Key::Down
            | Key::Left
            | Key::Right
            | Key::Home
            | Key::End
            | Key::Insert
            | Key::Delete
            | Key::PageUp
            | Key::PageDown
            | Key::F(1..=12)
    );
    let m = mods.kitty_param(all_keys);
    if functional_legacy && m == 1 && !all_keys && ev.action == KeyAction::Press {
        return encode_legacy(
            ev,
            &KeyModes {
                modify_other_keys: 0,
                ..*modes
            },
        );
    }
    let Some((code, fin)) = kitty_code(ev.key) else {
        return Vec::new();
    };
    let mut s = String::from("\x1b[");
    // Key code with alternate keys.
    let mut key_part = String::new();
    if fin == 'u' || code != 1 {
        let _ = write!(key_part, "{code}");
    }
    if fin == 'u' && flags & KITTY_ALTERNATE_KEYS != 0 {
        let shifted = ev.shifted.filter(|_| mods.shift).map(|c| c as u32);
        let base = ev.base_layout.map(|c| c as u32).filter(|&b| b != code);
        match (shifted, base) {
            (Some(sh), Some(b)) => {
                let _ = write!(key_part, ":{sh}:{b}");
            }
            (Some(sh), None) => {
                let _ = write!(key_part, ":{sh}");
            }
            (None, Some(b)) => {
                let _ = write!(key_part, "::{b}");
            }
            (None, None) => {}
        }
    }
    let event = match ev.action {
        KeyAction::Press => 1,
        KeyAction::Repeat => 2,
        KeyAction::Release => 3,
    };
    let mut mod_part = String::new();
    if m > 1 || (report_events && event > 1) {
        let _ = write!(mod_part, "{m}");
        if report_events && event > 1 {
            let _ = write!(mod_part, ":{event}");
        }
    }
    let mut text_part = String::new();
    if flags & KITTY_TEXT != 0 && all_keys && ev.action != KeyAction::Release && is_text_key {
        let cps: Vec<String> = ev
            .text
            .chars()
            .filter(|c| !c.is_control())
            .map(|c| (c as u32).to_string())
            .collect();
        text_part = cps.join(":");
    }
    if key_part.is_empty() && (!mod_part.is_empty() || !text_part.is_empty()) {
        key_part.push('1');
    }
    s.push_str(&key_part);
    if !mod_part.is_empty() || !text_part.is_empty() {
        s.push(';');
        s.push_str(&mod_part);
    }
    if !text_part.is_empty() {
        s.push(';');
        s.push_str(&text_part);
    }
    s.push(fin);
    s.into_bytes()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn enc(key: Key, mods: Modifiers, text: &str, modes: KeyModes) -> String {
        String::from_utf8(encode_key(&KeyEvent::new(key, mods, text), &modes)).unwrap()
    }

    fn legacy() -> KeyModes {
        KeyModes {
            alt_sends_escape: true,
            ..Default::default()
        }
    }

    #[test]
    fn plain_text_and_controls() {
        let m = legacy();
        assert_eq!(enc(Key::Char('a'), Modifiers::NONE, "a", m), "a");
        assert_eq!(enc(Key::Char('a'), Modifiers::SHIFT, "A", m), "A");
        assert_eq!(enc(Key::Char('a'), Modifiers::CTRL, "", m), "\x01");
        assert_eq!(enc(Key::Char('a'), Modifiers::ALT, "a", m), "\x1ba");
        assert_eq!(enc(Key::Char(' '), Modifiers::CTRL, "", m), "\0");
        assert_eq!(enc(Key::Char('['), Modifiers::CTRL, "", m), "\x1b");
        assert_eq!(enc(Key::Char('ä'), Modifiers::NONE, "ä", m), "ä");
        assert_eq!(enc(Key::Enter, Modifiers::NONE, "\r", m), "\r");
        assert_eq!(
            enc(
                Key::Enter,
                Modifiers::NONE,
                "",
                KeyModes { newline: true, ..m }
            ),
            "\r\n"
        );
        assert_eq!(enc(Key::Tab, Modifiers::SHIFT, "", m), "\x1b[Z");
        assert_eq!(enc(Key::Backspace, Modifiers::NONE, "", m), "\x7f");
        assert_eq!(enc(Key::Backspace, Modifiers::CTRL, "", m), "\x08");
        assert_eq!(enc(Key::Backspace, Modifiers::ALT, "", m), "\x1b\x7f");
        assert_eq!(enc(Key::Escape, Modifiers::NONE, "", m), "\x1b");
    }

    #[test]
    fn cursor_and_function_keys() {
        let m = legacy();
        assert_eq!(enc(Key::Up, Modifiers::NONE, "", m), "\x1b[A");
        assert_eq!(
            enc(
                Key::Up,
                Modifiers::NONE,
                "",
                KeyModes {
                    app_cursor: true,
                    ..m
                }
            ),
            "\x1bOA"
        );
        assert_eq!(enc(Key::Right, Modifiers::CTRL, "", m), "\x1b[1;5C");
        assert_eq!(
            enc(
                Key::Left,
                Modifiers {
                    shift: true,
                    alt: true,
                    ..Modifiers::NONE
                },
                "",
                m
            ),
            "\x1b[1;4D"
        );
        assert_eq!(enc(Key::Home, Modifiers::NONE, "", m), "\x1b[H");
        assert_eq!(
            enc(
                Key::End,
                Modifiers::NONE,
                "",
                KeyModes {
                    app_cursor: true,
                    ..m
                }
            ),
            "\x1bOF"
        );
        assert_eq!(enc(Key::Delete, Modifiers::NONE, "", m), "\x1b[3~");
        assert_eq!(enc(Key::PageUp, Modifiers::SHIFT, "", m), "\x1b[5;2~");
        assert_eq!(enc(Key::F(1), Modifiers::NONE, "", m), "\x1bOP");
        assert_eq!(enc(Key::F(1), Modifiers::CTRL, "", m), "\x1b[1;5P");
        assert_eq!(enc(Key::F(5), Modifiers::NONE, "", m), "\x1b[15~");
        assert_eq!(enc(Key::F(12), Modifiers::SHIFT, "", m), "\x1b[24;2~");
    }

    #[test]
    fn keypad() {
        let app = KeyModes {
            app_keypad: true,
            ..legacy()
        };
        assert_eq!(
            enc(Key::Kp(KpKey::Digit(5)), Modifiers::NONE, "5", app),
            "\x1bOu"
        );
        assert_eq!(
            enc(Key::Kp(KpKey::Enter), Modifiers::NONE, "", app),
            "\x1bOM"
        );
        assert_eq!(
            enc(Key::Kp(KpKey::Add), Modifiers::NONE, "+", legacy()),
            "+"
        );
        let nl = Modifiers {
            num_lock: true,
            ..Modifiers::NONE
        };
        assert_eq!(enc(Key::Kp(KpKey::Digit(5)), nl, "5", app), "5");
        assert_eq!(
            enc(Key::Kp(KpKey::Up), Modifiers::NONE, "", legacy()),
            "\x1b[A"
        );
    }

    #[test]
    fn modify_other_keys() {
        let m1 = KeyModes {
            modify_other_keys: 1,
            ..legacy()
        };
        let m2 = KeyModes {
            modify_other_keys: 2,
            ..legacy()
        };
        assert_eq!(enc(Key::Char('a'), Modifiers::CTRL, "", m1), "\x01");
        assert_eq!(
            enc(Key::Char('1'), Modifiers::CTRL, "1", m1),
            "\x1b[27;5;49~"
        );
        let cs = Modifiers {
            ctrl: true,
            shift: true,
            ..Modifiers::NONE
        };
        assert_eq!(enc(Key::Char('a'), cs, "A", m1), "\x1b[27;6;65~");
        assert_eq!(
            enc(Key::Char('a'), Modifiers::CTRL, "", m2),
            "\x1b[27;5;97~"
        );
        assert_eq!(enc(Key::Char('a'), Modifiers::SHIFT, "A", m2), "A");
        assert_eq!(enc(Key::Enter, Modifiers::CTRL, "", m2), "\x1b[27;5;13~");
        assert_eq!(enc(Key::Tab, Modifiers::CTRL, "", m1), "\x1b[27;5;9~");
    }

    #[test]
    fn kitty_disambiguate() {
        let k = KeyModes {
            kitty_flags: 1,
            ..legacy()
        };
        assert_eq!(enc(Key::Char('a'), Modifiers::NONE, "a", k), "a");
        assert_eq!(enc(Key::Char('a'), Modifiers::SHIFT, "A", k), "A");
        assert_eq!(enc(Key::Char('a'), Modifiers::CTRL, "", k), "\x1b[97;5u");
        assert_eq!(enc(Key::Char('a'), Modifiers::ALT, "a", k), "\x1b[97;3u");
        assert_eq!(enc(Key::Escape, Modifiers::NONE, "", k), "\x1b[27u");
        assert_eq!(enc(Key::Enter, Modifiers::NONE, "", k), "\r");
        assert_eq!(enc(Key::Enter, Modifiers::CTRL, "", k), "\x1b[13;5u");
        assert_eq!(enc(Key::Backspace, Modifiers::NONE, "", k), "\x7f");
        assert_eq!(enc(Key::Up, Modifiers::NONE, "", k), "\x1b[A");
        assert_eq!(enc(Key::Up, Modifiers::CTRL, "", k), "\x1b[1;5A");
        assert_eq!(enc(Key::F(3), Modifiers::NONE, "", k), "\x1bOR");
        assert_eq!(enc(Key::F(3), Modifiers::SHIFT, "", k), "\x1b[13;2~");
        assert_eq!(enc(Key::F(13), Modifiers::NONE, "", k), "\x1b[57376u");
        assert_eq!(
            enc(Key::Kp(KpKey::Digit(1)), Modifiers::NONE, "1", k),
            "\x1b[57400u"
        );
        assert_eq!(
            enc(Key::Modifier(ModKey::LeftShift), Modifiers::SHIFT, "", k),
            ""
        );
    }

    #[test]
    fn kitty_event_types() {
        let k = KeyModes {
            kitty_flags: 3,
            ..legacy()
        };
        let mut ev = KeyEvent::new(Key::Char('a'), Modifiers::CTRL, "");
        ev.action = KeyAction::Repeat;
        assert_eq!(
            String::from_utf8(encode_key(&ev, &k)).unwrap(),
            "\x1b[97;5:2u"
        );
        ev.action = KeyAction::Release;
        assert_eq!(
            String::from_utf8(encode_key(&ev, &k)).unwrap(),
            "\x1b[97;5:3u"
        );
        let mut up = KeyEvent::key(Key::Up, Modifiers::NONE);
        up.action = KeyAction::Release;
        assert_eq!(
            String::from_utf8(encode_key(&up, &k)).unwrap(),
            "\x1b[1;1:3A"
        );
        let mut enter = KeyEvent::key(Key::Enter, Modifiers::NONE);
        enter.action = KeyAction::Release;
        assert_eq!(encode_key(&enter, &k), b"");
        let legacy_release = KeyModes {
            kitty_flags: 1,
            ..legacy()
        };
        assert_eq!(encode_key(&ev, &legacy_release), b"");
    }

    #[test]
    fn kitty_alternate_and_all_keys() {
        let k = KeyModes {
            kitty_flags: 1 | 4,
            ..legacy()
        };
        let mut ev = KeyEvent::new(
            Key::Char('a'),
            Modifiers {
                ctrl: true,
                shift: true,
                ..Modifiers::NONE
            },
            "A",
        );
        ev.shifted = Some('A');
        assert_eq!(
            String::from_utf8(encode_key(&ev, &k)).unwrap(),
            "\x1b[97:65;6u"
        );
        let all = KeyModes {
            kitty_flags: 8 | 16 | 1,
            ..legacy()
        };
        assert_eq!(
            enc(Key::Char('a'), Modifiers::NONE, "a", all),
            "\x1b[97;;97u"
        );
        assert_eq!(enc(Key::Enter, Modifiers::NONE, "", all), "\x1b[13u");
        assert_eq!(
            enc(Key::Modifier(ModKey::LeftShift), Modifiers::SHIFT, "", all),
            "\x1b[57441;2u"
        );
        let all_only = KeyModes {
            kitty_flags: 8,
            ..legacy()
        };
        assert_eq!(
            enc(Key::Char('a'), Modifiers::NONE, "a", all_only),
            "\x1b[97u"
        );
        let caps = Modifiers {
            caps_lock: true,
            ..Modifiers::NONE
        };
        assert_eq!(enc(Key::Char('a'), caps, "A", all_only), "\x1b[97;65u");
    }

    #[test]
    fn keysyms() {
        assert_eq!(Key::from_keysym(0xff0d), Some(Key::Enter));
        assert_eq!(Key::from_keysym(0x41), Some(Key::Char('a')));
        assert_eq!(Key::from_keysym(0xffbe), Some(Key::F(1)));
        assert_eq!(Key::from_keysym(0xffc9), Some(Key::F(12)));
        assert_eq!(Key::from_keysym(0xffb3), Some(Key::Kp(KpKey::Digit(3))));
        assert_eq!(Key::from_keysym(0x10020ac), Some(Key::Char('€')));
        assert_eq!(Key::from_keysym(0xe4), Some(Key::Char('ä')));
        assert_eq!(Key::from_keysym(0x1234_5678), None);
    }
}
