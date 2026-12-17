// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! One interface over Wayland (xdg-shell) and X11 (XWayland) windows.

use smithay::desktop::{Window, WindowSurface};
use smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode as DecoMode;
use smithay::reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State as XdgState;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Rectangle, Size};
use smithay::wayland::compositor::with_states;
use smithay::wayland::shell::xdg::{SurfaceCachedState, XdgToplevelSurfaceData};

use crate::layout::Rect;

/// States sent to a window with its size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Configure {
    pub activated: bool,
    pub fullscreen: bool,
    pub maximized: bool,
    pub tiled: bool,
}

pub trait WindowExt {
    fn close(&self);
    fn surface(&self) -> Option<WlSurface>;
    /// Title and app id (X11: WM_CLASS).
    fn title_and_app(&self) -> (String, String);
    /// The window wants the compositor to draw its frame.
    fn wants_ssd(&self) -> bool;
    fn is_x11(&self) -> bool;
    /// Dialogs and other transient windows float.
    fn is_transient(&self) -> bool;
    /// Smallest and largest size of the content; 0 means no limit.
    fn size_limits(&self) -> (Size<i32, Logical>, Size<i32, Logical>);
    /// The window has one size only.
    fn is_fixed_size(&self) -> bool {
        let (min, max) = self.size_limits();
        min == max && max.w > 0 && max.h > 0
    }
    /// Send position (X11 needs it), size and states. `size: None` lets
    /// the client choose.
    fn configure(
        &self,
        client: Rect,
        size_from_layout: bool,
        bounds: (i32, i32),
        states: Configure,
    );
    fn initial_configure_sent(&self) -> bool;
    fn send_initial_configure(&self);
    fn urgent(&self) -> bool;
}

impl WindowExt for Window {
    fn close(&self) {
        match self.underlying_surface() {
            WindowSurface::Wayland(t) => t.send_close(),
            WindowSurface::X11(x) => {
                let _ = x.close();
            }
        }
    }

    fn surface(&self) -> Option<WlSurface> {
        match self.underlying_surface() {
            WindowSurface::Wayland(t) => Some(t.wl_surface().clone()),
            WindowSurface::X11(x) => x.wl_surface(),
        }
    }

    fn title_and_app(&self) -> (String, String) {
        match self.underlying_surface() {
            WindowSurface::Wayland(t) => with_states(t.wl_surface(), |states| {
                states
                    .data_map
                    .get::<XdgToplevelSurfaceData>()
                    .and_then(|d| d.lock().ok())
                    .map(|a| {
                        (
                            a.title.clone().unwrap_or_default(),
                            a.app_id.clone().unwrap_or_default(),
                        )
                    })
                    .unwrap_or_default()
            }),
            WindowSurface::X11(x) => (x.title(), x.class()),
        }
    }

    fn wants_ssd(&self) -> bool {
        match self.underlying_surface() {
            WindowSurface::Wayland(t) => match t.with_pending_state(|s| s.decoration_mode) {
                Some(mode) => mode == DecoMode::ServerSide,
                None => crate::compat::kde_server_frame(t.wl_surface()),
            },
            // X11 clients that do not ask for "no decorations" get a frame.
            WindowSurface::X11(x) => !x.is_decorated(),
        }
    }

    fn is_x11(&self) -> bool {
        matches!(self.underlying_surface(), WindowSurface::X11(_))
    }

    fn is_transient(&self) -> bool {
        match self.underlying_surface() {
            WindowSurface::Wayland(t) => t.parent().is_some(),
            WindowSurface::X11(x) => x.is_transient_for().is_some() || x.is_modal(),
        }
    }

    fn size_limits(&self) -> (Size<i32, Logical>, Size<i32, Logical>) {
        match self.underlying_surface() {
            WindowSurface::Wayland(t) => with_states(t.wl_surface(), |states| {
                let mut cached = states.cached_state.get::<SurfaceCachedState>();
                let now = cached.current();
                (now.min_size, now.max_size)
            }),
            WindowSurface::X11(x) => (
                x.min_size().unwrap_or_default(),
                x.max_size().unwrap_or_default(),
            ),
        }
    }

    fn configure(
        &self,
        client: Rect,
        size_from_layout: bool,
        bounds: (i32, i32),
        states: Configure,
    ) {
        match self.underlying_surface() {
            WindowSurface::Wayland(t) => {
                t.with_pending_state(|state| {
                    state.size =
                        size_from_layout.then(|| (client.w.max(1), client.h.max(1)).into());
                    state.bounds = Some(bounds.into());
                    for (flag, on) in [
                        (XdgState::Activated, states.activated),
                        (XdgState::Fullscreen, states.fullscreen),
                        (XdgState::Maximized, states.maximized),
                        (XdgState::TiledLeft, states.tiled),
                        (XdgState::TiledRight, states.tiled),
                        (XdgState::TiledTop, states.tiled),
                        (XdgState::TiledBottom, states.tiled),
                    ] {
                        if on {
                            state.states.set(flag);
                        } else {
                            state.states.unset(flag);
                        }
                    }
                });
                if t.is_initial_configure_sent() {
                    t.send_pending_configure();
                }
            }
            WindowSurface::X11(x) => {
                let geo = x.geometry();
                let size = if size_from_layout {
                    (client.w.max(1), client.h.max(1))
                } else {
                    (geo.size.w.max(1), geo.size.h.max(1))
                };
                let _ = x.set_activated(states.activated);
                let _ = x.set_fullscreen(states.fullscreen);
                let _ = x.set_maximized(states.maximized);
                let _ = x.configure(Rectangle::new((client.x, client.y).into(), size.into()));
            }
        }
    }

    fn initial_configure_sent(&self) -> bool {
        match self.underlying_surface() {
            WindowSurface::Wayland(t) => t.is_initial_configure_sent(),
            WindowSurface::X11(_) => true,
        }
    }

    fn send_initial_configure(&self) {
        if let WindowSurface::Wayland(t) = self.underlying_surface() {
            if !t.is_initial_configure_sent() {
                t.send_configure();
            }
        }
    }

    fn urgent(&self) -> bool {
        match self.underlying_surface() {
            WindowSurface::Wayland(_) => false,
            WindowSurface::X11(x) => x.demands_attention(),
        }
    }
}
