// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Shared memory buffers of one surface.
//!
//! The kit keeps its own frame and reports the rectangles it repainted.
//! Each present copies only those into a free buffer, plus whatever the
//! buffer missed since it was last used (its age), so a hover that repaints
//! one button copies a few kilobytes, not the whole window.

use std::collections::VecDeque;

use smithay_client_toolkit::compositor::FrameCallbackData;
use smithay_client_toolkit::reexports::client::protocol::{wl_shm, wl_surface::WlSurface};
use smithay_client_toolkit::reexports::client::QueueHandle;
use smithay_client_toolkit::reexports::protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::WpFractionalScaleV1;
use smithay_client_toolkit::reexports::protocols::wp::viewporter::client::wp_viewport::WpViewport;
use smithay_client_toolkit::shm::slot::{Buffer, SlotPool};
use tiny_skia::Pixmap;

use super::{Error, Runtime};
use crate::geom::IRect;

/// More buffers than this only happen when the compositor holds on to
/// them; then the window waits instead of allocating.
const MAX_BUFFERS: usize = 3;
/// Damage of this many past frames is kept for buffer ages.
const MAX_HISTORY: usize = 4;

/// Byte order of the buffers. tiny-skia stores RGBA in memory, which is
/// `ABGR8888` on little-endian machines; `ARGB8888` (always supported)
/// needs red and blue swapped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PixelFormat {
    Abgr,
    Argb,
}

impl PixelFormat {
    pub(super) fn choose(formats: &[wl_shm::Format]) -> Self {
        if formats.contains(&wl_shm::Format::Abgr8888) {
            Self::Abgr
        } else {
            Self::Argb
        }
    }

    fn wl(self) -> wl_shm::Format {
        match self {
            Self::Abgr => wl_shm::Format::Abgr8888,
            Self::Argb => wl_shm::Format::Argb8888,
        }
    }
}

struct Slot {
    buffer: Buffer,
    /// Number of the frame the buffer holds; 0 for a new buffer.
    drawn: u64,
}

/// Output state of one surface: buffers, damage history, scaling objects
/// and the pending frame callback.
pub(super) struct Canvas {
    pub surface: WlSurface,
    pub viewport: Option<WpViewport>,
    pub fractional: Option<WpFractionalScaleV1>,
    /// A frame callback is outstanding; the next present waits for it.
    pub frame_pending: bool,
    /// A buffer has been committed, the surface is mapped.
    pub mapped: bool,
    slots: Vec<Slot>,
    size: (u32, u32),
    frame: u64,
    history: VecDeque<Vec<IRect>>,
    /// Logical size and buffer scale last told to the compositor.
    scaled: Option<((i32, i32), i32)>,
}

impl Canvas {
    pub(super) fn new(
        surface: WlSurface,
        viewport: Option<WpViewport>,
        fractional: Option<WpFractionalScaleV1>,
    ) -> Self {
        Self {
            surface,
            viewport,
            fractional,
            frame_pending: false,
            mapped: false,
            slots: Vec::new(),
            size: (0, 0),
            frame: 0,
            history: VecDeque::new(),
            scaled: None,
        }
    }

    /// Tell the compositor how buffer pixels map to the logical size:
    /// through the viewport when the window scales fractionally, otherwise
    /// with an integer buffer scale. Only changes are sent; they apply with
    /// the next commit.
    pub(super) fn scale_to(&mut self, logical: (i32, i32), buffer_scale: i32) {
        let logical = (logical.0.max(1), logical.1.max(1));
        let want = (logical, buffer_scale.max(1));
        if self.scaled == Some(want) {
            return;
        }
        match &self.viewport {
            Some(v) => v.set_destination(logical.0, logical.1),
            None => self.surface.set_buffer_scale(want.1),
        }
        self.scaled = Some(want);
    }

    /// Whether a present of a `w`×`h` frame can happen now.
    pub(super) fn ready(&self, pool: &mut SlotPool, w: u32, h: u32) -> bool {
        if self.frame_pending {
            return false;
        }
        (w, h) != self.size
            || self.slots.len() < MAX_BUFFERS
            || self.slots.iter().any(|s| s.buffer.canvas(pool).is_some())
    }

