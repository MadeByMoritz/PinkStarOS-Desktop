// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The Wayland side: finds the source, learns which buffers fit and has
//! the compositor fill them.

use std::collections::HashMap;
use std::os::fd::{AsFd, BorrowedFd};

use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_buffer, wl_output, wl_registry, wl_shm, wl_shm_pool};
use wayland_client::{
    delegate_noop, event_created_child, Connection, Dispatch, EventQueue, QueueHandle, WEnum,
};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{
    ext_foreign_toplevel_handle_v1::{self, ExtForeignToplevelHandleV1},
    ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1 as WindowSources,
    ext_image_capture_source_v1::ExtImageCaptureSourceV1,
    ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1 as ScreenSources,
};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1},
    ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1, Options},
    ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
};
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_buffer_params_v1::{self, ZwpLinuxBufferParamsV1},
    zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
};

use crate::Source;

/// Xrgb8888 as a fourcc code; memory order B, G, R, x.
pub const XRGB: u32 = u32::from_le_bytes(*b"XR24");

/// Which buffers the compositor fills.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Wanted {
    pub width: u32,
    pub height: u32,
    /// Device to allocate GPU buffers on and the modifiers it can render
    /// with; empty without a GPU.
    pub device: Option<u64>,
    pub modifiers: Vec<u64>,
}

/// What became of a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frame {
    Ready,
    /// The buffers no longer fit; [`Events::wanted`] follows.
    Misfit,
    Failed,
}

/// Collected since the last look.
#[derive(Debug, Default)]
pub struct Events {
    pub wanted: Option<Wanted>,
    pub frame: Option<Frame>,
    pub stopped: bool,
}

#[derive(Default)]
struct State {
    screens: HashMap<u32, (wl_output::WlOutput, String)>,
    windows: Vec<(ExtForeignToplevelHandleV1, String)>,
    collecting: Wanted,
    events: Events,
}

pub struct Wl {
    conn: Connection,
    queue: EventQueue<State>,
    state: State,
    shm: wl_shm::WlShm,
    dmabuf: Option<ZwpLinuxDmabufV1>,
    session: ExtImageCopyCaptureSessionV1,
    frame: Option<ExtImageCopyCaptureFrameV1>,
}

impl Wl {
    pub fn connect(source: &Source, cursor: bool) -> Result<Self, String> {
        let conn = Connection::connect_to_env().map_err(|e| format!("no compositor: {e}"))?;
        let (globals, mut queue) =
            registry_queue_init::<State>(&conn).map_err(|e| e.to_string())?;
        let qh = queue.handle();
        let missing = |what: &str| format!("the compositor lacks {what}");
        let shm = globals
            .bind(&qh, 1..=1, ())
            .map_err(|_| missing("wl_shm"))?;
        let dmabuf = globals.bind(&qh, 3..=3, ()).ok();
        let copy: ExtImageCopyCaptureManagerV1 = globals
            .bind(&qh, 1..=1, ())
            .map_err(|_| missing("screen capture"))?;
        let mut state = State::default();
        let target = match source {
            Source::Screen(name) => {
                for g in globals.contents().clone_list() {
                    if g.interface == "wl_output" && g.version >= 4 {
                        let output = globals.registry().bind(g.name, 4, &qh, g.name);
                        state.screens.insert(g.name, (output, String::new()));
                    }
                }
                queue.roundtrip(&mut state).map_err(|e| e.to_string())?;
                let (output, _) = state
                    .screens
                    .values()
                    .find(|(_, n)| n == name)
                    .ok_or_else(|| format!("no screen {name}"))?;
                let sources: ScreenSources = globals
                    .bind(&qh, 1..=1, ())
                    .map_err(|_| missing("screen capture"))?;
                sources.create_source(output, &qh, ())
            }
            Source::Window(id) => {
                let _list: ExtForeignToplevelListV1 = globals
                    .bind(&qh, 1..=1, ())
                    .map_err(|_| missing("a window list"))?;
                for _ in 0..2 {
                    queue.roundtrip(&mut state).map_err(|e| e.to_string())?;
                }
                // The compositor ends the identifier with its number.
                let suffix = format!("-{id}");
                let (handle, _) = state
                    .windows
                    .iter()
                    .find(|(_, i)| i.ends_with(&suffix))
                    .ok_or_else(|| format!("no window {id}"))?;
                let sources: WindowSources = globals
                    .bind(&qh, 1..=1, ())
                    .map_err(|_| missing("window capture"))?;
                sources.create_source(handle, &qh, ())
            }
        };
        let options = if cursor {
            Options::PaintCursors
        } else {
            Options::empty()
        };
        let session = copy.create_session(&target, options, &qh, ());
        for _ in 0..3 {
            if state.events.wanted.is_some() || state.events.stopped {
                break;
            }
            queue.roundtrip(&mut state).map_err(|e| e.to_string())?;
        }
        Ok(Self {
            conn,
            queue,
            state,
            shm,
            dmabuf,
            session,
            frame: None,
        })
    }

