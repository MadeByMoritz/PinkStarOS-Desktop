// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! ext-image-copy-capture-v1 with output sources: screen capture for other
//! tools (screenshot programs, the desktop portal, recorders).
//!
//! Only shm buffers in ARGB8888/XRGB8888 are offered: a frame is rendered
//! offscreen on request and copied into the client's buffer. Nothing runs
//! while no client asks for a frame. While the session is locked, captures
//! show what the screen shows: the lock surface.

use smithay::output::{Output, WeakOutput};
use smithay::reexports::wayland_server::protocol::wl_shm;
use smithay::utils::{Size, Transform};
use smithay::wayland::image_capture_source::{
    ImageCaptureSource, ImageCaptureSourceHandler, OutputCaptureSourceHandler,
    OutputCaptureSourceState,
};
use smithay::wayland::image_copy_capture::{
    BufferConstraints, CaptureFailureReason, Frame, ImageCopyCaptureHandler, ImageCopyCaptureState,
    Session, SessionRef,
};
use tracing::debug;

use crate::state::Comp;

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
    pub copy: ImageCopyCaptureState,
    sessions: Vec<Session>,
}

impl CaptureState {
    pub fn new(dh: &smithay::reexports::wayland_server::DisplayHandle) -> Self {
        Self {
            outputs: OutputCaptureSourceState::new::<Comp>(dh),
            copy: ImageCopyCaptureState::new::<Comp>(dh),
            sessions: Vec::new(),
        }
    }
}

fn source_output(source: &ImageCaptureSource) -> Option<Output> {
    source.user_data().get::<WeakOutput>()?.upgrade()
}

impl Comp {
    fn capture_frame(&mut self, session: &SessionRef, frame: Frame) {
        let Some(output) = source_output(&session.source()) else {
            frame.fail(CaptureFailureReason::Stopped);
            return;
        };
        let pixels = crate::backend::capture_with_cursor(self, &output, session.draw_cursor());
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

impl ImageCopyCaptureHandler for Comp {
    fn image_copy_capture_state(&mut self) -> &mut ImageCopyCaptureState {
        &mut self.capture.copy
    }

    fn capture_constraints(&mut self, source: &ImageCaptureSource) -> Option<BufferConstraints> {
        let output = source_output(source)?;
        let size = crate::render::output_physical_size(&output);
        Some(BufferConstraints {
            size: Size::from((size.w, size.h)),
            shm: vec![wl_shm::Format::Argb8888, wl_shm::Format::Xrgb8888],
            dma: None,
        })
    }

    fn new_session(&mut self, session: Session) {
        self.capture.sessions.push(session);
    }

    fn frame(&mut self, session: &SessionRef, frame: Frame) {
        self.capture_frame(session, frame);
    }

    fn session_destroyed(&mut self, session: SessionRef) {
        self.capture.sessions.retain(|s| *s != session);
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
