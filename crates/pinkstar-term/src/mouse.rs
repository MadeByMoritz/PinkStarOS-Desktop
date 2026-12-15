// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Mouse reporting: X10, normal (1000), button-motion (1002), any-motion
//! (1003) tracking in the default, UTF-8 (1005), SGR (1006), urxvt (1015)
//! and SGR-pixel (1016) encodings.

use crate::keys::Modifiers;

/// A mouse button or wheel direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    /// Primary button.
    Left,
    /// Middle button.
    Middle,
    /// Secondary button.
    Right,
    /// Wheel away from the user.
    WheelUp,
    /// Wheel towards the user.
    WheelDown,
    /// Horizontal wheel left.
    WheelLeft,
    /// Horizontal wheel right.
    WheelRight,
    /// Side button "back".
    Back,
    /// Side button "forward".
    Forward,
    /// No button (plain motion).
    None,
}

impl MouseButton {
    fn code(self) -> u32 {
        match self {
            MouseButton::Left => 0,
            MouseButton::Middle => 1,
            MouseButton::Right => 2,
            MouseButton::None => 3,
            MouseButton::WheelUp => 64,
            MouseButton::WheelDown => 65,
            MouseButton::WheelLeft => 66,
            MouseButton::WheelRight => 67,
            MouseButton::Back => 128,
            MouseButton::Forward => 129,
        }
    }

    /// Whether this is a wheel step (no release follows).
    pub fn is_wheel(self) -> bool {
        matches!(
            self,
            MouseButton::WheelUp
                | MouseButton::WheelDown
                | MouseButton::WheelLeft
                | MouseButton::WheelRight
        )
    }
}

/// What happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseAction {
    /// Button pressed (or wheel step).
    Press,
    /// Button released.
    Release,
    /// Pointer moved; `button` is the held button or [`MouseButton::None`].
    Motion,
}

/// A mouse event in view coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MouseEvent {
    /// Press, release or motion.
    pub action: MouseAction,
    /// The button concerned.
    pub button: MouseButton,
    /// Cell column (0-based).
    pub col: usize,
    /// Cell row in the view (0-based).
    pub row: usize,
    /// Pixel position inside the terminal area, for SGR-pixel reports.
    pub x: u32,
    /// Pixel position inside the terminal area.
    pub y: u32,
    /// Modifiers held.
    pub mods: Modifiers,
}

/// Which events the program asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MouseMode {
    /// No reporting; the frontend handles the mouse (selection).
    #[default]
    Off,
    /// Mode 9: presses only.
    X10,
    /// Mode 1000: presses and releases.
    Normal,
    /// Mode 1002: plus motion while a button is held.
    ButtonMotion,
    /// Mode 1003: plus all motion.
    AnyMotion,
}

/// How reports are encoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MouseEncoding {
    /// `CSI M` with bytes offset by 32 (coordinates up to 223).
    #[default]
    Default,
    /// Mode 1005: coordinates as UTF-8 characters.
    Utf8,
    /// Mode 1006: `CSI < b ; x ; y M/m`.
    Sgr,
    /// Mode 1015: `CSI b ; x ; y M`.
    Urxvt,
    /// Mode 1016: SGR with pixel coordinates.
    SgrPixels,
}

