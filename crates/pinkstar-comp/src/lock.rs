// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Screen locking with ext-session-lock-v1.
//!
//! The compositor never draws a lock screen itself and never pretends to be
//! locked: the lock program (default `pinkstar-lock`) is a Wayland client
//! that asks for the lock and shows one surface per output. Rules:
//!
//! - While locked, an output shows only the lock surface for it, or black
//!   if there is none. The cursor stays, so the lock program can be used.
//! - Keys go only to the lock surface; key bindings are off except for the
//!   VT switch. The pointer only reaches lock surfaces.
//! - The lock is confirmed to the client once every output presented a
//!   frame without the desktop on it.
//! - If the lock program dies without unlocking, the session stays locked
//!   and black until a new lock program locks and unlocks it.

use std::collections::{HashMap, HashSet};

use smithay::output::Output;
use smithay::reexports::wayland_protocols::ext::session_lock::v1::server::ext_session_lock_v1::ExtSessionLockV1;
use smithay::reexports::wayland_server::protocol::wl_output::WlOutput;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::Resource;
use smithay::utils::SERIAL_COUNTER;
use smithay::wayland::session_lock::{
    LockSurface, SessionLockHandler, SessionLockManagerState, SessionLocker,
};
use tracing::{info, warn};

use pinkstar_ipc::Event;

use crate::focus::KeyboardFocus;
use crate::state::Comp;

/// What to do with a new lock request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Start locking (from unlocked, or taking over from a dead lock client).
    Accept,
    /// A living client holds or is getting the lock.
    Refuse,
}

/// Where the session stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Phase {
    #[default]
    Unlocked,
    /// Lock requested; waiting for every output to show the locked frame.
    Locking,
    /// Locked by a living client.
    Locked,
    /// The lock client went away without unlocking.
    Abandoned,
}

impl Phase {
    pub fn decide(self, holder_alive: bool) -> Decision {
        match self {
            Phase::Unlocked | Phase::Abandoned => Decision::Accept,
            Phase::Locking | Phase::Locked if !holder_alive => Decision::Accept,
            Phase::Locking | Phase::Locked => Decision::Refuse,
        }
    }

    /// Nothing but lock surfaces may be shown.
    pub fn hides_desktop(self) -> bool {
        self != Phase::Unlocked
    }
}

/// Lock state of the compositor.
#[derive(Default)]
pub struct Lock {
    pub phase: Phase,
    /// The client's lock object, to tell whether it is still alive.
    holder: Option<ExtSessionLockV1>,
    /// Waiting for confirmation.
    locker: Option<SessionLocker>,
    /// Outputs that showed a locked frame since locking began.
    shown: HashSet<String>,
    /// Outputs whose submitted locked frame waits for its VBlank.
    pub pending_frames: HashSet<String>,
    /// Lock surfaces by output name.
    pub surfaces: HashMap<String, LockSurface>,
}

impl Lock {
    pub fn is_locked(&self) -> bool {
        self.phase.hides_desktop()
    }

    fn holder_alive(&self) -> bool {
        self.holder.as_ref().is_some_and(Resource::is_alive)
    }

    /// The living lock surface of an output.
    pub fn surface(&self, output: &str) -> Option<&LockSurface> {
        self.surfaces.get(output).filter(|s| s.alive())
    }
}

impl Comp {
    /// Bring the lock state in line with a lock client that disappeared.
    /// Called before input and rendering decisions.
    pub fn check_lock_client(&mut self) {
        if matches!(self.lock.phase, Phase::Locked | Phase::Locking) && !self.lock.holder_alive() {
            warn!("lock program ended without unlocking; the screen stays locked");
            self.lock.phase = Phase::Abandoned;
            self.lock.locker = None;
            self.lock.holder = None;
            self.lock.surfaces.clear();
            self.ipc_broadcast(Event::LockClientGone);
            crate::backend::queue_redraw_all(self);
        }
        self.lock.surfaces.retain(|_, s| s.alive());
    }

    /// A frame was rendered (`shown = true` once it is on screen, or when
    /// nothing changed) on `output` while the desktop is hidden.
    pub fn lock_frame_shown(&mut self, output: &str) {
        if self.lock.phase != Phase::Locking {
            return;
        }
        self.lock.shown.insert(output.to_owned());
        // Mirrors count too: none may still show the desktop.
        let all = self
            .rendered_outputs()
            .iter()
            .all(|o| self.lock.shown.contains(&o.name()));
        if all {
            self.confirm_lock();
        }
    }

    fn confirm_lock(&mut self) {
        if let Some(locker) = self.lock.locker.take() {
            locker.lock();
            self.lock.phase = Phase::Locked;
            info!("session locked");
            self.ipc_broadcast(Event::Locked);
            self.on_locked();
        }
    }

