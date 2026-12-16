// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! XWayland: X11 applications as normal windows.
//!
//! Managed X11 windows go through the same layout as Wayland windows.
//! Override-redirect windows (menus, tooltips) keep their own position and
//! are drawn above everything else.

use std::process::Stdio;

use smithay::desktop::Window;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Rectangle};
use smithay::wayland::selection::SelectionTarget;
use smithay::wayland::xwayland_shell::{XWaylandShellHandler, XWaylandShellState};
use smithay::xwayland::xwm::{Reorder, ResizeEdge, XwmId};
use smithay::xwayland::{
    X11Surface, X11Wm, XWayland, XWaylandClientData, XWaylandEvent, XwmHandler,
};
use tracing::{info, warn};

use crate::config::X11Scaling;
use crate::drag::Edges;
use crate::focus::KeyboardFocus;
use crate::state::{Comp, WinId};

impl Comp {
    /// Start XWayland in the background; X11 apps get `DISPLAY` once it is
    /// ready.
    pub fn start_xwayland(&mut self) {
        let spawned = XWayland::spawn(
            &self.dh,
            None,
            std::iter::empty::<(String, String)>(),
            std::iter::empty::<String>(),
            true,
            Stdio::null(),
            Stdio::null(),
            |_| (),
        );
        let (xwayland, client) = match spawned {
            Ok(v) => v,
            Err(e) => {
                warn!("XWayland not available: {e}");
                return;
            }
        };
        let dh = self.dh.clone();
        let inserted = self
            .lh
            .insert_source(xwayland, move |event, _, comp| match event {
                XWaylandEvent::Ready {
                    x11_socket,
                    display_number,
                } => match X11Wm::start_wm(comp.lh.clone(), &dh, x11_socket, client.clone()) {
                    Ok(wm) => {
                        info!(display = display_number, "XWayland ready");
                        comp.xwm = Some(wm);
                        comp.x_display = Some(display_number);
                        comp.xwayland_client = Some(client.clone());
                        comp.update_x11_scale();
                        crate::xsettings::XSettings::start(comp, display_number);
                    }
                    Err(e) => warn!("cannot start the X11 window manager: {e}"),
                },
                XWaylandEvent::Error => warn!("XWayland failed to start"),
            });
        if let Err(e) = inserted {
            warn!("cannot watch XWayland: {e}");
        }
    }

    /// X11 has no fractional scales. Its programs get the pixels of the
    /// most finely drawn screen as their desktop and are told how large to
    /// draw; on coarser screens the picture is made smaller.
    pub fn update_x11_scale(&mut self) {
        let finest = self
            .space
            .outputs()
            .map(|o| o.current_scale().fractional_scale())
            .fold(1.0, f64::max);
        let scale = match self.config.x11.scaling {
            X11Scaling::Sharp => finest,
            X11Scaling::Enlarge => 1.0,
        };
        let Some(data) = self
            .xwayland_client
            .as_ref()
            .and_then(|c| c.get_data::<XWaylandClientData>())
        else {
            return;
        };
        if scale == self.x11_scale {
            return;
        }
        data.compositor_state.set_client_scale(scale);
        self.x11_scale = scale;
        info!(scale, "scale for X11 programs");
        // XWayland hears about the screens in its new pixels, and every
        // window gets its size in them.
        for output in self.outputs() {
            output.change_current_state(None, None, None, None);
        }
        for info in self.windows.values_mut().filter(|i| i.window.is_x11()) {
            info.last_sent = None;
        }
        self.refresh_xsettings();
        self.relayout_all();
    }

    fn window_for_x11(&self, surface: &X11Surface) -> Option<WinId> {
        self.windows.iter().find_map(|(id, info)| {
            matches!(info.window.x11_surface(), Some(x) if x == surface).then_some(*id)
        })
    }

    fn set_x11_above(&mut self, window: &X11Surface, on: bool) {
        if let Some(id) = self.window_for_x11(window) {
            self.set_keep_above(id, on);
            let _ = window.set_above(on);
        }
    }

    fn forget_x11(&mut self, window: &X11Surface) {
        self.x11_overrides
            .retain(|w| w.x11_surface() != Some(window));
        if let Some(id) = self.window_for_x11(window) {
            crate::backend::snapshot_closing(self, id);
            self.remove_window(id);
        }
        self.redraw_pointer_outputs();
        let outputs = self.outputs();
        for o in outputs {
            crate::backend::queue_redraw(self, &o);
        }
    }
}

impl XWaylandShellHandler for Comp {
    fn xwayland_shell_state(&mut self) -> &mut XWaylandShellState {
        &mut self.xwayland_shell_state
    }

    fn surface_associated(&mut self, _xwm: XwmId, _surface: WlSurface, window: X11Surface) {
        // Keyboard focus may have been waiting for the Wayland surface.
        if let Some(id) = self.window_for_x11(&window) {
            if self.focused == Some(id) {
                self.focus_window(Some(id));
            }
        }
    }
}

