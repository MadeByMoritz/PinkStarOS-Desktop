// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Groundwork for input methods: text-input-v3 for applications and
//! input-method-v2 for an input method program (e.g. for Chinese or
//! Japanese). Smithay routes text between both through the seat; the
//! compositor only places the candidate popup next to the text field.

use smithay::desktop::{PopupKind, PopupManager};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Rectangle};
use smithay::wayland::input_method::{InputMethodHandler, PopupSurface};
use tracing::debug;

use crate::state::Comp;

impl InputMethodHandler for Comp {
    fn new_popup(&mut self, surface: PopupSurface) {
        if let Err(e) = self.popups.track_popup(PopupKind::from(surface)) {
            debug!("input method popup: {e}");
        }
    }

    fn dismiss_popup(&mut self, surface: PopupSurface) {
        if let Some(parent) = surface.get_parent().map(|p| p.surface.clone()) {
            let _ = PopupManager::dismiss_popup(&parent, &PopupKind::from(surface));
        }
    }

    fn popup_repositioned(&mut self, _surface: PopupSurface) {}

    fn parent_geometry(&self, parent: &WlSurface) -> Rectangle<i32, Logical> {
        self.window_for_surface(parent)
            .and_then(|id| self.windows.get(&id))
            .and_then(|info| info.frame.map(|(r, _, m)| info.display(r, m).1))
            .map(|c| Rectangle::new((c.x, c.y).into(), (c.w, c.h).into()))
            .unwrap_or_default()
    }
}

/// Nothing to do when a text field gains or loses the input method; the
/// on-screen keyboard of a later shell may react here.
impl smithay::wayland::text_input::TextInputActivation for Comp {}
