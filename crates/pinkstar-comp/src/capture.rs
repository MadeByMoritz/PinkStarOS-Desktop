// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! ext-image-copy-capture-v1 with screens and windows as sources: capture
//! for other tools (screenshot programs, screen sharing through the
//! desktop portal, recorders).
//!
//! The first frame of a session is taken at once. Later ones wait until
//! the screen changed, so sharing a still picture costs nothing. Clients
//! give a GPU buffer, which is rendered into directly, or shared memory,
//! into which the picture is read back. While the session is locked,
//! captures show what the screen shows: the lock surface.
//!
//! Windows are announced with ext-foreign-toplevel-list-v1. Programs in a
//! sandbox see none of this, they have to ask the portal.

use std::time::{Duration, Instant};

use pinkstar_ipc::{Event, Shared};
use smithay::output::{Output, WeakOutput};
use smithay::reexports::wayland_server::protocol::wl_shm;
use smithay::reexports::wayland_server::{Client, DisplayHandle, Resource};
use smithay::utils::{Physical, Size, Transform};
use smithay::wayland::foreign_toplevel_list::{
    ForeignToplevelHandle, ForeignToplevelListHandler, ForeignToplevelListState,
};
use smithay::wayland::image_capture_source::{
    ImageCaptureSource, ImageCaptureSourceHandler, OutputCaptureSourceHandler,
    OutputCaptureSourceState, ToplevelCaptureSourceHandler, ToplevelCaptureSourceState,
};
use smithay::wayland::image_copy_capture::{
    BufferConstraints, CaptureFailureReason, Frame, ImageCopyCaptureHandler, ImageCopyCaptureState,
    Session, SessionRef,
};
use tracing::debug;

use crate::state::{ClientState, Comp, WinId};
use crate::window::WindowExt;

/// Highest a notice about sharing gets, in logical pixels.
const NOTICE_HEIGHT: i32 = 120;
/// How long after a capture ended a notice still belongs to it.
const NOTICE_DELAY: Duration = Duration::from_secs(10);

/// Copy RGBA8 pixels into a 32-bit little-endian ARGB/XRGB buffer
/// (memory order B, G, R, A) with its own stride.
pub fn copy_rgba_to_argb(src: &[u8], width: usize, height: usize, dst: &mut [u8], stride: usize) {
    for y in 0..height {
        let Some(row) = src.get(y * width * 4..(y + 1) * width * 4) else {
            return;
        };
        let Some(out) = dst.get_mut(y * stride..y * stride + width * 4) else {
            return;
        };
        for (s, d) in row
            .as_chunks::<4>()
            .0
            .iter()
            .zip(out.as_chunks_mut::<4>().0)
        {
            d[0] = s[2];
            d[1] = s[1];
            d[2] = s[0];
            d[3] = 255;
        }
    }
}

/// Protocol state of screen capture.
pub struct CaptureState {
    pub outputs: OutputCaptureSourceState,
    pub toplevels: ToplevelCaptureSourceState,
    pub list: ForeignToplevelListState,
    pub copy: ImageCopyCaptureState,
    sessions: Vec<Running>,
    /// When the last capture ended.
    ended: Option<Instant>,
    /// What the shell was last told about sharing.
    told: Vec<Shared>,
}

/// A client that captures.
struct Running {
    session: Session,
    /// The client got a first frame.
    started: bool,
    /// It asked for more than one: this is no screenshot.
    live: bool,
    /// Waits for the screen to change.
    waiting: Option<Frame>,
}

/// What is captured.
#[derive(Debug, Clone, PartialEq)]
pub enum Shot {
    Output(Output),
    Window(WinId),
}

impl Shot {
    fn of(source: &ImageCaptureSource) -> Option<Self> {
        let data = source.user_data();
        match data.get::<WinId>() {
            Some(id) => Some(Shot::Window(*id)),
            None => Some(Shot::Output(data.get::<WeakOutput>()?.upgrade()?)),
        }
    }