    pub fn fd(&self) -> BorrowedFd<'_> {
        self.conn.as_fd()
    }

    pub fn take_events(&mut self) -> Events {
        std::mem::take(&mut self.state.events)
    }

    /// Reads what the compositor sent.
    pub fn read(&mut self) -> Result<(), String> {
        if let Some(guard) = self.conn.prepare_read() {
            match guard.read() {
                Ok(_) => {}
                Err(wayland_client::backend::WaylandError::Io(e))
                    if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        self.queue
            .dispatch_pending(&mut self.state)
            .map_err(|e| e.to_string())?;
        self.flush();
        Ok(())
    }

    pub fn flush(&self) {
        // A full socket empties with the next flush.
        let _ = self.conn.flush();
    }

    pub fn shm_buffer(
        &self,
        fd: BorrowedFd<'_>,
        width: u32,
        height: u32,
        stride: u32,
    ) -> wl_buffer::WlBuffer {
        let qh = self.queue.handle();
        let pool = self.shm.create_pool(fd, (stride * height) as i32, &qh, ());
        let buffer = pool.create_buffer(
            0,
            width as i32,
            height as i32,
            stride as i32,
            wl_shm::Format::Xrgb8888,
            &qh,
            (),
        );
        pool.destroy();
        buffer
    }

    /// Wraps a GPU buffer with one plane.
    pub fn gpu_buffer(
        &self,
        fd: BorrowedFd<'_>,
        width: u32,
        height: u32,
        stride: u32,
        offset: u32,
        modifier: u64,
    ) -> Option<wl_buffer::WlBuffer> {
        let qh = self.queue.handle();
        let params = self.dmabuf.as_ref()?.create_params(&qh, ());
        params.add(
            fd,
            0,
            offset,
            stride,
            (modifier >> 32) as u32,
            modifier as u32,
        );
        let buffer = params.create_immed(
            width as i32,
            height as i32,
            XRGB,
            zwp_linux_buffer_params_v1::Flags::empty(),
            &qh,
            (),
        );
        params.destroy();
        Some(buffer)
    }

    /// Asks for the next picture in `buffer`.
    pub fn capture(&mut self, buffer: &wl_buffer::WlBuffer, width: u32, height: u32) {
        self.forget_frame();
        let frame = self.session.create_frame(&self.queue.handle(), ());
        frame.attach_buffer(buffer);
        frame.damage_buffer(0, 0, width as i32, height as i32);
        frame.capture();
        self.frame = Some(frame);
        self.flush();
    }

    pub fn forget_frame(&mut self) {
        if let Some(f) = self.frame.take() {
            f.destroy();
            self.state.events.frame = None;
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_output::WlOutput, u32> for State {
    fn event(
        s: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        global: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event {
            if let Some((_, n)) = s.screens.get_mut(global) {
                *n = name;
            }
        }
    }
}

impl Dispatch<ExtForeignToplevelListV1, ()> for State {
    fn event(
        s: &mut Self,
        _: &ExtForeignToplevelListV1,
        event: ext_foreign_toplevel_list_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_foreign_toplevel_list_v1::Event::Toplevel { toplevel } = event {
            s.windows.push((toplevel, String::new()));
        }
    }

    event_created_child!(State, ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ExtForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ExtForeignToplevelHandleV1, ()> for State {
    fn event(
        s: &mut Self,
        handle: &ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_foreign_toplevel_handle_v1::Event::Identifier { identifier } = event {
            if let Some((_, id)) = s.windows.iter_mut().find(|(h, _)| h == handle) {
                *id = identifier;
            }
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, ()> for State {
    fn event(
        s: &mut Self,
        _: &ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_session_v1::Event as E;
        let words = |bytes: &[u8]| -> Vec<u64> {
            bytes
                .as_chunks::<8>()
                .0
                .iter()
                .map(|c| u64::from_ne_bytes(*c))
                .collect()
        };
        match event {
            E::BufferSize { width, height } => {
                s.collecting.width = width;
                s.collecting.height = height;
            }
            E::DmabufDevice { device } => s.collecting.device = words(&device).first().copied(),
            E::DmabufFormat { format, modifiers } if format == XRGB => {
                s.collecting.modifiers = words(&modifiers);
            }
            E::Done => s.events.wanted = Some(std::mem::take(&mut s.collecting)),
            E::Stopped => s.events.stopped = true,
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, ()> for State {
    fn event(
        s: &mut Self,
        _: &ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_frame_v1::{Event as E, FailureReason as R};
        match event {
            E::Ready => s.events.frame = Some(Frame::Ready),
            E::Failed { reason } => {
                s.events.frame = Some(match reason {
                    WEnum::Value(R::BufferConstraints) => Frame::Misfit,
                    _ => Frame::Failed,
                });
            }
            _ => {}
        }
    }
}

delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: ignore ZwpLinuxDmabufV1);
delegate_noop!(State: ignore ZwpLinuxBufferParamsV1);
delegate_noop!(State: ignore ScreenSources);
delegate_noop!(State: ignore WindowSources);
delegate_noop!(State: ignore ExtImageCaptureSourceV1);
delegate_noop!(State: ignore ExtImageCopyCaptureManagerV1);