impl XwmHandler for Comp {
    fn xwm_state(&mut self, _xwm: XwmId) -> &mut X11Wm {
        match self.xwm.as_mut() {
            Some(wm) => wm,
            // Smithay only calls the handler from events of a running window
            // manager, which is stored before its first event arrives.
            None => unreachable!("X11 event without a window manager"),
        }
    }

    fn new_window(&mut self, _xwm: XwmId, _window: X11Surface) {}

    fn new_override_redirect_window(&mut self, _xwm: XwmId, _window: X11Surface) {}

    fn map_window_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Err(e) = window.set_mapped(true) {
            warn!("cannot map X11 window: {e}");
            return;
        }
        if self.window_for_x11(&window).is_none() {
            self.add_window(Window::new_x11_window(window));
        }
    }

    fn mapped_override_redirect_window(&mut self, _xwm: XwmId, window: X11Surface) {
        // The X server's position (root coordinates, which are the global
        // logical coordinates here). `geometry()` only knows the size and
        // put every menu and tooltip at the top left corner.
        let loc = window.last_configure().loc;
        let w = Window::new_x11_window(window);
        self.space.map_element(w.clone(), loc, false);
        self.x11_overrides.push(w);
        let outputs = self.outputs();
        for o in outputs {
            crate::backend::queue_redraw(self, &o);
        }
    }

    fn unmapped_window(&mut self, _xwm: XwmId, window: X11Surface) {
        if !window.is_override_redirect() {
            let _ = window.set_mapped(false);
        }
        self.forget_x11(&window);
    }

    fn destroyed_window(&mut self, _xwm: XwmId, window: X11Surface) {
        self.forget_x11(&window);
    }

    fn configure_request(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        x: Option<i32>,
        y: Option<i32>,
        w: Option<u32>,
        h: Option<u32>,
        _reorder: Option<Reorder>,
    ) {
        match self.window_for_x11(&window) {
            // Managed windows may change their size, as splash screens,
            // installers and old toolkits do; the place stays with the
            // layout.
            Some(id) => {
                let geo = window.geometry().size;
                let size = (w.map_or(geo.w, |w| w as i32), h.map_or(geo.h, |h| h as i32));
                self.resize_floating(id, size);
                let output = self.windows.get(&id).map(|i| i.output.clone());
                if let Some(output) = output {
                    self.relayout(&output);
                }
            }
            None => {
                let mut geo = window.geometry();
                if let Some(x) = x {
                    geo.loc.x = x;
                }
                if let Some(y) = y {
                    geo.loc.y = y;
                }
                if let Some(w) = w {
                    geo.size.w = w as i32;
                }
                if let Some(h) = h {
                    geo.size.h = h as i32;
                }
                let _ = window.configure(geo);
            }
        }
    }

    fn configure_notify(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        geometry: Rectangle<i32, Logical>,
        _above: Option<u32>,
    ) {
        if let Some(w) = self
            .x11_overrides
            .iter()
            .find(|w| w.x11_surface() == Some(&window))
            .cloned()
        {
            self.space.map_element(w, geometry.loc, false);
            let outputs = self.outputs();
            for o in outputs {
                crate::backend::queue_redraw(self, &o);
            }
        }
    }

    fn resize_request(&mut self, _xwm: XwmId, window: X11Surface, _button: u32, edge: ResizeEdge) {
        if let Some(id) = self.window_for_x11(&window) {
            let edges = match edge {
                ResizeEdge::Top => Edges {
                    top: true,
                    ..Edges::default()
                },
                ResizeEdge::Bottom => Edges {
                    bottom: true,
                    ..Edges::default()
                },
                ResizeEdge::Left => Edges {
                    left: true,
                    ..Edges::default()
                },
                ResizeEdge::Right => Edges {
                    right: true,
                    ..Edges::default()
                },
                ResizeEdge::TopLeft => Edges {
                    top: true,
                    left: true,
                    ..Edges::default()
                },
                ResizeEdge::TopRight => Edges {
                    top: true,
                    right: true,
                    ..Edges::default()
                },
                ResizeEdge::BottomLeft => Edges {
                    bottom: true,
                    left: true,
                    ..Edges::default()
                },
                ResizeEdge::BottomRight => Edges {
                    bottom: true,
                    right: true,
                    ..Edges::default()
                },
            };
            let pos = self.pointer_location();
            self.start_resize(id, edges, pos);
        }
    }

    fn move_request(&mut self, _xwm: XwmId, window: X11Surface, _button: u32) {
        if let Some(id) = self.window_for_x11(&window) {
            let pos = self.pointer_location();
            self.start_move(id, pos, true);
        }
    }

    fn maximize_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(id) = self.window_for_x11(&window) {
            self.set_maximized(id, true);
        }
    }

    fn unmaximize_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(id) = self.window_for_x11(&window) {
            self.set_maximized(id, false);
        }
    }

    fn fullscreen_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(id) = self.window_for_x11(&window) {
            self.set_fullscreen(id, true);
        }
    }

    fn unfullscreen_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(id) = self.window_for_x11(&window) {
            self.set_fullscreen(id, false);
        }
    }

    fn minimize_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(id) = self.window_for_x11(&window) {
            self.minimize(id);
        }
    }

    fn unminimize_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(id) = self.window_for_x11(&window) {
            self.activate(id);
        }
    }

    fn above_request(&mut self, _xwm: XwmId, window: X11Surface) {
        self.set_x11_above(&window, true);
    }

    fn unabove_request(&mut self, _xwm: XwmId, window: X11Surface) {
        self.set_x11_above(&window, false);
    }

    fn demands_attention_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(id) = self.window_for_x11(&window) {
            self.ask_for_attention(id);
        }
    }

    /// Programs bring themselves to the front, for example when a second
    /// start hands over to the one that runs. From another X11 program that
    /// is part of the same work; over anything else it only asks.
    fn active_window_request(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        _timestamp: u32,
        _currently_active_window: Option<X11Surface>,
    ) {
        let Some(id) = self.window_for_x11(&window) else {
            return;
        };
        let welcome = self
            .focused
            .and_then(|f| self.windows.get(&f))
            .is_none_or(|i| i.window.x11_surface().is_some());
        if welcome && !self.lock.is_locked() {
            self.activate(id);
        } else {
            self.ask_for_attention(id);
        }
    }

    fn allow_selection_access(&mut self, _xwm: XwmId, _selection: SelectionTarget) -> bool {
        // Only the X11 program with the keyboard may read the selection,
        // like on Wayland, where only the focused client gets offers.
        let focus = self.seat.get_keyboard().and_then(|k| k.current_focus());
        matches!(focus, Some(KeyboardFocus::X11(..)))
    }

    fn send_selection(
        &mut self,
        _xwm: XwmId,
        selection: SelectionTarget,
        mime_type: String,
        fd: std::os::fd::OwnedFd,
    ) {
        // An X11 program reads what a Wayland client (or the compositor)
        // offers.
        let result = match selection {
            SelectionTarget::Clipboard => {
                if matches!(
                    smithay::wayland::selection::data_device::current_data_device_selection_userdata(&self.seat).as_deref(),
                    Some(crate::screenshot::ClipboardData::Png(_))
                ) {
                    let data = smithay::wayland::selection::data_device::current_data_device_selection_userdata(&self.seat).map(|d| d.clone());
                    if let Some(data) = data {
                        self.send_clipboard(&mime_type, fd, &data);
                    }
                    return;
                }
                smithay::wayland::selection::data_device::request_data_device_client_selection(
                    &self.seat, mime_type, fd,
                )
                .map_err(|e| e.to_string())
            }
            SelectionTarget::Primary => {
                smithay::wayland::selection::primary_selection::request_primary_client_selection(
                    &self.seat, mime_type, fd,
                )
                .map_err(|e| e.to_string())
            }
        };
        if let Err(e) = result {
            warn!("cannot pass the selection to X11: {e}");
        }
    }

    fn new_selection(&mut self, _xwm: XwmId, selection: SelectionTarget, mime_types: Vec<String>) {
        // An X11 program owns the selection: offer it to Wayland clients.
        match selection {
            SelectionTarget::Clipboard => {
                smithay::wayland::selection::data_device::set_data_device_selection(
                    &self.dh,
                    &self.seat,
                    mime_types,
                    crate::screenshot::ClipboardData::X11,
                )
            }
            SelectionTarget::Primary => {
                smithay::wayland::selection::primary_selection::set_primary_selection(
                    &self.dh,
                    &self.seat,
                    mime_types,
                    crate::screenshot::ClipboardData::X11,
                )
            }
        }
    }

    fn cleared_selection(&mut self, _xwm: XwmId, selection: SelectionTarget) {
        match selection {
            SelectionTarget::Clipboard => {
                let ours = matches!(
                    smithay::wayland::selection::data_device::current_data_device_selection_userdata(&self.seat).as_deref(),
                    Some(crate::screenshot::ClipboardData::X11)
                );
                if ours {
                    smithay::wayland::selection::data_device::clear_data_device_selection(
                        &self.dh, &self.seat,
                    );
                }
            }
            SelectionTarget::Primary => {
                let ours = matches!(
                    smithay::wayland::selection::primary_selection::current_primary_selection_userdata(&self.seat).as_deref(),
                    Some(crate::screenshot::ClipboardData::X11)
                );
                if ours {
                    smithay::wayland::selection::primary_selection::clear_primary_selection(
                        &self.dh, &self.seat,
                    );
                }
            }
        }
    }
}