    /// Size in pixels and scale; `None` once the screen or window is gone.
    pub fn size(&self, comp: &Comp) -> Option<(Size<i32, Physical>, f64)> {
        match self {
            Shot::Output(o) => {
                let size = crate::render::output_physical_size(o);
                (size.w > 0 && size.h > 0).then(|| (size, o.current_scale().fractional_scale()))
            }
            Shot::Window(id) => crate::render::window_size(comp, *id),
        }
    }
}

/// Clients in a sandbox may not look at or control other programs.
pub fn trusted(client: &Client) -> bool {
    client
        .get_data::<ClientState>()
        .is_none_or(|s| !s.sandboxed)
}

impl CaptureState {
    pub fn new(dh: &DisplayHandle) -> Self {
        Self {
            outputs: OutputCaptureSourceState::new_with_filter::<Comp, _>(dh, trusted),
            toplevels: ToplevelCaptureSourceState::new_with_filter::<Comp, _>(dh, trusted),
            list: ForeignToplevelListState::new_with_filter::<Comp>(dh, trusted),
            copy: ImageCopyCaptureState::new_with_filter::<Comp, _>(dh, trusted),
            sessions: Vec::new(),
            ended: None,
            told: Vec::new(),
        }
    }
}

impl Comp {
    fn constraints(&self, shot: &Shot) -> Option<BufferConstraints> {
        // A mirror shows its source.
        let (size, _) = self.seen(shot).size(self)?;
        Some(BufferConstraints {
            size: Size::from((size.w, size.h)),
            shm: vec![wl_shm::Format::Argb8888, wl_shm::Format::Xrgb8888],
            dma: crate::backend::capture_formats(self),
        })
    }

    fn seen(&self, shot: &Shot) -> Shot {
        match shot {
            Shot::Output(o) => Shot::Output(self.mirror_source(o).unwrap_or_else(|| o.clone())),
            Shot::Window(_) => shot.clone(),
        }
    }

    fn capture_frame(&mut self, session: &SessionRef, frame: Frame) {
        let Some(shot) = Shot::of(&session.source()).map(|s| self.seen(&s)) else {
            frame.fail(CaptureFailureReason::Stopped);
            return;
        };
        let cursor = session.draw_cursor();
        if let Ok(dmabuf) = smithay::wayland::dmabuf::get_dmabuf(&frame.buffer()) {
            let mut dmabuf = dmabuf.clone();
            match crate::backend::capture_into(self, &shot, cursor, &mut dmabuf) {
                Ok(()) => frame.success(Transform::Normal, None, self.clock.now()),
                Err(e) => {
                    debug!("capture failed: {e}");
                    frame.fail(CaptureFailureReason::Unknown);
                }
            }
            return;
        }
        let pixels = match &shot {
            Shot::Output(o) => crate::backend::capture_with_cursor(self, o, cursor),
            Shot::Window(id) => crate::backend::capture_window(self, *id),
        };
        let (w, h, pixels) = match pixels {
            Ok(p) => p,
            Err(e) => {
                debug!("capture failed: {e}");
                frame.fail(CaptureFailureReason::Unknown);
                return;
            }
        };
        let copied =
            smithay::wayland::shm::with_buffer_contents_mut(&frame.buffer(), |ptr, len, data| {
                let fits = data.width as u32 == w
                    && data.height as u32 == h
                    && data.stride >= data.width * 4
                    && matches!(
                        data.format,
                        wl_shm::Format::Argb8888 | wl_shm::Format::Xrgb8888
                    )
                    && (data.offset as usize)
                        .saturating_add(data.stride as usize * data.height as usize)
                        <= len;
                if !fits {
                    return false;
                }
                // SAFETY: Smithay maps the pool for the duration of this closure
                // and `len` is its size; the range was checked above.
                let dst = unsafe {
                    std::slice::from_raw_parts_mut(
                        ptr.add(data.offset as usize),
                        data.stride as usize * data.height as usize,
                    )
                };
                copy_rgba_to_argb(&pixels, w as usize, h as usize, dst, data.stride as usize);
                true
            });
        match copied {
            Ok(true) => frame.success(Transform::Normal, None, self.clock.now()),
            _ => frame.fail(CaptureFailureReason::BufferConstraints),
        }
    }