/// Encodes a mouse event, or returns `None` when the mode does not report
/// it or the position cannot be encoded.
pub fn encode_mouse(ev: &MouseEvent, mode: MouseMode, enc: MouseEncoding) -> Option<Vec<u8>> {
    match (mode, ev.action) {
        (MouseMode::Off, _) => return None,
        (MouseMode::X10, MouseAction::Press) => {}
        (MouseMode::X10, _) => return None,
        (MouseMode::Normal, MouseAction::Motion) => return None,
        (MouseMode::ButtonMotion, MouseAction::Motion) if ev.button == MouseButton::None => {
            return None
        }
        _ => {}
    }
    if ev.action == MouseAction::Release && ev.button.is_wheel() {
        return None;
    }
    let mut code = ev.button.code();
    if mode != MouseMode::X10 {
        if ev.mods.shift {
            code += 4;
        }
        if ev.mods.alt {
            code += 8;
        }
        if ev.mods.ctrl {
            code += 16;
        }
    }
    if ev.action == MouseAction::Motion {
        code += 32;
    }
    let sgr_like = matches!(enc, MouseEncoding::Sgr | MouseEncoding::SgrPixels);
    if ev.action == MouseAction::Release && !sgr_like {
        // The old encodings cannot tell which button was released.
        code = (code & !0b11 & !0xc0) | 3;
    }
    let (x, y) = if enc == MouseEncoding::SgrPixels {
        (ev.x as usize + 1, ev.y as usize + 1)
    } else {
        (ev.col + 1, ev.row + 1)
    };
    match enc {
        MouseEncoding::Sgr | MouseEncoding::SgrPixels => {
            let fin = if ev.action == MouseAction::Release {
                'm'
            } else {
                'M'
            };
            Some(format!("\x1b[<{code};{x};{y}{fin}").into_bytes())
        }
        MouseEncoding::Urxvt => Some(format!("\x1b[{};{x};{y}M", code + 32).into_bytes()),
        MouseEncoding::Default => {
            if x > 223 || y > 223 || code + 32 > 255 {
                return None;
            }
            Some(vec![
                0x1b,
                b'[',
                b'M',
                (code + 32) as u8,
                (x + 32) as u8,
                (y + 32) as u8,
            ])
        }
        MouseEncoding::Utf8 => {
            let mut out = b"\x1b[M".to_vec();
            for v in [code as usize + 32, x + 32, y + 32] {
                let c = char::from_u32(u32::try_from(v).ok()?).filter(|_| v < 2048)?;
                let mut b = [0; 4];
                out.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
            }
            Some(out)
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn ev(action: MouseAction, button: MouseButton, col: usize, row: usize) -> MouseEvent {
        MouseEvent {
            action,
            button,
            col,
            row,
            x: 15,
            y: 30,
            mods: Modifiers::NONE,
        }
    }

    #[test]
    fn default_encoding() {
        let p = ev(MouseAction::Press, MouseButton::Left, 0, 0);
        assert_eq!(
            encode_mouse(&p, MouseMode::Normal, MouseEncoding::Default).unwrap(),
            b"\x1b[M !!"
        );
        let r = ev(MouseAction::Release, MouseButton::Left, 1, 2);
        assert_eq!(
            encode_mouse(&r, MouseMode::Normal, MouseEncoding::Default).unwrap(),
            b"\x1b[M#\"#"
        );
        let far = ev(MouseAction::Press, MouseButton::Left, 300, 0);
        assert!(encode_mouse(&far, MouseMode::Normal, MouseEncoding::Default).is_none());
        assert!(encode_mouse(&far, MouseMode::Normal, MouseEncoding::Utf8).is_some());
    }

    #[test]
    fn sgr_and_modes() {
        let mut p = ev(MouseAction::Press, MouseButton::Right, 9, 4);
        p.mods.ctrl = true;
        assert_eq!(
            encode_mouse(&p, MouseMode::Normal, MouseEncoding::Sgr).unwrap(),
            b"\x1b[<18;10;5M"
        );
        let r = ev(MouseAction::Release, MouseButton::Right, 9, 4);
        assert_eq!(
            encode_mouse(&r, MouseMode::Normal, MouseEncoding::Sgr).unwrap(),
            b"\x1b[<2;10;5m"
        );
        let w = ev(MouseAction::Press, MouseButton::WheelDown, 0, 0);
        assert_eq!(
            encode_mouse(&w, MouseMode::Normal, MouseEncoding::Sgr).unwrap(),
            b"\x1b[<65;1;1M"
        );
        let m = ev(MouseAction::Motion, MouseButton::None, 0, 0);
        assert!(encode_mouse(&m, MouseMode::ButtonMotion, MouseEncoding::Sgr).is_none());
        assert_eq!(
            encode_mouse(&m, MouseMode::AnyMotion, MouseEncoding::Sgr).unwrap(),
            b"\x1b[<35;1;1M"
        );
        let drag = ev(MouseAction::Motion, MouseButton::Left, 2, 0);
        assert_eq!(
            encode_mouse(&drag, MouseMode::ButtonMotion, MouseEncoding::Sgr).unwrap(),
            b"\x1b[<32;3;1M"
        );
        assert!(encode_mouse(&r, MouseMode::X10, MouseEncoding::Sgr).is_none());
        assert_eq!(
            encode_mouse(&p, MouseMode::X10, MouseEncoding::Sgr).unwrap(),
            b"\x1b[<2;10;5M"
        );
        assert_eq!(
            encode_mouse(&p, MouseMode::Normal, MouseEncoding::SgrPixels).unwrap(),
            b"\x1b[<18;16;31M"
        );
        assert_eq!(
            encode_mouse(&p, MouseMode::Normal, MouseEncoding::Urxvt).unwrap(),
            b"\x1b[50;10;5M"
        );
        assert!(encode_mouse(&p, MouseMode::Off, MouseEncoding::Sgr).is_none());
    }
}