    /// Copy the repainted part of `frame` into a free buffer, attach it
    /// with `damage` and ask for a frame callback. The caller sets the
    /// scale and commits. Returns the number of bytes copied, `None` when
    /// every buffer is still in use.
    pub(super) fn present(
        &mut self,
        pool: &mut SlotPool,
        format: PixelFormat,
        qh: &QueueHandle<Runtime>,
        frame: &Pixmap,
        damage: &[IRect],
    ) -> Result<Option<usize>, Error> {
        let (w, h) = (frame.width(), frame.height());
        if (w, h) != self.size {
            self.slots.clear();
            self.history.clear();
            self.size = (w, h);
        }
        let stride = w as usize * 4;
        let full = IRect::new(0, 0, w as i32, h as i32);
        let free = self
            .slots
            .iter()
            .enumerate()
            .filter(|(_, s)| s.buffer.canvas(pool).is_some())
            .max_by_key(|(_, s)| s.drawn)
            .map(|(i, _)| i);
        let index = match free {
            Some(i) => i,
            None if self.slots.len() < MAX_BUFFERS => {
                let (buffer, _) = pool
                    .create_buffer(w as i32, h as i32, stride as i32, format.wl())
                    .map_err(|e| Error::Buffer(e.to_string()))?;
                self.slots.push(Slot { buffer, drawn: 0 });
                self.slots.len() - 1
            }
            None => return Ok(None),
        };
        let slot = &mut self.slots[index];
        let drawn = (slot.drawn > 0).then_some(slot.drawn);
        let rects = repair(&self.history, self.frame, drawn, damage, full);
        let Some(canvas) = slot.buffer.canvas(pool) else {
            return Ok(None);
        };
        let copied = copy_rects(
            frame.data(),
            canvas,
            stride,
            &rects,
            format == PixelFormat::Argb,
        );
        let damaged: Vec<IRect> = damage
            .iter()
            .map(|r| r.intersect(&full))
            .filter(|r| !r.is_empty())
            .collect();
        for r in &damaged {
            self.surface.damage_buffer(r.x, r.y, r.w, r.h);
        }
        slot.buffer
            .attach_to(&self.surface)
            .map_err(|e| Error::Buffer(e.to_string()))?;
        self.frame += 1;
        slot.drawn = self.frame;
        self.history.push_front(damaged);
        self.history.truncate(MAX_HISTORY);
        self.surface
            .frame(qh, FrameCallbackData(self.surface.clone()));
        self.frame_pending = true;
        self.mapped = true;
        Ok(Some(copied))
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        if let Some(v) = self.viewport.take() {
            v.destroy();
        }
        if let Some(f) = self.fractional.take() {
            f.destroy();
        }
    }
}

/// Rectangles to copy into a buffer that holds frame `drawn` (`None` for a
/// new buffer) so that it shows the frame after `current`: this frame's
/// damage plus the damage of every frame the buffer missed.
fn repair(
    history: &VecDeque<Vec<IRect>>,
    current: u64,
    drawn: Option<u64>,
    damage: &[IRect],
    full: IRect,
) -> Vec<IRect> {
    let Some(drawn) = drawn else {
        return vec![full];
    };
    let missed = current.saturating_sub(drawn) as usize;
    if missed > history.len() {
        return vec![full];
    }
    let mut rects: Vec<IRect> = damage.to_vec();
    for past in history.iter().take(missed) {
        rects.extend_from_slice(past);
    }
    let rects: Vec<IRect> = rects
        .into_iter()
        .map(|r| r.intersect(&full))
        .filter(|r| !r.is_empty())
        .collect();
    merge(rects)
}

/// Drop rectangles that another one already covers, so overlapping damage
/// of consecutive frames is not copied twice.
fn merge(mut rects: Vec<IRect>) -> Vec<IRect> {
    rects.sort_by_key(|r| std::cmp::Reverse(r.area()));
    let mut out: Vec<IRect> = Vec::with_capacity(rects.len());
    for r in rects {
        if !out.iter().any(|o| o.contains_rect(&r)) {
            out.push(r);
        }
    }
    out
}