    /// The picture of `output` changed: whoever waits for that gets its
    /// frame. The renderer is busy now, so that happens right after.
    pub fn captures_after(&mut self, output: &Output) {
        if !self.capture.sessions.iter().any(|s| s.waiting.is_some()) {
            return;
        }
        let name = output.name();
        self.lh.insert_idle(move |comp| comp.serve_captures(&name));
    }

    fn serve_captures(&mut self, output: &str) {
        let mut due = Vec::new();
        for i in 0..self.capture.sessions.len() {
            let session = self.capture.sessions[i].session.as_ref();
            let here = match Shot::of(&session.source()).map(|s| self.seen(&s)) {
                Some(Shot::Output(o)) => o.name() == output,
                Some(Shot::Window(id)) => self.windows.get(&id).is_some_and(|w| w.output == output),
                None => true,
            };
            if here {
                if let Some(frame) = self.capture.sessions[i].waiting.take() {
                    due.push((session, frame));
                }
            }
        }
        for (session, frame) in due {
            // The buffers have to fit; after a change of size the client
            // asks again with new ones.
            let wanted = Shot::of(&session.source()).and_then(|s| self.constraints(&s));
            let had = session.current_constraints().map(|c| c.size);
            match wanted {
                None => frame.fail(CaptureFailureReason::Stopped),
                Some(c) if Some(c.size) != had => {
                    session.update_constraints(c);
                    frame.fail(CaptureFailureReason::BufferConstraints);
                }
                Some(_) => self.capture_frame(&session, frame),
            }
        }
    }

    /// Ends the captures of a window or screen that is gone.
    pub fn stop_captures(&mut self, gone: &Shot) {
        let (over, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.capture.sessions)
            .into_iter()
            .partition(|s| Shot::of(&s.session.as_ref().source()).is_none_or(|shot| shot == *gone));
        self.capture.sessions = rest;
        for s in over {
            if let Some(frame) = s.waiting {
                frame.fail(CaptureFailureReason::Stopped);
            }
            s.session.stop();
        }
        self.sharing_changed();
    }

    /// What programs watch live, each thing once.
    pub fn sharing(&self) -> Vec<Shared> {
        let mut out = Vec::new();
        for s in self.capture.sessions.iter().filter(|s| s.live) {
            let what = match Shot::of(&s.session.as_ref().source()) {
                Some(Shot::Output(o)) => Shared::Output(o.name()),
                Some(Shot::Window(id)) => Shared::Window(id),
                None => continue,
            };
            if !out.contains(&what) {
                out.push(what);
            }
        }
        out
    }

    /// Tell the shell when the answer of [`Self::sharing`] changed.
    fn sharing_changed(&mut self) {
        let sharing = self.sharing();
        if sharing != self.capture.told {
            self.capture.told = sharing.clone();
            self.ipc_broadcast(Event::Sharing { sharing });
        }
    }

    /// End all sharing; the programs learn it from their streams.
    pub fn stop_sharing(&mut self) {
        let (live, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.capture.sessions)
            .into_iter()
            .partition(|s| s.live);
        self.capture.sessions = rest;
        for s in live {
            if let Some(frame) = s.waiting {
                frame.fail(CaptureFailureReason::Stopped);
            }
            s.session.stop();
        }
        self.sharing_changed();
    }

    /// Whether a new window is the bar with which Chromium says that a page
    /// shares the screen ("example.org is sharing your screen"). It has no
    /// way to mark it as such on Wayland, so it would be a window like any
    /// other, with a place of its own in the tiling. What gives it away: no
    /// app id, though the same program has other windows with one, a fixed
    /// and very flat size, and that something is being shared.
    pub fn is_sharing_notice(&self, id: WinId) -> bool {
        // Between its own preview and the real thing Chromium captures
        // nothing for a moment, and that is when the bar opens.
        let shared = !self.capture.sessions.is_empty()
            || self
                .capture
                .ended
                .is_some_and(|at| at.elapsed() < NOTICE_DELAY);
        if !shared {
            return false;
        }
        let Some(surface) = self.windows.get(&id).and_then(|i| i.window.surface()) else {
            return false;
        };
        let Some(info) = self.windows.get(&id) else {
            return false;
        };
        let bar = info.window.is_fixed_size() && info.window.size_limits().1.h <= NOTICE_HEIGHT;
        let client = surface.client();
        bar && client.is_some()
            && info.window.title_and_app().1.is_empty()
            && self.windows.iter().any(|(other, i)| {
                *other != id
                    && !i.app_id.is_empty()
                    && i.window.surface().and_then(|s| s.client()) == client
            })
    }

