// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Protocol event handlers. They turn compositor events into kit events
//! and window state; rendering and callbacks wait for the end of the batch.

use smithay_client_toolkit::reexports::protocols::xdg::toplevel_tag::v1::client::xdg_toplevel_tag_manager_v1::XdgToplevelTagManagerV1;
use smithay_client_toolkit::reexports::protocols::xdg::foreign::zv2::client::zxdg_imported_v2::ZxdgImportedV2;
use smithay_client_toolkit::reexports::protocols::xdg::foreign::zv2::client::zxdg_importer_v2::ZxdgImporterV2;
use std::num::NonZeroU32;
use std::time::Instant;

use smithay_client_toolkit::activation::{ActivationHandler, RequestData};
use smithay_client_toolkit::compositor::CompositorHandler;
use smithay_client_toolkit::data_device_manager::data_device::DataDevice;
use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::primary_selection::device::PrimarySelectionDevice;
use smithay_client_toolkit::reexports::client::protocol::wl_keyboard::WlKeyboard;
use smithay_client_toolkit::reexports::client::protocol::wl_output::{Transform, WlOutput};
use smithay_client_toolkit::reexports::client::protocol::wl_pointer::WlPointer;
use smithay_client_toolkit::reexports::client::protocol::wl_seat::WlSeat;
use smithay_client_toolkit::reexports::client::protocol::wl_surface::WlSurface;
use smithay_client_toolkit::reexports::client::protocol::wl_touch::WlTouch;
use smithay_client_toolkit::reexports::client::{Connection, Proxy, QueueHandle};
use smithay_client_toolkit::reexports::protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1;
use smithay_client_toolkit::reexports::protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::{self, WpFractionalScaleV1};
use smithay_client_toolkit::reexports::protocols::wp::text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3;
use smithay_client_toolkit::reexports::protocols::wp::text_input::zv3::client::zwp_text_input_v3::{self, ZwpTextInputV3};
use smithay_client_toolkit::reexports::protocols::wp::viewporter::client::wp_viewport::WpViewport;
use smithay_client_toolkit::reexports::protocols::wp::viewporter::client::wp_viewporter::WpViewporter;
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{
    KeyEvent as XkbKeyEvent, KeyboardHandler, Keysym as XkbKeysym, Modifiers as XkbModifiers,
    RawModifiers,
};
use smithay_client_toolkit::seat::pointer::{
    CursorIcon, PointerEvent, PointerEventKind, PointerHandler, ThemeSpec, ThemedPointer,
};
use smithay_client_toolkit::seat::touch::TouchHandler;
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::session_lock::{
    SessionLock, SessionLockHandler, SessionLockSurface, SessionLockSurfaceConfigure,
};
use smithay_client_toolkit::shell::wlr_layer::{
    LayerShellHandler, LayerSurface, LayerSurfaceConfigure,
};
use smithay_client_toolkit::shell::xdg::popup::{Popup, PopupConfigure, PopupHandler};
use smithay_client_toolkit::shell::xdg::window::{
    Window as XdgWindow, WindowConfigure, WindowHandler,
};
use smithay_client_toolkit::reexports::csd_frame::WindowState;
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{delegate_dispatch2, delegate_registry, registry_handlers};

use super::input::{self, Crossing};
use super::popup::configured_origin;
use super::text_input::{Request, TextInput};
use super::{Runtime, Window};
use crate::event::{Event, KeyEvent, Modifiers};
use crate::geom::{Point, Rect};
use crate::widget::WidgetId;

delegate_registry!(Runtime);
delegate_dispatch2!(Runtime);

/// User data of objects without events worth handling.
pub(super) struct Ignore;

macro_rules! ignore_events {
    ($($proxy:ty),*) => {
        $(impl Dispatch2<$proxy, Runtime> for Ignore {
            fn event(
                &self,
                _: &mut Runtime,
                _: &$proxy,
                _: <$proxy as Proxy>::Event,
                _: &Connection,
                _: &QueueHandle<Runtime>,
            ) {
            }
        })*
    };
}

