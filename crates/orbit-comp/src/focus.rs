// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! What can have the keyboard. X11 windows are more than their Wayland
//! surface: the X server only passes keys on to the window that has the X11
//! input focus, which the window manager has to set as well.

use std::borrow::Cow;

use smithay::backend::input::{InputTime, KeyState};
use smithay::desktop::{PopupKind, Window, WindowSurface};
use smithay::input::keyboard::{KeyboardTarget, KeysymHandle, ModifiersState};
use smithay::input::Seat;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{IsAlive, Serial};
use smithay::wayland::seat::WaylandFocus;
use smithay::xwayland::X11Surface;

use crate::state::Comp;

#[derive(Debug, Clone, PartialEq)]
pub enum KeyboardFocus {
    Wayland(WlSurface),
    /// Only once XWayland gave the window a surface; until then there is
    /// nobody to send keys to.
    X11(Box<X11Surface>, WlSurface),
}

impl KeyboardFocus {
    pub fn of_window(window: &Window) -> Option<Self> {
        match window.underlying_surface() {
            WindowSurface::Wayland(t) => Some(Self::Wayland(t.wl_surface().clone())),
            WindowSurface::X11(x) => Some(Self::X11(Box::new(x.clone()), x.wl_surface()?)),
        }
    }

    pub fn surface(&self) -> &WlSurface {
        match self {
            Self::Wayland(s) | Self::X11(_, s) => s,
        }
    }

    fn target(&self) -> &dyn KeyboardTarget<Comp> {
        match self {
            Self::Wayland(s) => s,
            Self::X11(x, _) => x.as_ref(),
        }
    }
}

impl From<WlSurface> for KeyboardFocus {
    fn from(surface: WlSurface) -> Self {
        Self::Wayland(surface)
    }
}

impl From<PopupKind> for KeyboardFocus {
    fn from(popup: PopupKind) -> Self {
        Self::Wayland(popup.wl_surface().clone())
    }
}

/// Where the pointer goes during the grab of a popup.
impl From<KeyboardFocus> for WlSurface {
    fn from(focus: KeyboardFocus) -> Self {
        match focus {
            KeyboardFocus::Wayland(s) | KeyboardFocus::X11(_, s) => s,
        }
    }
}

impl IsAlive for KeyboardFocus {
    fn alive(&self) -> bool {
        match self {
            Self::Wayland(s) => s.alive(),
            Self::X11(x, s) => x.alive() && s.alive(),
        }
    }
}

impl WaylandFocus for KeyboardFocus {
    fn wl_surface(&self) -> Option<Cow<'_, WlSurface>> {
        Some(Cow::Borrowed(self.surface()))
    }
}

impl KeyboardTarget<Comp> for KeyboardFocus {
    fn enter(
        &self,
        seat: &Seat<Comp>,
        comp: &mut Comp,
        keys: Vec<KeysymHandle<'_>>,
        serial: Serial,
    ) {
        self.target().enter(seat, comp, keys, serial);
    }

    fn leave(&self, seat: &Seat<Comp>, comp: &mut Comp, serial: Serial) {
        self.target().leave(seat, comp, serial);
    }

    fn key(
        &self,
        seat: &Seat<Comp>,
        comp: &mut Comp,
        key: KeysymHandle<'_>,
        state: KeyState,
        serial: Serial,
        time: InputTime,
    ) {
        self.target().key(seat, comp, key, state, serial, time);
    }

    fn key_repeat(
        &self,
        seat: &Seat<Comp>,
        comp: &mut Comp,
        key: KeysymHandle<'_>,
        serial: Serial,
        time: InputTime,
    ) {
        self.target().key_repeat(seat, comp, key, serial, time);
    }

    fn modifiers(
        &self,
        seat: &Seat<Comp>,
        comp: &mut Comp,
        modifiers: ModifiersState,
        serial: Serial,
    ) {
        self.target().modifiers(seat, comp, modifiers, serial);
    }
}
