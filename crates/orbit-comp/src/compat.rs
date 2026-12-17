// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Small protocols that programs from other desktops look for. Each one is
//! a global with little behaviour of its own; programs do without most of
//! them, but then pinch zoom, clipboard managers, virtual machines or the
//! frames of older toolkits do not work as they do elsewhere.

use smithay::input::SeatHandler;
use smithay::reexports::wayland_protocols_misc::server_decoration::server::org_kde_kwin_server_decoration::{
    Mode as KdeMode, OrgKdeKwinServerDecoration,
};
use smithay::reexports::wayland_protocols_misc::server_decoration::server::org_kde_kwin_server_decoration_manager::Mode as KdeDefault;
use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::XdgToplevel;
use smithay::reexports::wayland_server::protocol::wl_pointer::WlPointer;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{DisplayHandle, WEnum};
use smithay::utils::{Logical, Point, Serial};
use smithay::wayland::compositor::with_states;
use smithay::wayland::keyboard_shortcuts_inhibit::{
    KeyboardShortcutsInhibitHandler, KeyboardShortcutsInhibitState, KeyboardShortcutsInhibitor,
    KeyboardShortcutsInhibitorSeat,
};
use smithay::wayland::pointer_warp::{PointerWarpHandler, PointerWarpManager};
use smithay::wayland::security_context::{
    SecurityContext, SecurityContextHandler, SecurityContextListenerSource, SecurityContextState,
};
use smithay::wayland::selection::primary_selection::PrimarySelectionState;
use smithay::wayland::selection::{ext_data_control, wlr_data_control};
use smithay::wayland::shell::kde::decoration::{KdeDecorationHandler, KdeDecorationState};
use smithay::wayland::shell::xdg::dialog::{XdgDialogHandler, XdgDialogState};
use smithay::wayland::xdg_toplevel_tag::{XdgToplevelTagHandler, XdgToplevelTagManager};
use smithay::wayland::xwayland_keyboard_grab::{
    XWaylandKeyboardGrabHandler, XWaylandKeyboardGrabState,
};

use crate::focus::KeyboardFocus;
use crate::input::Under;
use crate::state::{ClientState, Comp};

pub struct Compat {
    ext_data_control: ext_data_control::DataControlState,
    wlr_data_control: wlr_data_control::DataControlState,
    kde_decoration: KdeDecorationState,
    shortcuts_inhibit: KeyboardShortcutsInhibitState,
}

impl Compat {
    /// Announces the protocols. The globals live as long as the display, so
    /// states that are only a handle to their global are not kept.
    pub fn new(dh: &DisplayHandle, primary: &PrimarySelectionState) -> Self {
        smithay::wayland::single_pixel_buffer::SinglePixelBufferState::new::<Comp>(dh);
        smithay::wayland::pointer_gestures::PointerGesturesState::new::<Comp>(dh);
        smithay::wayland::tablet_manager::TabletManagerState::new::<Comp>(dh);
        smithay::wayland::content_type::ContentTypeState::new::<Comp>(dh);
        smithay::wayland::alpha_modifier::AlphaModifierState::new::<Comp>(dh);
        smithay::wayland::fixes::FixesState::new::<Comp>(dh);
        XdgDialogState::new::<Comp>(dh);
        XdgToplevelTagManager::new::<Comp>(dh);
        PointerWarpManager::new::<Comp>(dh);
        Comp::announce_colours(dh);
        smithay::wayland::xdg_system_bell::XdgSystemBellState::new::<Comp>(dh);
        XWaylandKeyboardGrabState::new::<Comp>(dh);
        SecurityContextState::new::<Comp, _>(dh, crate::capture::trusted);
        Self {
            ext_data_control: ext_data_control::DataControlState::new::<Comp, _>(
                dh,
                Some(primary),
                crate::capture::trusted,
            ),
            wlr_data_control: wlr_data_control::DataControlState::new::<Comp, _>(
                dh,
                Some(primary),
                crate::capture::trusted,
            ),
            kde_decoration: KdeDecorationState::new::<Comp>(dh, KdeDefault::Server),
            shortcuts_inhibit: KeyboardShortcutsInhibitState::new::<Comp>(dh),
        }
    }
}

impl ext_data_control::DataControlHandler for Comp {
    fn data_control_state(&mut self) -> &mut ext_data_control::DataControlState {
        &mut self.compat.ext_data_control
    }
}

impl wlr_data_control::DataControlHandler for Comp {
    fn data_control_state(&mut self) -> &mut wlr_data_control::DataControlState {
        &mut self.compat.wlr_data_control
    }
}

impl SecurityContextHandler for Comp {
    fn context_created(&mut self, source: SecurityContextListenerSource, context: SecurityContext) {
        let added = self.lh.insert_source(source, |stream, _, comp| {
            let data = ClientState {
                sandboxed: true,
                ..ClientState::default()
            };
            if let Err(e) = comp.dh.insert_client(stream, std::sync::Arc::new(data)) {
                tracing::warn!("cannot add a client from a sandbox: {e}");
            }
        });
        match added {
            Ok(_) => tracing::debug!(app = ?context.app_id, "sandbox connected"),
            Err(e) => tracing::warn!("cannot listen for a sandbox: {e}"),
        }
    }
}

impl XdgDialogHandler for Comp {}