ignore_events!(
    super::ShortcutManager,
    super::ShortcutGuard,
    super::XdgSystemBellV1,
    super::video::WlSubcompositor,
    super::video::WlSubsurface,
    super::video::ZwpIdleInhibitorV1,
    super::video::ZwpIdleInhibitManagerV1,
    super::video::params::ZwpLinuxBufferParamsV1,
    WpViewporter,
    WpViewport,
    WpFractionalScaleManagerV1,
    ZwpTextInputManagerV3,
    ZxdgImporterV2,
    ZxdgImportedV2,
    XdgToplevelTagManagerV1
);

/// User data of the fractional scale object of a window.
pub(super) struct ScaleData;

impl Dispatch2<WpFractionalScaleV1, Runtime> for ScaleData {
    fn event(
        &self,
        rt: &mut Runtime,
        proxy: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &Connection,
        _: &QueueHandle<Runtime>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            let now = Instant::now();
            for e in rt.windows.iter_mut().filter_map(|s| s.entry.as_deref_mut()) {
                if e.canvas.fractional.as_ref() == Some(proxy) {
                    // The protocol sends the scale in 120ths.
                    e.app.handle(Event::Scale(scale as f32 / 120.0), now);
                }
            }
        }
    }
}

/// User data of the text input object of the seat.
pub(super) struct TextInputData;

impl Dispatch2<ZwpTextInputV3, Runtime> for TextInputData {
    fn event(
        &self,
        rt: &mut Runtime,
        _: &ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        _: &Connection,
        _: &QueueHandle<Runtime>,
    ) {
        let target = match &event {
            zwp_text_input_v3::Event::Enter { surface } => rt.locate(surface),
            _ => None,
        };
        let Some(seat) = &mut rt.seat else {
            return;
        };
        let events = match event {
            zwp_text_input_v3::Event::Enter { .. } => {
                seat.ime.enter();
                seat.ime_target = target;
                Vec::new()
            }
            zwp_text_input_v3::Event::Leave { .. } => seat.ime.leave(),
            zwp_text_input_v3::Event::PreeditString {
                text, cursor_begin, ..
            } => {
                seat.ime.preedit_string(text, cursor_begin);
                Vec::new()
            }
            zwp_text_input_v3::Event::CommitString { text } => {
                seat.ime.commit_string(text);
                Vec::new()
            }
            zwp_text_input_v3::Event::Done { .. } => seat.ime.done(),
            _ => Vec::new(),
        };
        let target = seat.ime_target;
        if seat.ime_target.is_some() && !seat.ime.focused() {
            seat.ime_target = None;
        }
        if let Some((w, _)) = target {
            for e in events {
                rt.deliver(w, Event::Ime(e));
            }
        }
    }
}

/// Input objects and focus of the seat. The kit serves the first seat;
/// a desktop has one.
pub(super) struct SeatInput {
    pub seat: WlSeat,
    keyboard: Option<WlKeyboard>,
    pointer: Option<ThemedPointer>,
    touch: Option<WlTouch>,
    pub data_device: Option<DataDevice>,
    pub primary_device: Option<PrimarySelectionDevice>,
    text_input: Option<ZwpTextInputV3>,
    ime: TextInput,
    ime_target: Option<(Window, Option<WidgetId>)>,
    /// Window with keyboard focus.
    kbd: Option<Window>,
    mods: Modifiers,
    pub pointer_focus: Option<(Window, Option<WidgetId>)>,
    /// Pointer position in window coordinates.
    pub pointer_pos: Point,
    cursor: Option<CursorIcon>,
    /// Serial of the last press or key, for grabs and selections.
    pub serial: Option<u32>,
    /// Surface and serial of the last button press, which a drag needs.
    pub press: Option<(Window, WlSurface, u32)>,
    touch_point: Option<(i32, Window, Option<WidgetId>, Point)>,
}