    pub fn announce_window(&mut self, id: WinId) {
        let Some(info) = self.windows.get(&id) else {
            return;
        };
        let handle = self.capture.list.new_toplevel_with_identifier::<Comp>(
            &info.title,
            &info.app_id,
            // Our own programs find a window of the IPC by the end.
            format!("ps-{}-{id}", std::process::id()),
        );
        handle.user_data().insert_if_missing(|| id);
        self.toplevel_handles.insert(id, handle);
    }

    pub fn window_renamed(&mut self, id: WinId) {
        if let (Some(handle), Some(info)) = (self.toplevel_handles.get(&id), self.windows.get(&id))
        {
            handle.send_title(&info.title);
            handle.send_app_id(&info.app_id);
            handle.send_done();
        }
    }

    pub fn window_gone(&mut self, id: WinId) {
        self.stop_captures(&Shot::Window(id));
        if let Some(handle) = self.toplevel_handles.remove(&id) {
            self.capture.list.remove_toplevel(&handle);
        }
    }
}

impl ImageCaptureSourceHandler for Comp {}

impl OutputCaptureSourceHandler for Comp {
    fn output_capture_source_state(&mut self) -> &mut OutputCaptureSourceState {
        &mut self.capture.outputs
    }

    fn output_source_created(&mut self, source: ImageCaptureSource, output: &Output) {
        source.user_data().insert_if_missing(|| output.downgrade());
    }
}

impl ToplevelCaptureSourceHandler for Comp {
    fn toplevel_capture_source_state(&mut self) -> &mut ToplevelCaptureSourceState {
        &mut self.capture.toplevels
    }

    fn toplevel_source_created(
        &mut self,
        source: ImageCaptureSource,
        toplevel: ForeignToplevelHandle,
    ) {
        if let Some(id) = toplevel.user_data().get::<WinId>() {
            source.user_data().insert_if_missing(|| *id);
        }
    }
}

impl ForeignToplevelListHandler for Comp {
    fn foreign_toplevel_list_state(&mut self) -> &mut ForeignToplevelListState {
        &mut self.capture.list
    }
}

impl ImageCopyCaptureHandler for Comp {
    fn image_copy_capture_state(&mut self) -> &mut ImageCopyCaptureState {
        &mut self.capture.copy
    }

    fn capture_constraints(&mut self, source: &ImageCaptureSource) -> Option<BufferConstraints> {
        self.constraints(&Shot::of(source)?)
    }

    fn new_session(&mut self, session: Session) {
        self.capture.sessions.push(Running {
            session,
            started: false,
            live: false,
            waiting: None,
        });
    }

    fn frame(&mut self, session: &SessionRef, frame: Frame) {
        let running = self
            .capture
            .sessions
            .iter_mut()
            .find(|s| s.session.as_ref() == *session);
        match running {
            Some(s) if s.started => {
                s.waiting = Some(frame);
                if !std::mem::replace(&mut s.live, true) {
                    self.sharing_changed();
                }
            }
            Some(s) => {
                s.started = true;
                self.capture_frame(session, frame);
            }
            None => frame.fail(CaptureFailureReason::Stopped),
        }
    }

    fn session_destroyed(&mut self, session: SessionRef) {
        self.capture
            .sessions
            .retain(|s| s.session.as_ref() != session);
        self.capture.ended = Some(Instant::now());
        self.sharing_changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgba_becomes_bgra_with_stride() {
        let src = [1, 2, 3, 4, 5, 6, 7, 8];
        let mut dst = [0u8; 12];
        copy_rgba_to_argb(&src, 1, 2, &mut dst, 6);
        assert_eq!(dst, [3, 2, 1, 255, 0, 0, 7, 6, 5, 255, 0, 0]);
    }
}
