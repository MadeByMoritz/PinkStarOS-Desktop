// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Independent, input-transparent video planes. The parent only commits
//! when placement changes. A dropped buffer stays alive until wl_release.
use super::{Ignore, Runtime, Window};
use crate::geom::Rect;
pub(super) use smithay_client_toolkit::reexports::{
    client::protocol::{wl_subcompositor::WlSubcompositor, wl_subsurface::WlSubsurface},
    protocols::wp::{
        idle_inhibit::zv1::client::{
            zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1,
            zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1,
        },
        linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1 as params,
    },
};
use smithay_client_toolkit::{
    compositor::Region,
    dispatch2::Dispatch2,
    reexports::{
        client::{
            globals::GlobalList,
            protocol::{wl_buffer, wl_shm, wl_surface::WlSurface},
            Connection, QueueHandle,
        },
        protocols::wp::{
            linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1 as dma,
            viewporter::client::wp_viewport::WpViewport,
        },
    },
    shm::slot::Buffer,
};
use std::{
    os::fd::BorrowedFd,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

const XRGB: u32 = u32::from_le_bytes(*b"XR24");
pub(super) struct Protocols {
    sub: Option<WlSubcompositor>,
    idle: Option<ZwpIdleInhibitManagerV1>,
    dma: Option<dma::ZwpLinuxDmabufV1>,
    linear: Arc<AtomicBool>,
    pub(super) hidden: Option<Window>,
}
struct Formats(Arc<AtomicBool>);
impl Dispatch2<dma::ZwpLinuxDmabufV1, Runtime> for Formats {
    fn event(
        &self,
        _: &mut Runtime,
        _: &dma::ZwpLinuxDmabufV1,
        e: dma::Event,
        _: &Connection,
        _: &QueueHandle<Runtime>,
    ) {
        if matches!(
            e,
            dma::Event::Modifier {
                format: XRGB,
                modifier_hi: 0,
                modifier_lo: 0
            }
        ) {
            self.0.store(true, Ordering::Relaxed)
        }
    }
}
struct Hold(Mutex<Option<Box<dyn Send>>>);
impl Dispatch2<wl_buffer::WlBuffer, Runtime> for Hold {
    fn event(
        &self,
        _: &mut Runtime,
        b: &wl_buffer::WlBuffer,
        _: wl_buffer::Event,
        _: &Connection,
        _: &QueueHandle<Runtime>,
    ) {
        b.destroy();
        if let Ok(mut frame) = self.0.lock() {
            frame.take();
        }
    }
}
impl Protocols {
    pub(super) fn bind(list: &GlobalList, q: &QueueHandle<Runtime>) -> Self {
        let linear = Arc::new(AtomicBool::new(false));
        Self {
            sub: list.bind(q, 1..=1, Ignore).ok(),
            idle: list.bind(q, 1..=1, Ignore).ok(),
            dma: list.bind(q, 3..=3, Formats(linear.clone())).ok(),
            linear,
            hidden: None,
        }
    }
}
pub struct VideoPlane {
    surface: WlSurface,
    buffers: Vec<Buffer>,
    size: (u32, u32),
    parent: WlSurface,
    sub: WlSubsurface,
    viewport: WpViewport,
    inhibit: Option<ZwpIdleInhibitorV1>,
    position: Option<(i32, i32, i32, i32)>,
}
impl Runtime {
    pub fn video_plane(&self, w: Window) -> Option<VideoPlane> {
        let parent = self.entry(w)?.surface().clone();
        let subs = self.g.video.sub.as_ref()?;
        let vp = self.g.viewporter.as_ref()?;
        let region = Region::new(&self.g.compositor).ok()?;
        let surface = self.g.compositor.create_surface(&self.qh);
        surface.set_input_region(Some(region.wl_region()));
        let sub = subs.get_subsurface(&surface, &parent, &self.qh, Ignore);
        sub.set_desync();
        let viewport = vp.get_viewport(&surface, &self.qh, Ignore);
        Some(VideoPlane {
            surface,
            parent,
            sub,
            viewport,
            inhibit: None,
            position: None,
            buffers: Vec::new(),
            size: (0, 0),
        })
    }
    pub fn hide_pointer(&mut self, w: Window, hide: bool) {
        if hide {
            self.g.video.hidden = Some(w)
        } else if self.g.video.hidden == Some(w) {
            self.g.video.hidden = None
        }
    }
    pub fn supports_linear_video(&self) -> bool {
        self.g.video.linear.load(Ordering::Relaxed)
    }
}
impl VideoPlane {
    pub fn inhibit_idle(&mut self, rt: &Runtime, active: bool) {
        if active && self.inhibit.is_none() {
            self.inhibit =
                rt.g.video
                    .idle
                    .as_ref()
                    .map(|m| m.create_inhibitor(&self.parent, &rt.qh, Ignore))
        }
        if !active {
            if let Some(i) = self.inhibit.take() {
                i.destroy()
            }
        }
    }
    pub fn place(&mut self, r: Rect, width: u32, height: u32) {
        let scale = (r.w / width.max(1) as f32).min(r.h / height.max(1) as f32);
        let w = (width as f32 * scale).round().max(1.);
        let h = (height as f32 * scale).round().max(1.);
        let pos = (
            (r.x + (r.w - w) / 2.).round() as i32,
            (r.y + (r.h - h) / 2.).round() as i32,
            w as i32,
            h as i32,
        );
        if self.position != Some(pos) {
            self.sub.set_position(pos.0, pos.1);
            self.viewport.set_destination(pos.2, pos.3);
            self.surface.commit();
            self.parent.commit();
            self.position = Some(pos);
        }
    }
    fn commit(&self, w: i32, h: i32) {
        self.surface.damage_buffer(0, 0, w, h);
        self.surface.commit()
    }
    /// A packed BGRx frame, with optional row padding.
    pub fn present(
        &mut self,
        rt: &mut Runtime,
        size: (u32, u32),
        stride: usize,
        data: &[u8],
    ) -> Option<()> {
        let (w, h) = (i32::try_from(size.0).ok()?, i32::try_from(size.1).ok()?);
        let row = w.checked_mul(4)?;
        if row == 0
            || h == 0
            || stride < row as usize
            || data.len() < stride.checked_mul(h as usize)?
        {
            return None;
        }
        if self.size != size {
            self.buffers.clear();
            self.size = size
        }
        let index = match self
            .buffers
            .iter()
            .position(|b| b.canvas(&mut rt.pool).is_some())
        {
            Some(i) => i,
            None if self.buffers.len() < 3 => {
                let (buffer, _) = rt
                    .pool
                    .create_buffer(w, h, row, wl_shm::Format::Xrgb8888)
                    .ok()?;
                self.buffers.push(buffer);
                self.buffers.len() - 1
            }
            // Never queue unbounded frames behind a suspended compositor.
            None => return Some(()),
        };
        let buffer = &self.buffers[index];
        let dst = buffer.canvas(&mut rt.pool)?;
        if stride == row as usize {
            dst.copy_from_slice(data.get(..dst.len())?)
        } else {
            for (to, from) in dst
                .chunks_exact_mut(row as usize)
                .zip(data.chunks_exact(stride))
            {
                to.copy_from_slice(&from[..row as usize])
            }
        }
        buffer.attach_to(&self.surface).ok()?;
        self.commit(w, h);
        Some(())
    }
    /// Only import a linear XRGB8888 plane advertised by this compositor.
    /// Keep the decoder's frame referenced until the compositor releases it.
    pub fn present_linear(
        &self,
        rt: &Runtime,
        size: (u32, u32),
        stride: u32,
        offset: u32,
        fd: BorrowedFd<'_>,
        frame: impl Send + 'static,
    ) -> Option<()> {
        if !rt.supports_linear_video()
            || size.0 == 0
            || size.1 == 0
            || stride < size.0.checked_mul(4)?
        {
            return None;
        }
        let w = i32::try_from(size.0).ok()?;
        let h = i32::try_from(size.1).ok()?;
        let params = rt.g.video.dma.as_ref()?.create_params(&rt.qh, Ignore);
        params.add(fd, 0, offset, stride, 0, 0);
        let buffer = params.create_immed(
            w,
            h,
            XRGB,
            params::Flags::empty(),
            &rt.qh,
            Hold(Mutex::new(Some(Box::new(frame)))),
        );
        params.destroy();
        self.surface.attach(Some(&buffer), 0, 0);
        self.commit(w, h);
        Some(())
    }
}
impl Drop for VideoPlane {
    fn drop(&mut self) {
        if let Some(i) = self.inhibit.take() {
            i.destroy()
        }
        self.viewport.destroy();
        self.sub.destroy();
        self.surface.destroy();
    }
}