impl SeatInput {
    fn new(seat: WlSeat) -> Self {
        Self {
            seat,
            keyboard: None,
            pointer: None,
            touch: None,
            data_device: None,
            primary_device: None,
            text_input: None,
            ime: TextInput::default(),
            ime_target: None,
            kbd: None,
            mods: Modifiers::default(),
            pointer_focus: None,
            pointer_pos: Point::new(0.0, 0.0),
            cursor: None,
            serial: None,
            press: None,
            touch_point: None,
        }
    }

    /// A window closed: drop every reference to it.
    pub(super) fn forget(&mut self, w: Window) {
        if self.kbd == Some(w) {
            self.kbd = None;
        }
        if self.pointer_focus.is_some_and(|(f, _)| f == w) {
            self.pointer_focus = None;
        }
        if self.ime_target.is_some_and(|(f, _)| f == w) {
            self.ime_target = None;
        }
        if self.press.as_ref().is_some_and(|(f, _, _)| *f == w) {
            self.press = None;
        }
        if self.touch_point.is_some_and(|(_, f, _, _)| f == w) {
            self.touch_point = None;
        }
    }
}

impl Drop for SeatInput {
    fn drop(&mut self) {
        if let Some(k) = self.keyboard.take() {
            if k.version() >= 3 {
                k.release();
            }
        }
        if let Some(t) = self.touch.take() {
            if t.version() >= 3 {
                t.release();
            }
        }
        if let Some(t) = self.text_input.take() {
            t.destroy();
        }
    }
}

impl Runtime {
    pub(super) fn deliver(&mut self, w: Window, event: Event) {
        let now = Instant::now();
        if let Some(e) = self.entry_mut(w) {
            e.app.handle(event, now);
        }
    }

    /// Keys typed right after another program copied wait until the new
    /// clipboard contents arrived, so a quick Ctrl+V pastes the new text.
    fn deliver_key(&mut self, event: XkbKeyEvent, pressed: bool) {
        let now = Instant::now();
        let Some(seat) = &self.seat else {
            return;
        };
        let Some(w) = seat.kbd else {
            return;
        };
        let key = KeyEvent {
            evdev: Some(event.raw_code),
            keysym: input::keysym(event.keysym),
            text: if pressed {
                input::key_text(event.utf8)
            } else {
                None
            },
            mods: seat.mods,
            pressed,
        };
        if pressed {
            if let Some(e) = self.entry_mut(w) {
                e.blink.reset(now);
            }
        }
        if self.data.reading(now) || !self.held.is_empty() {
            self.held.push_back((w, Event::Key(key)));
        } else {
            self.deliver(w, Event::Key(key));
        }
    }

    /// Hand held keys on once the clipboard arrived or waiting took too
    /// long.
    pub(super) fn release_held(&mut self, now: Instant) {
        if self.held.is_empty() || self.data.reading(now) {
            return;
        }
        while let Some((w, event)) = self.held.pop_front() {
            if let Some(e) = self.entry_mut(w) {
                e.app.handle(event, now);
            }
        }
    }

    pub(super) fn update_cursor(&mut self) {
        let shape = self
            .seat
            .as_ref()
            .and_then(|s| s.pointer_focus)
            .and_then(|(w, _)| self.entry(w))
            .map(|e| e.app.cursor());
        let Some(shape) = shape else {
            return;
        };
        let icon = input::cursor_icon(shape);
        let hidden = self
            .seat
            .as_ref()
            .and_then(|s| s.pointer_focus)
            .is_some_and(|(w, p)| p.is_none() && self.g.video.hidden == Some(w));
        let Some(seat) = &mut self.seat else {
            return;
        };
        let Some(pointer) = &seat.pointer else {
            return;
        };
        if hidden {
            if seat.cursor.is_some() && pointer.hide_cursor().is_ok() {
                seat.cursor = None;
            }
            return;
        }
        if seat.cursor != Some(icon) && pointer.set_cursor(&self.conn, icon).is_ok() {
            seat.cursor = Some(icon);
        }
    }

