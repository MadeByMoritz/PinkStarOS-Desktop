// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! xdg-activation: focus requests from Wayland programs.
//!
//! A program may take the focus only with a fresh token that was asked for
//! by the program that has the keyboard right now (for example a launcher
//! starting another program, or a link opened from a chat window). Any
//! other request marks the window as urgent ("wants attention"), which the
//! panel shows; focusing the window clears the mark. Stealing the focus
//! from the window the user types into is never allowed.

use std::time::Duration;

use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::Resource;
use smithay::wayland::xdg_activation::{
    XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData,
};
use tracing::debug;

use crate::state::{Comp, WinId};

/// How long a token may be used for taking the focus.
pub const TOKEN_LIFETIME: Duration = Duration::from_secs(10);

/// Whether a request may move the focus: the token is young enough and
/// was made by the client that has the keyboard.
pub fn may_focus(age: Duration, token_client_focused: bool) -> bool {
    age < TOKEN_LIFETIME && token_client_focused
}

impl XdgActivationHandler for Comp {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.activation_state
    }

    fn request_activation(
        &mut self,
        _token: XdgActivationToken,
        token_data: XdgActivationTokenData,
        surface: WlSurface,
    ) {
        let Some(id) = self.window_for_surface(&surface) else {
            return;
        };
        let focused_client = self
            .seat
            .get_keyboard()
            .and_then(|k| k.current_focus())
            .and_then(|f| self.dh.get_client(f.surface().id()).ok())
            .map(|c| c.id());
        let from_focused = token_data.client_id.is_some() && token_data.client_id == focused_client;
        if may_focus(token_data.timestamp.elapsed(), from_focused) && !self.lock.is_locked() {
            debug!(id, "activation granted");
            if let Err(e) = self.run_action(&pinkstar_ipc::Action::Window(
                id,
                Box::new(pinkstar_ipc::Action::Activate),
            )) {
                debug!("activation failed: {e}");
            }
        } else if self.focused != Some(id) {
            debug!(id, "activation refused, window wants attention");
            self.ask_for_attention(id);
        }
    }
}

impl Comp {
    /// Marks a window that wants to be seen but may not take the focus.
    pub fn ask_for_attention(&mut self, id: WinId) {
        if self.focused == Some(id) {
            return;
        }
        if let Some(info) = self.windows.get_mut(&id) {
            info.urgent = true;
            let output = info.output.clone();
            self.relayout(&output);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_fresh_tokens_of_the_focused_client_move_the_focus() {
        assert!(may_focus(Duration::from_secs(1), true));
        assert!(!may_focus(Duration::from_secs(1), false));
        assert!(!may_focus(Duration::from_secs(30), true));
    }
}