    /// Keyboard focus while locked: the lock surface of the active output,
    /// otherwise any lock surface.
    pub fn lock_focus(&self) -> Option<KeyboardFocus> {
        let active = self.current_output().map(|o| o.name());
        active
            .as_deref()
            .and_then(|n| self.lock.surface(n))
            .or_else(|| self.lock.surfaces.values().find(|s| s.alive()))
            .map(|s| s.wl_surface().clone().into())
    }

    fn focus_lock_surface(&mut self) {
        let target = self.lock_focus();
        if let Some(keyboard) = self.seat.get_keyboard() {
            if keyboard.current_focus() != target {
                keyboard.set_focus(self, target, SERIAL_COUNTER.next_serial());
            }
        }
    }

    /// Size a lock surface to its output.
    fn configure_lock_surface(&self, surface: &LockSurface, output: &Output) {
        let Some(geo) = self.space.output_geometry(output) else {
            return;
        };
        let size = (geo.size.w.max(1) as u32, geo.size.h.max(1) as u32);
        surface.with_pending_state(|state| state.size = Some(size.into()));
    }

    /// Outputs changed size or appeared: tell the lock surfaces.
    pub fn reconfigure_lock_surfaces(&mut self) {
        for output in self.outputs() {
            if let Some(surface) = self.lock.surface(&output.name()).cloned() {
                self.configure_lock_surface(&surface, &output);
                surface.send_configure();
            }
        }
    }

    /// A commit on a lock surface: show it.
    pub fn lock_surface_committed(&mut self, surface: &WlSurface) -> bool {
        let output = self
            .lock
            .surfaces
            .iter()
            .find(|(_, s)| s.wl_surface() == surface)
            .map(|(name, _)| name.clone());
        let Some(name) = output else {
            return false;
        };
        if let Some(o) = self.output_by_name(&name) {
            crate::backend::queue_redraw(self, &o);
        }
        self.focus_lock_surface();
        true
    }
}

impl SessionLockHandler for Comp {
    fn lock_state(&mut self) -> &mut SessionLockManagerState {
        &mut self.session_lock_state
    }

    fn lock(&mut self, confirmation: SessionLocker) {
        self.check_lock_client();
        if self.lock.phase.decide(self.lock.holder_alive()) == Decision::Refuse {
            info!("lock request refused: the session is already locked");
            // Dropping the locker tells the client that it did not get the lock.
            return;
        }
        let was = self.lock.phase;
        info!(from = ?was, "locking the session");
        self.lock.holder = Some(confirmation.ext_session_lock().clone());
        self.lock.locker = Some(confirmation);
        self.lock.phase = Phase::Locking;
        self.lock.shown.clear();
        self.lock.surfaces.clear();
        // Nothing of the desktop may react any more.
        self.cancel_selection();
        self.drag = None;
        self.drop_preview = None;
        self.focus_lock_surface();
        if self.space.outputs().next().is_none() {
            self.confirm_lock();
        }
        crate::backend::queue_redraw_all(self);
    }

    fn unlock(&mut self) {
        info!("session unlocked");
        self.lock = Lock::default();
        self.ipc_broadcast(Event::Unlocked);
        self.apply_keyboard_focus();
        crate::backend::queue_redraw_all(self);
        self.on_unlocked();
    }

    fn new_surface(&mut self, surface: LockSurface, wl_output: WlOutput) {
        let Some(output) = Output::from_resource(&wl_output) else {
            return;
        };
        // Surfaces of a client that did not get the lock are not shown.
        let ours = self
            .lock
            .holder
            .as_ref()
            .is_some_and(|h| h == surface.ext_session_lock());
        if !ours {
            return;
        }
        self.configure_lock_surface(&surface, &output);
        self.lock.surfaces.insert(output.name(), surface);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_decided_by_phase_and_holder() {
        assert_eq!(Phase::Unlocked.decide(false), Decision::Accept);
        assert_eq!(Phase::Locked.decide(true), Decision::Refuse);
        assert_eq!(Phase::Locking.decide(true), Decision::Refuse);
        // A crashed lock program may be replaced.
        assert_eq!(Phase::Locked.decide(false), Decision::Accept);
        assert_eq!(Phase::Abandoned.decide(false), Decision::Accept);
    }

    #[test]
    fn only_unlocked_shows_the_desktop() {
        assert!(!Phase::Unlocked.hides_desktop());
        for p in [Phase::Locking, Phase::Locked, Phase::Abandoned] {
            assert!(p.hides_desktop());
        }
    }
}