    pub(super) fn sync_text_input(&mut self) {
        let target = self.seat.as_ref().and_then(|s| s.ime_target);
        let (wants, caret) = target
            .and_then(|(w, popup)| {
                let e = self.entry(w)?;
                let wants = e.active && e.app.wants_text_input();
                let origin = popup
                    .and_then(|id| e.popups.iter().find(|p| p.id == id))
                    .map_or((0.0, 0.0), |p| (p.rect.x - p.margin, p.rect.y - p.margin));
                let caret = e
                    .app
                    .ime_cursor()
                    .map(|r| Rect::new(r.x - origin.0, r.y - origin.1, r.w, r.h));
                Some((wants, caret))
            })
            .unwrap_or((false, None));
        let Some(seat) = &mut self.seat else {
            return;
        };
        let Some(ti) = &seat.text_input else {
            return;
        };
        for request in seat.ime.sync(wants, caret) {
            match request {
                Request::Enable => ti.enable(),
                Request::Disable => ti.disable(),
                Request::CursorRect(x, y, w, h) => ti.set_cursor_rectangle(x, y, w, h),
                Request::Commit => ti.commit(),
            }
        }
    }

    fn note_serial(&mut self, serial: u32) {
        if let Some(seat) = &mut self.seat {
            seat.serial = Some(serial);
        }
    }

    /// The surface a pointer event belongs to. A popup that closed under
    /// the pointer still counts as part of its window.
    fn pointer_target(
        &self,
        surface: &WlSurface,
        kind: &PointerEventKind,
    ) -> Option<(Window, Option<WidgetId>)> {
        self.locate(surface).or_else(|| match kind {
            PointerEventKind::Leave { .. } => self.seat.as_ref()?.pointer_focus,
            _ => None,
        })
    }
}

impl ProvidesRegistryState for Runtime {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.g.registry
    }

    registry_handlers![OutputState, SeatState];
}

impl ShmHandler for Runtime {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.g.shm
    }
}

impl CompositorHandler for Runtime {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &WlSurface,
        factor: i32,
    ) {
        let Some((w, None)) = self.locate(surface) else {
            return;
        };
        let now = Instant::now();
        if let Some(e) = self.entry_mut(w) {
            // Fractional scaling reports through its own object.
            if !e.fractional && factor != e.int_scale {
                e.int_scale = factor.max(1);
                e.app.handle(Event::Scale(e.int_scale as f32), now);
            }
        }
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: Transform,
    ) {
    }

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &WlSurface, _: u32) {
        for e in self
            .windows
            .iter_mut()
            .filter_map(|s| s.entry.as_deref_mut())
        {
            if &e.canvas.surface == surface {
                e.canvas.frame_pending = false;
                return;
            }
            if let Some(p) = e.popups.iter_mut().find(|p| &p.canvas.surface == surface) {
                p.canvas.frame_pending = false;
                return;
            }
        }
        self.data.frame_done(surface);
    }

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
        self.refresh_outputs();
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
        self.refresh_outputs();
    }
}

impl OutputHandler for Runtime {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.g.outputs
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {
        self.refresh_outputs();
    }

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {
        self.refresh_outputs();
    }

    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {
        self.refresh_outputs();
    }
}