/// Copy `rects` of an RGBA frame into a buffer of the same size and
/// return the bytes copied; `swizzle` swaps red and blue on the way.
fn copy_rects(src: &[u8], dst: &mut [u8], stride: usize, rects: &[IRect], swizzle: bool) -> usize {
    let mut copied = 0;
    for r in rects {
        let (Ok(x), Ok(y), Ok(w), Ok(h)) = (
            usize::try_from(r.x),
            usize::try_from(r.y),
            usize::try_from(r.w),
            usize::try_from(r.h),
        ) else {
            continue;
        };
        for row in y..y + h {
            let start = row * stride + x * 4;
            let end = start + w * 4;
            let (Some(from), Some(to)) = (src.get(start..end), dst.get_mut(start..end)) else {
                continue;
            };
            if swizzle {
                for (d, s) in to
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(from.as_chunks::<4>().0)
                {
                    *d = [s[2], s[1], s[0], s[3]];
                }
            } else {
                to.copy_from_slice(from);
            }
            copied += end - start;
        }
    }
    copied
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: IRect = IRect::new(0, 0, 100, 50);

    #[test]
    fn new_buffers_get_everything() {
        let h = VecDeque::new();
        assert_eq!(repair(&h, 0, None, &[], FULL), vec![FULL]);
    }

    #[test]
    fn old_buffers_get_what_they_missed() {
        let a = IRect::new(0, 0, 10, 10);
        let b = IRect::new(20, 0, 10, 10);
        let c = IRect::new(40, 0, 10, 10);
        // Newest first: frame 3 damaged c, frame 2 b, frame 1 a.
        let h: VecDeque<Vec<IRect>> = vec![vec![c], vec![b], vec![a]].into();
        let d = IRect::new(60, 0, 10, 10);
        // The buffer shows frame 2, so it misses frame 3 (c).
        let mut got = repair(&h, 3, Some(2), &[d], FULL);
        got.sort_by_key(|r| r.x);
        assert_eq!(got, vec![c, d]);
        // The buffer of the previous frame only needs the new damage.
        assert_eq!(repair(&h, 3, Some(3), &[d], FULL), vec![d]);
        // Older than the history: everything.
        assert_eq!(repair(&h, 9, Some(2), &[d], FULL), vec![FULL]);
    }

    #[test]
    fn covered_rectangles_are_copied_once() {
        let big = IRect::new(0, 0, 50, 50);
        let small = IRect::new(10, 10, 5, 5);
        let h: VecDeque<Vec<IRect>> = vec![vec![small]].into();
        assert_eq!(repair(&h, 2, Some(1), &[big], FULL), vec![big]);
    }

    #[test]
    fn copies_only_the_rectangles() {
        let stride = 4 * 4;
        let src: Vec<u8> = (0..4 * 4 * 3).map(|i| i as u8).collect();
        let mut dst = vec![0u8; src.len()];
        let n = copy_rects(&src, &mut dst, stride, &[IRect::new(1, 1, 2, 1)], false);
        assert_eq!(n, 8);
        assert_eq!(&dst[20..28], &src[20..28]);
        assert!(dst[..20].iter().all(|&b| b == 0));
        assert!(dst[28..].iter().all(|&b| b == 0));
    }

    #[test]
    fn swizzle_swaps_red_and_blue() {
        let src = [1u8, 2, 3, 4];
        let mut dst = [0u8; 4];
        copy_rects(&src, &mut dst, 4, &[IRect::new(0, 0, 1, 1)], true);
        assert_eq!(dst, [3, 2, 1, 4]);
    }

    #[test]
    fn rectangles_outside_are_skipped() {
        let src = [7u8; 16];
        let mut dst = [0u8; 16];
        let n = copy_rects(
            &src,
            &mut dst,
            8,
            &[IRect::new(-1, 0, 1, 1), IRect::new(1, 5, 1, 1)],
            false,
        );
        assert_eq!(n, 0);
    }

    #[test]
    fn prefers_abgr() {
        use wl_shm::Format;
        assert_eq!(
            PixelFormat::choose(&[Format::Argb8888, Format::Abgr8888]),
            PixelFormat::Abgr
        );
        assert_eq!(PixelFormat::choose(&[Format::Argb8888]), PixelFormat::Argb);
    }
}