/// The X11 window a dialog of the portal belongs to.
#[derive(Default)]
struct X11Parent(std::sync::atomic::AtomicU32);

pub fn x11_parent(surface: &WlSurface) -> Option<u32> {
    with_states(surface, |states| {
        let parent = states.data_map.get::<X11Parent>()?;
        match parent.0.load(std::sync::atomic::Ordering::Relaxed) {
            0 => None,
            id => Some(id),
        }
    })
}

impl XdgToplevelTagHandler for Comp {
    /// The dialogs of the desktop name the X11 window they belong to with
    /// a tag; xdg-foreign only knows Wayland windows.
    fn set_tag(&mut self, toplevel: XdgToplevel, tag: String) {
        let id = tag
            .strip_prefix("x11-parent:")
            .and_then(|id| u32::from_str_radix(id, 16).ok());
        let surface = self
            .xdg_shell_state
            .get_toplevel(&toplevel)
            .map(|t| t.wl_surface().clone());
        let (Some(id), Some(surface)) = (id, surface) else {
            return;
        };
        with_states(&surface, |states| {
            states
                .data_map
                .get_or_insert_threadsafe(X11Parent::default)
                .0
                .store(id, std::sync::atomic::Ordering::Relaxed);
        });
        self.keep_over_parent(&surface);
    }
}

/// What a client chose through the decoration protocol of KDE, which older
/// toolkits (GTK 3, Qt 5) use instead of xdg-decoration.
#[derive(Default)]
struct KdeFrame(std::sync::atomic::AtomicBool);

/// The client leaves the frame to the desktop.
pub fn kde_server_frame(surface: &WlSurface) -> bool {
    with_states(surface, |states| {
        states
            .data_map
            .get::<KdeFrame>()
            .is_some_and(|f| f.0.load(std::sync::atomic::Ordering::Relaxed))
    })
}

impl Comp {
    fn set_kde_frame(&mut self, surface: &WlSurface, server: bool) {
        with_states(surface, |states| {
            states
                .data_map
                .get_or_insert_threadsafe(KdeFrame::default)
                .0
                .store(server, std::sync::atomic::Ordering::Relaxed);
        });
        let output = self
            .window_for_surface(surface)
            .and_then(|id| self.windows.get(&id))
            .map(|i| i.output.clone());
        if let Some(output) = output {
            self.relayout(&output);
        }
    }

    /// The focused window takes all shortcuts for itself, as virtual
    /// machines and remote desktops do.
    pub fn shortcuts_inhibited(&self) -> bool {
        self.seat
            .get_keyboard()
            .and_then(|k| k.current_focus())
            .and_then(|f| {
                self.seat
                    .keyboard_shortcuts_inhibitor_for_surface(f.surface())
            })
            .is_some_and(|i| i.is_active())
    }
}

impl KdeDecorationHandler for Comp {
    fn kde_decoration_state(&self) -> &KdeDecorationState {
        &self.compat.kde_decoration
    }

    fn new_decoration(&mut self, surface: &WlSurface, decoration: &OrgKdeKwinServerDecoration) {
        decoration.mode(KdeMode::Server);
        self.set_kde_frame(surface, true);
    }

    fn request_mode(
        &mut self,
        surface: &WlSurface,
        decoration: &OrgKdeKwinServerDecoration,
        mode: WEnum<KdeMode>,
    ) {
        let WEnum::Value(mode) = mode else {
            return;
        };
        let server = mode == KdeMode::Server;
        if kde_server_frame(surface) != server {
            decoration.mode(mode);
            self.set_kde_frame(surface, server);
        }
    }

    fn release(&mut self, _decoration: &OrgKdeKwinServerDecoration, surface: &WlSurface) {
        self.set_kde_frame(surface, false);
    }
}

impl KeyboardShortcutsInhibitHandler for Comp {
    fn keyboard_shortcuts_inhibit_state(&mut self) -> &mut KeyboardShortcutsInhibitState {
        &mut self.compat.shortcuts_inhibit
    }

    fn new_inhibitor(&mut self, inhibitor: KeyboardShortcutsInhibitor) {
        // It only counts while its window has the keyboard, and a click
        // elsewhere or another text console always gets out.
        inhibitor.activate();
    }
}

impl XWaylandKeyboardGrabHandler for Comp {
    fn keyboard_focus_for_xsurface(
        &self,
        surface: &WlSurface,
    ) -> Option<<Self as SeatHandler>::KeyboardFocus> {
        if self.lock.is_locked() {
            return None;
        }
        let id = self.window_for_surface(surface)?;
        KeyboardFocus::of_window(&self.windows.get(&id)?.window)
    }
}

impl smithay::wayland::xdg_system_bell::XdgSystemBellHandler for Comp {
    fn ring(&mut self, _surface: Option<WlSurface>) {
        self.bell();
    }
}

impl PointerWarpHandler for Comp {
    fn warp_pointer(
        &mut self,
        surface: WlSurface,
        _pointer: WlPointer,
        pos: Point<f64, Logical>,
        _serial: Serial,
    ) {
        // Only the window the pointer is in may move it, and only within
        // itself.
        let Under::Surface(current, origin) = self.under(self.pointer_location()) else {
            return;
        };
        let target = origin + pos;
        if current == surface && matches!(self.under(target), Under::Surface(s, _) if s == surface)
        {
            self.pointer_moved(target, smithay::backend::input::InputTime::now());
        }
    }
}