impl SeatHandler for Runtime {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.g.seats
    }

    fn new_seat(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: WlSeat) {
        if self.seat.is_some() {
            return;
        }
        let mut input = SeatInput::new(seat.clone());
        input.data_device = self
            .g
            .data_manager
            .as_ref()
            .map(|m| m.get_data_device(qh, &seat));
        input.primary_device = self
            .g
            .primary_manager
            .as_ref()
            .map(|m| m.get_selection_device(qh, &seat));
        input.text_input = self
            .g
            .text_input
            .as_ref()
            .map(|m| m.get_text_input(&seat, qh, TextInputData));
        self.seat = Some(input);
    }

    fn new_capability(
        &mut self,
        conn: &Connection,
        qh: &QueueHandle<Self>,
        seat: WlSeat,
        capability: Capability,
    ) {
        // A seat that existed before we connected is never announced through
        // `new_seat`; its capabilities are the first we hear of it.
        if self.seat.is_none() {
            self.new_seat(conn, qh, seat.clone());
        }
        if self.seat.as_ref().map(|s| &s.seat) != Some(&seat) {
            return;
        }
        match capability {
            Capability::Keyboard => {
                let keyboard = self.g.seats.get_keyboard_with_repeat(
                    qh,
                    &seat,
                    None,
                    self.handle.clone(),
                    Box::new(|rt: &mut Runtime, _: &WlKeyboard, event: XkbKeyEvent| {
                        rt.deliver_key(event, true);
                    }),
                );
                if let (Some(s), Ok(k)) = (&mut self.seat, keyboard) {
                    s.keyboard = Some(k);
                }
            }
            Capability::Pointer => {
                let surface = self.g.compositor.create_surface(qh);
                let pointer = self.g.seats.get_pointer_with_theme::<Runtime, ()>(
                    qh,
                    &seat,
                    self.g.shm.wl_shm(),
                    surface,
                    ThemeSpec::default(),
                );
                if let (Some(s), Ok(p)) = (&mut self.seat, pointer) {
                    s.pointer = Some(p);
                    s.cursor = None;
                }
            }
            Capability::Touch => {
                let touch = self.g.seats.get_touch(qh, &seat);
                if let (Some(s), Ok(t)) = (&mut self.seat, touch) {
                    s.touch = Some(t);
                }
            }
            _ => {}
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        seat: WlSeat,
        capability: Capability,
    ) {
        let Some(s) = self.seat.as_mut().filter(|s| s.seat == seat) else {
            return;
        };
        let leave = match capability {
            Capability::Keyboard => {
                if let Some(k) = s.keyboard.take() {
                    if k.version() >= 3 {
                        k.release();
                    }
                }
                s.kbd.take().map(|w| (w, Event::WindowFocus(false)))
            }
            Capability::Pointer => {
                if let Some(p) = s.pointer.take() {
                    if p.pointer().version() >= 3 {
                        p.pointer().release();
                    }
                }
                s.pointer_focus
                    .take()
                    .map(|(w, _)| (w, Event::PointerLeave))
            }
            Capability::Touch => {
                if let Some(t) = s.touch.take() {
                    if t.version() >= 3 {
                        t.release();
                    }
                }
                s.touch_point
                    .take()
                    .map(|(_, w, _, _)| (w, Event::PointerLeave))
            }
            _ => None,
        };
        if let Some((w, Event::PointerLeave)) = leave {
            self.deliver(w, Event::PointerLeave);
        } else if let Some((w, _)) = leave {
            // Keyboard gone: layer and lock surfaces lose their focus.
            if let Some(e) = self.entry_mut(w) {
                if !e.is_toplevel() {
                    e.wants_active = false;
                }
            }
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, seat: WlSeat) {
        if self.seat.as_ref().is_some_and(|s| s.seat == seat) {
            self.seat = None;
        }
    }
}

impl Runtime {
    /// The window that has the keyboard, if it is one of ours.
    pub fn keyboard_focus(&self) -> Option<Window> {
        self.seat.as_ref().and_then(|s| s.kbd)
    }

    fn notify_focus(&mut self, w: Window, focused: bool) {
        let Some(mut f) = self.entry_mut(w).and_then(|e| e.on_focus.take()) else {
            return;
        };
        f(self, focused);
        if let Some(e) = self.entry_mut(w) {
            e.on_focus.get_or_insert(f);
        }
    }
}

impl KeyboardHandler for Runtime {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        surface: &WlSurface,
        _: u32,
        _: &[u32],
        _: &[XkbKeysym],
    ) {
        let Some((w, _)) = self.locate(surface) else {
            return;
        };
        if let Some(s) = &mut self.seat {
            s.kbd = Some(w);
        }
        // Toplevels learn about focus from their configure.
        if let Some(e) = self.entry_mut(w) {
            if !e.is_toplevel() {
                e.wants_active = true;
            }
        }
        self.notify_focus(w, true);
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        surface: &WlSurface,
        _: u32,
    ) {
        let here = self.locate(surface).map(|(w, _)| w);
        let left = here.or_else(|| self.seat.as_ref().and_then(|s| s.kbd));
        let Some(w) = left else {
            return;
        };
        // A list we closed ourselves had the keyboard; it goes back to the
        // menu the list belongs to, which is still open.
        if here.is_none() && self.entry(w).is_some_and(|e| e.app.popup_count() > 0) {
            return;
        }
        if let Some(s) = &mut self.seat {
            if s.kbd == Some(w) {
                s.kbd = None;
            }
            s.mods = Modifiers::default();
        }
        self.deliver(w, Event::Modifiers(Modifiers::default()));
        if let Some(e) = self.entry_mut(w) {
            if !e.is_toplevel() {
                e.wants_active = false;
            }
        }
        self.notify_focus(w, false);
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        serial: u32,
        event: XkbKeyEvent,
    ) {
        self.note_serial(serial);
        self.deliver_key(event, true);
    }

    fn repeat_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        event: XkbKeyEvent,
    ) {
        self.deliver_key(event, true);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        event: XkbKeyEvent,
    ) {
        self.deliver_key(event, false);
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        modifiers: XkbModifiers,
        _: RawModifiers,
        _: u32,
    ) {
        let mods = input::modifiers(modifiers);
        let Some(s) = &mut self.seat else {
            return;
        };
        s.mods = mods;
        if let Some(w) = s.kbd {
            if self.held.is_empty() {
                self.deliver(w, Event::Modifiers(mods));
            } else {
                self.held.push_back((w, Event::Modifiers(mods)));
            }
        }
    }
}

impl PointerHandler for Runtime {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlPointer,
        events: &[PointerEvent],
    ) {
        let targets: Vec<Option<(Window, Option<WidgetId>)>> = events
            .iter()
            .map(|e| self.pointer_target(&e.surface, &e.kind))
            .collect();
        let crossings: Vec<Crossing<Window>> = events
            .iter()
            .zip(&targets)
            .map(|(e, t)| match (&e.kind, t) {
                (PointerEventKind::Enter { .. }, Some((w, _))) => Crossing::Enter(*w),
                (PointerEventKind::Leave { .. }, Some((w, _))) => Crossing::Leave(*w),
                _ => Crossing::Other,
            })
            .collect();
        let transfers = input::transfers(&crossings);
        let hovered = self
            .seat
            .as_ref()
            .and_then(|s| s.pointer_focus)
            .map(|f| f.0);
        let now = Instant::now();
        for ((event, target), transfer) in events.iter().zip(targets).zip(transfers) {
            let Some((w, popup)) = target else {
                continue;
            };
            let pos = self.to_window(w, popup, event.position);
            let kit = match &event.kind {
                PointerEventKind::Enter { .. } => {
                    if let Some(s) = &mut self.seat {
                        s.pointer_focus = Some((w, popup));
                        s.pointer_pos = pos;
                        // Every enter needs the cursor set anew.
                        s.cursor = None;
                    }
                    Some(Event::PointerMove(pos))
                }
                PointerEventKind::Leave { .. } => {
                    if let Some(s) = &mut self.seat {
                        if s.pointer_focus.is_some_and(|(f, _)| f == w) {
                            s.pointer_focus = None;
                        }
                    }
                    // Moving between a window and its popups is no leave.
                    (!transfer).then_some(Event::PointerLeave)
                }
                PointerEventKind::Motion { .. } => {
                    if let Some(s) = &mut self.seat {
                        s.pointer_pos = pos;
                    }
                    Some(Event::PointerMove(pos))
                }
                PointerEventKind::Press { button, serial, .. } => {
                    if let Some(s) = &mut self.seat {
                        s.serial = Some(*serial);
                        s.press = Some((w, event.surface.clone(), *serial));
                    }
                    if let Some(e) = self.entry_mut(w) {
                        e.blink.reset(now);
                    }
                    input::button(*button).map(|button| Event::PointerButton {
                        pos,
                        button,
                        pressed: true,
                    })
                }
                PointerEventKind::Release { button, .. } => {
                    input::button(*button).map(|button| Event::PointerButton {
                        pos,
                        button,
                        pressed: false,
                    })
                }
                PointerEventKind::Axis {
                    horizontal,
                    vertical,
                    source,
                    ..
                } => input::scroll(horizontal, vertical, *source)
                    .map(|delta| Event::Scroll { pos, delta }),
            };
            if let Some(kit) = kit {
                self.deliver(w, kit);
            }
        }
        let now = self
            .seat
            .as_ref()
            .and_then(|s| s.pointer_focus)
            .map(|f| f.0);
        if now != hovered {
            if let Some(w) = hovered {
                self.hover(w, false);
            }
            if let Some(w) = now {
                self.hover(w, true);
            }
        }
    }
}

impl Runtime {
    fn hover(&mut self, w: Window, inside: bool) {
        let Some(mut f) = self.entry_mut(w).and_then(|e| e.on_hover.take()) else {
            return;
        };
        f(self, inside);
        if let Some(e) = self.entry_mut(w) {
            e.on_hover.get_or_insert(f);
        }
    }
}

impl TouchHandler for Runtime {
    fn down(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlTouch,
        serial: u32,
        _: u32,
        surface: WlSurface,
        id: i32,
        position: (f64, f64),
    ) {
        // One finger drives the pointer; further fingers are ignored.
        if self.seat.as_ref().is_none_or(|s| s.touch_point.is_some()) {
            return;
        }
        let Some((w, popup)) = self.locate(&surface) else {
            return;
        };
        let pos = self.to_window(w, popup, position);
        if let Some(s) = &mut self.seat {
            s.touch_point = Some((id, w, popup, pos));
            s.serial = Some(serial);
            s.press = Some((w, surface, serial));
        }
        self.hover(w, true);
        self.deliver(w, Event::PointerMove(pos));
        self.deliver(
            w,
            Event::PointerButton {
                pos,
                button: crate::event::MouseButton::Left,
                pressed: true,
            },
        );
    }

    fn up(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlTouch, _: u32, _: u32, id: i32) {
        let Some(s) = &mut self.seat else {
            return;
        };
        let Some((_, w, _, pos)) = s.touch_point.filter(|t| t.0 == id) else {
            return;
        };
        s.touch_point = None;
        self.deliver(
            w,
            Event::PointerButton {
                pos,
                button: crate::event::MouseButton::Left,
                pressed: false,
            },
        );
        // A lifted finger hovers nothing.
        self.deliver(w, Event::PointerLeave);
    }

    fn motion(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlTouch,
        _: u32,
        id: i32,
        position: (f64, f64),
    ) {
        let Some((_, w, popup, _)) = self
            .seat
            .as_ref()
            .and_then(|s| s.touch_point)
            .filter(|t| t.0 == id)
        else {
            return;
        };
        let pos = self.to_window(w, popup, position);
        if let Some(s) = &mut self.seat {
            s.touch_point = Some((id, w, popup, pos));
        }
        self.deliver(w, Event::PointerMove(pos));
    }

    fn shape(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlTouch,
        _: i32,
        _: f64,
        _: f64,
    ) {
    }

    fn orientation(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlTouch, _: i32, _: f64) {}

    fn cancel(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlTouch) {
        let Some(s) = &mut self.seat else {
            return;
        };
        if let Some((_, w, _, _)) = s.touch_point.take() {
            self.deliver(w, Event::PointerLeave);
        }
    }
}

impl WindowHandler for Runtime {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, window: &XdgWindow) {
        let Some((w, None)) = self.locate(window.wl_surface()) else {
            return;
        };
        let callback = self.entry_mut(w).and_then(|e| e.on_close.take());
        match callback {
            Some(mut f) => {
                f(self);
                if let Some(e) = self.entry_mut(w) {
                    e.on_close.get_or_insert(f);
                }
            }
            None => self.remove_window(w),
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        window: &XdgWindow,
        configure: WindowConfigure,
        _: u32,
    ) {
        let size = (
            configure.new_size.0.map(NonZeroU32::get),
            configure.new_size.1.map(NonZeroU32::get),
        );
        let constrained =
            configure.is_maximized() || configure.is_fullscreen() || configure.is_tiled();
        let suspended = configure.state.contains(WindowState::SUSPENDED);
        self.configure_toplevel(
            window.wl_surface(),
            size,
            configure.is_activated(),
            constrained,
            (
                suspended,
                configure.is_fullscreen(),
                configure.is_maximized(),
            ),
        );
    }
}

impl LayerShellHandler for Runtime {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if let Some((w, None)) = self.locate(layer.wl_surface()) {
            self.remove_window(w);
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        self.configure_layer(layer.wl_surface(), configure.new_size);
    }
}

impl PopupHandler for Runtime {
    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        popup: &Popup,
        config: PopupConfigure,
    ) {
        let Some((w, Some(id))) = self.locate(popup.wl_surface()) else {
            return;
        };
        let Some(e) = self.entry_mut(w) else {
            return;
        };
        let infos = e.app.surface_popups();
        let parent = match e.popups.iter().find(|p| p.id == id).and_then(|p| p.parent) {
            Some(pid) => infos.iter().find(|i| i.id == pid).map(|i| i.rect),
            None => {
                let s = e.app.surface_size();
                Some(Rect::new(0.0, 0.0, s.w, s.h))
            }
        };
        let Some(parent) = parent else {
            return;
        };
        let origin = configured_origin(parent, config.position);
        let z = e.app.content_zoom();
        e.app
            .configure_popup(id, Point::new(origin.x / z, origin.y / z));
        if let Some(p) = e.popups.iter_mut().find(|p| p.id == id) {
            p.configured = true;
        }
    }

    fn done(&mut self, _: &Connection, _: &QueueHandle<Self>, popup: &Popup) {
        let Some((w, Some(id))) = self.locate(popup.wl_surface()) else {
            return;
        };
        if let Some(e) = self.entry_mut(w) {
            e.app.dismiss_popup(id);
        }
    }
}

impl SessionLockHandler for Runtime {
    fn locked(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) {}

    fn finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) {
        // The compositor refused or ended the lock; its surfaces are dead.
        self.lock = None;
        for w in self.windows() {
            if self.entry(w).is_some_and(|e| e.is_lock()) {
                self.remove_window(w);
            }
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: SessionLockSurface,
        configure: SessionLockSurfaceConfigure,
        _: u32,
    ) {
        self.configure_lock(surface.wl_surface(), configure.new_size);
        if let Some((w, None)) = self.locate(surface.wl_surface()) {
            if let Some(e) = self.entry_mut(w) {
                // The lock screen owns the keyboard while it is up.
                e.wants_active = true;
            }
        }
    }
}

impl ActivationHandler for Runtime {
    type RequestUdata = ();

    fn new_token(&mut self, token: String, data: &RequestData<()>) {
        if let (Some(a), Some(surface)) = (&self.g.activation, &data.surface) {
            a.activate::<Runtime>(surface, token);
        }
    }
}
