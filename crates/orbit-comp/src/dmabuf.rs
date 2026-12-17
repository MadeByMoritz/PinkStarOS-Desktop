// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The `zwp_linux_dmabuf_v1` global: GPU buffers of clients.
//!
//! Clients learn from the feedback of this global which GPU the compositor
//! renders with (the main device) and which formats it can sample. Without
//! it Mesa finds no render node, and everything that draws with EGL or
//! Vulkan (browsers, GTK 4, Qt Quick, XWayland with Glamor) falls back to
//! software rendering.
//!
//! The global is implemented here instead of using the one of Smithay,
//! because that one is always announced in version 6, where the
//! `main_device` event is no longer sent. GTK up to at least 4.18 binds
//! whatever version is announced and dereferences a null pointer when the
//! feedback arrives without `main_device`, so every GTK 4 program crashed
//! on start. Version 5 has the same features for clients and is what the
//! other compositors announce. The buffers themselves are Smithay's
//! `Dmabuf` objects, so renderer and scan-out handle them as usual.

use std::os::fd::OwnedFd;
use std::sync::{Arc, Mutex};

use smithay::backend::allocator::dmabuf::{Dmabuf, DmabufFlags, MAX_PLANES};
use smithay::backend::allocator::{Format, Fourcc, Modifier};
use smithay::reexports::wayland_protocols::wp::linux_dmabuf::zv1::server::{
    zwp_linux_buffer_params_v1::{self, ZwpLinuxBufferParamsV1},
    zwp_linux_dmabuf_feedback_v1::{TrancheFlags, ZwpLinuxDmabufFeedbackV1},
    zwp_linux_dmabuf_v1::{self, ZwpLinuxDmabufV1},
};
use smithay::reexports::wayland_server::backend::GlobalId;
use smithay::reexports::wayland_server::protocol::wl_buffer::WlBuffer;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{
    Client, DataInit, DisplayHandle, New, Resource, WEnum, Weak,
};
use smithay::wayland::compositor::{with_states, SurfaceData};
use smithay::wayland::dmabuf::{DmabufFeedback, DmabufFeedbackBuilder};
use smithay::wayland::{Dispatch2, GlobalDispatch2};
use tracing::{debug, info, warn};

use crate::state::Comp;

/// Highest protocol version offered, see the module documentation.
const VERSION: u32 = 5;

/// Which feedback a surface gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preference {
    /// Formats the renderer samples from.
    Render,
    /// Formats the primary plane can show directly come first.
    Scanout,
}

/// The feedback sent to clients.
#[derive(Debug, Clone)]
pub struct Feedbacks {
    pub render: DmabufFeedback,
    /// Missing when no plane formats are known (headless).
    pub scanout: Option<DmabufFeedback>,
}

impl Feedbacks {
    /// Feedback for the GPU `device` with the formats the renderer can
    /// import and, for fullscreen windows, the formats of the primary plane.
    pub fn new(
        device: libc::dev_t,
        render_formats: &[Format],
        scanout_formats: &[Format],
    ) -> Result<Self, String> {
        let render = DmabufFeedbackBuilder::new(device, render_formats.iter().copied())
            .build()
            .map_err(|e| format!("cannot create the dmabuf format table: {e}"))?;
        // Only formats that can also be composited: a window may leave
        // direct scan-out at any time (a notification on top is enough).
        let direct = scanout_subset(render_formats, scanout_formats);
        let scanout = if direct.is_empty() {
            None
        } else {
            DmabufFeedbackBuilder::new(device, render_formats.iter().copied())
                .add_preference_tranche(device, TrancheFlags::Scanout, direct, 4..=VERSION)
                .build()
                .ok()
        };
        Ok(Self { render, scanout })
    }

    fn get(&self, preference: Preference) -> &DmabufFeedback {
        match (preference, &self.scanout) {
            (Preference::Scanout, Some(f)) => f,
            _ => &self.render,
        }
    }
}

/// The scan-out formats the renderer can also sample.
fn scanout_subset(render: &[Format], scanout: &[Format]) -> Vec<Format> {
    scanout
        .iter()
        .copied()
        .filter(|f| render.contains(f))
        .collect()
}

/// State shared by the global and everything bound from it.
#[derive(Debug)]
struct Shared {
    formats: Vec<Format>,
    feedbacks: Mutex<Feedbacks>,
}

/// The global as kept by the compositor.
#[derive(Debug)]
pub struct DmabufGlobal {
    shared: Arc<Shared>,
    id: GlobalId,
}

impl DmabufGlobal {
    /// Announce the global. `formats` are the formats the renderer imports.
    pub fn new(dh: &DisplayHandle, formats: Vec<Format>, feedbacks: Feedbacks) -> Self {
        let shared = Arc::new(Shared {
            formats,
            feedbacks: Mutex::new(feedbacks),
        });
        let id = dh.create_global::<Comp, ZwpLinuxDmabufV1, _>(VERSION, GlobalData(shared.clone()));
        info!(
            version = VERSION,
            formats = shared.formats.len(),
            "dmabuf global with feedback"
        );
        Self { shared, id }
    }

    pub fn id(&self) -> &GlobalId {
        &self.id
    }

    /// Replace the scan-out formats, once the planes of an output are known.
    pub fn set_feedbacks(&self, feedbacks: Feedbacks) {
        if let Ok(mut current) = self.shared.feedbacks.lock() {
            *current = feedbacks;
        }
    }

    /// Tell the feedback objects of `surface` which formats to prefer from
    /// now on. Nothing is sent while the preference stays the same.
    pub fn prefer(&self, surface: &WlSurface, states: &SurfaceData, preference: Preference) {
        let Some(tracked) = states.data_map.get::<SurfaceFeedback>() else {
            return;
        };
        let Ok(mut tracked) = tracked.0.lock() else {
            return;
        };
        tracked.instances.retain(|weak| weak.upgrade().is_ok());
        if tracked.preference == preference || tracked.instances.is_empty() {
            tracked.preference = preference;
            return;
        }
        tracked.preference = preference;
        let Ok(feedbacks) = self.shared.feedbacks.lock() else {
            return;
        };
        if feedbacks.scanout.is_none() {
            // Both preferences are the same feedback.
            return;
        }
        debug!(surface = ?surface.id(), ?preference, "dmabuf feedback changed");
        for instance in tracked.instances.iter().filter_map(|w| w.upgrade().ok()) {
            feedbacks.get(preference).send(&instance);
        }
    }
}

/// Feedback objects of one surface, in the surface's data map.
struct SurfaceFeedback(Mutex<Tracked>);

struct Tracked {
    preference: Preference,
    instances: Vec<Weak<ZwpLinuxDmabufFeedbackV1>>,
}

pub struct GlobalData(Arc<Shared>);
pub struct BoundData(Arc<Shared>);
pub struct FeedbackData;

impl GlobalDispatch2<ZwpLinuxDmabufV1, Comp> for GlobalData {
    fn bind(
        &self,
        _state: &mut Comp,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<ZwpLinuxDmabufV1>,
        data_init: &mut DataInit<'_, Comp>,
    ) {
        let dmabuf = data_init.init(resource, BoundData(self.0.clone()));
        // Old clients get the formats as events; from version 4 on the
        // feedback objects carry them.
        if dmabuf.version() >= zwp_linux_dmabuf_v1::REQ_GET_DEFAULT_FEEDBACK_SINCE {
            return;
        }
        let with_modifiers = dmabuf.version() >= zwp_linux_dmabuf_v1::EVT_MODIFIER_SINCE;
        let mut plain: Vec<Fourcc> = Vec::new();
        for format in &self.0.formats {
            if with_modifiers {
                let modifier: u64 = format.modifier.into();
                dmabuf.modifier(format.code as u32, (modifier >> 32) as u32, modifier as u32);
            } else if matches!(format.modifier, Modifier::Invalid | Modifier::Linear)
                && !plain.contains(&format.code)
            {
                plain.push(format.code);
                dmabuf.format(format.code as u32);
            }
        }
    }
}

impl Dispatch2<ZwpLinuxDmabufV1, Comp> for BoundData {
    fn request(
        &self,
        _state: &mut Comp,
        _client: &Client,
        _resource: &ZwpLinuxDmabufV1,
        request: zwp_linux_dmabuf_v1::Request,
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Comp>,
    ) {
        match request {
            zwp_linux_dmabuf_v1::Request::CreateParams { params_id } => {
                data_init.init(
                    params_id,
                    ParamsData {
                        shared: self.0.clone(),
                        pending: Mutex::new(Some(Vec::new())),
                    },
                );
            }
            zwp_linux_dmabuf_v1::Request::GetDefaultFeedback { id } => {
                let feedback = data_init.init(id, FeedbackData);
                if let Ok(feedbacks) = self.0.feedbacks.lock() {
                    feedbacks.render.send(&feedback);
                }
            }
            zwp_linux_dmabuf_v1::Request::GetSurfaceFeedback { id, surface } => {
                let feedback = data_init.init(id, FeedbackData);
                let preference = with_states(&surface, |states| {
                    let tracked = states.data_map.get_or_insert_threadsafe(|| {
                        SurfaceFeedback(Mutex::new(Tracked {
                            preference: Preference::Render,
                            instances: Vec::new(),
                        }))
                    });
                    match tracked.0.lock() {
                        Ok(mut tracked) => {
                            tracked.instances.push(feedback.downgrade());
                            tracked.preference
                        }
                        Err(_) => Preference::Render,
                    }
                });
                if let Ok(feedbacks) = self.0.feedbacks.lock() {
                    feedbacks.get(preference).send(&feedback);
                }
            }
            // `destroy` needs no action; newer requests do not exist in the
            // versions offered.
            _ => {}
        }
    }
}

impl Dispatch2<ZwpLinuxDmabufFeedbackV1, Comp> for FeedbackData {
    fn request(
        &self,
        _state: &mut Comp,
        _client: &Client,
        _resource: &ZwpLinuxDmabufFeedbackV1,
        _request: <ZwpLinuxDmabufFeedbackV1 as Resource>::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Comp>,
    ) {
        // Only `destroy` exists; dead instances are dropped from the
        // surface's list when the preference is updated next.
    }
}

/// One plane as added by the client.
#[derive(Debug)]
struct PendingPlane {
    fd: OwnedFd,
    index: u32,
    offset: u32,
    stride: u32,
    modifier: Modifier,
}

pub struct ParamsData {
    shared: Arc<Shared>,
    /// Planes added so far; `None` once a buffer was created from them.
    pending: Mutex<Option<Vec<PendingPlane>>>,
}

/// Why a set of planes cannot become a buffer.
#[derive(Debug, PartialEq, Eq)]
enum ParamsError {
    Format(String),
    Dimensions,
    Incomplete,
    OutOfBounds(String),
}

/// Geometry of one plane, without the file descriptor, for validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PlaneLayout {
    index: u32,
    offset: u32,
    stride: u32,
    modifier: Modifier,
    /// Size of the underlying file when it can be asked for.
    file_size: Option<u64>,
}

/// Check a buffer description against the offered formats and the planes
/// against each other. Returns the format with its modifier.
fn validate(
    offered: &[Format],
    width: i32,
    height: i32,
    format: u32,
    planes: &[PlaneLayout],
) -> Result<Format, ParamsError> {
    let code = Fourcc::try_from(format)
        .map_err(|_| ParamsError::Format(format!("unknown format {format:#x}")))?;
    if width < 1 || height < 1 {
        return Err(ParamsError::Dimensions);
    }
    // Planes 0..n must all be there, each once (duplicates are refused when
    // they are added).
    if planes.is_empty() || (0..planes.len() as u32).any(|i| !planes.iter().any(|p| p.index == i)) {
        return Err(ParamsError::Incomplete);
    }
    let modifier = planes[0].modifier;
    if planes.iter().any(|p| p.modifier != modifier) {
        return Err(ParamsError::Format(
            "planes with different modifiers".into(),
        ));
    }
    if !offered.contains(&Format { code, modifier }) {
        return Err(ParamsError::Format(format!(
            "format {code:?} with modifier {modifier:?} is not offered"
        )));
    }
    for p in planes {
        let end = u64::from(p.stride) * height as u64 + u64::from(p.offset);
        if end > u64::from(u32::MAX) {
            return Err(ParamsError::OutOfBounds(format!(
                "size overflow in plane {}",
                p.index
            )));
        }
        if let Some(size) = p.file_size {
            // The kernel may hand out sizes of zero for some buffers; only
            // planes that clearly start outside the file are refused.
            if size > 0 && u64::from(p.offset) + u64::from(p.stride) > size {
                return Err(ParamsError::OutOfBounds(format!(
                    "plane {} lies outside its file",
                    p.index
                )));
            }
        }
    }
    Ok(Format { code, modifier })
}

impl ParamsData {
    /// Build the buffer described by the planes added so far. Protocol
    /// errors are posted on `params`; `None` means no buffer.
    fn build(
        &self,
        params: &ZwpLinuxBufferParamsV1,
        width: i32,
        height: i32,
        format: u32,
        flags: WEnum<zwp_linux_buffer_params_v1::Flags>,
    ) -> Option<Dmabuf> {
        let Some(mut planes) = self.pending.lock().ok().and_then(|mut p| p.take()) else {
            params.post_error(
                zwp_linux_buffer_params_v1::Error::AlreadyUsed,
                "the parameters were already used to create a buffer",
            );
            return None;
        };
        planes.sort_by_key(|p| p.index);
        let layouts: Vec<PlaneLayout> = planes
            .iter()
            .map(|p| PlaneLayout {
                index: p.index,
                offset: p.offset,
                stride: p.stride,
                modifier: p.modifier,
                file_size: rustix::fs::fstat(&p.fd)
                    .ok()
                    .and_then(|s| u64::try_from(s.st_size).ok()),
            })
            .collect();
        let format = match validate(&self.shared.formats, width, height, format, &layouts) {
            Ok(f) => f,
            Err(e) => {
                let (code, text) = match e {
                    ParamsError::Format(text) => {
                        (zwp_linux_buffer_params_v1::Error::InvalidFormat, text)
                    }
                    ParamsError::Dimensions => (
                        zwp_linux_buffer_params_v1::Error::InvalidDimensions,
                        "width and height must be positive".to_owned(),
                    ),
                    ParamsError::Incomplete => (
                        zwp_linux_buffer_params_v1::Error::Incomplete,
                        "planes are missing".to_owned(),
                    ),
                    ParamsError::OutOfBounds(text) => {
                        (zwp_linux_buffer_params_v1::Error::OutOfBounds, text)
                    }
                };
                params.post_error(code, text);
                return None;
            }
        };
        let flags = match flags {
            WEnum::Value(f) => DmabufFlags::from_bits_truncate(f.bits()),
            WEnum::Unknown(_) => DmabufFlags::empty(),
        };
        let mut builder = Dmabuf::builder((width, height), format.code, format.modifier, flags);
        for plane in planes {
            builder.add_plane(plane.fd, plane.offset, plane.stride);
        }
        builder.build()
    }
}

impl Dispatch2<ZwpLinuxBufferParamsV1, Comp> for ParamsData {
    fn request(
        &self,
        state: &mut Comp,
        client: &Client,
        params: &ZwpLinuxBufferParamsV1,
        request: zwp_linux_buffer_params_v1::Request,
        dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Comp>,
    ) {
        match request {
            zwp_linux_buffer_params_v1::Request::Add {
                fd,
                plane_idx,
                offset,
                stride,
                modifier_hi,
                modifier_lo,
            } => {
                let Ok(mut pending) = self.pending.lock() else {
                    return;
                };
                let Some(planes) = pending.as_mut() else {
                    params.post_error(
                        zwp_linux_buffer_params_v1::Error::AlreadyUsed,
                        "the parameters were already used to create a buffer",
                    );
                    return;
                };
                if plane_idx as usize >= MAX_PLANES {
                    params.post_error(
                        zwp_linux_buffer_params_v1::Error::PlaneIdx,
                        format!("plane index {plane_idx} is out of bounds"),
                    );
                    return;
                }
                if planes.iter().any(|p| p.index == plane_idx) {
                    params.post_error(
                        zwp_linux_buffer_params_v1::Error::PlaneSet,
                        format!("plane {plane_idx} was already added"),
                    );
                    return;
                }
                planes.push(PendingPlane {
                    fd,
                    index: plane_idx,
                    offset,
                    stride,
                    modifier: Modifier::from(
                        (u64::from(modifier_hi) << 32) | u64::from(modifier_lo),
                    ),
                });
            }
            zwp_linux_buffer_params_v1::Request::Create {
                width,
                height,
                format,
                flags,
            } => {
                let Some(dmabuf) = self.build(params, width, height, format, flags) else {
                    return;
                };
                if !crate::backend::import_dmabuf(state, &dmabuf) {
                    params.failed();
                    return;
                }
                match client.create_resource::<WlBuffer, Dmabuf, Comp>(dh, 1, dmabuf) {
                    Ok(buffer) => params.created(&buffer),
                    Err(e) => {
                        warn!("cannot create the wl_buffer of a dmabuf: {e}");
                        params.failed();
                    }
                }
            }
            zwp_linux_buffer_params_v1::Request::CreateImmed {
                buffer_id,
                width,
                height,
                format,
                flags,
            } => {
                let Some(dmabuf) = self.build(params, width, height, format, flags) else {
                    return;
                };
                let importable = crate::backend::import_dmabuf(state, &dmabuf);
                // The object must exist either way; a buffer that cannot be
                // imported is a fatal error for the client by protocol.
                data_init.init(buffer_id, dmabuf);
                if !importable {
                    params.post_error(
                        zwp_linux_buffer_params_v1::Error::InvalidWlBuffer,
                        "the buffer cannot be imported",
                    );
                }
            }
            // `destroy` needs no action.
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ARGB: u32 = Fourcc::Argb8888 as u32;

    fn offered() -> Vec<Format> {
        vec![
            Format {
                code: Fourcc::Argb8888,
                modifier: Modifier::Linear,
            },
            Format {
                code: Fourcc::Argb8888,
                modifier: Modifier::I915_y_tiled,
            },
            Format {
                code: Fourcc::Nv12,
                modifier: Modifier::Linear,
            },
        ]
    }

    fn plane(index: u32, modifier: Modifier) -> PlaneLayout {
        PlaneLayout {
            index,
            offset: 0,
            stride: 400,
            modifier,
            file_size: Some(400 * 100),
        }
    }

    #[test]
    fn a_plain_buffer_is_accepted() {
        let f = validate(&offered(), 100, 100, ARGB, &[plane(0, Modifier::Linear)]);
        assert_eq!(
            f,
            Ok(Format {
                code: Fourcc::Argb8888,
                modifier: Modifier::Linear
            })
        );
    }

    #[test]
    fn formats_and_modifiers_must_be_offered() {
        let planes = [plane(0, Modifier::I915_x_tiled)];
        assert!(matches!(
            validate(&offered(), 100, 100, ARGB, &planes),
            Err(ParamsError::Format(_))
        ));
        assert!(matches!(
            validate(
                &offered(),
                100,
                100,
                0x1234_5678,
                &[plane(0, Modifier::Linear)]
            ),
            Err(ParamsError::Format(_))
        ));
        let xrgb = Fourcc::Xrgb8888 as u32;
        assert!(matches!(
            validate(&offered(), 100, 100, xrgb, &[plane(0, Modifier::Linear)]),
            Err(ParamsError::Format(_))
        ));
    }

    #[test]
    fn sizes_and_planes_are_checked() {
        let one = [plane(0, Modifier::Linear)];
        assert_eq!(
            validate(&offered(), 0, 100, ARGB, &one),
            Err(ParamsError::Dimensions)
        );
        assert_eq!(
            validate(&offered(), 100, 100, ARGB, &[]),
            Err(ParamsError::Incomplete)
        );
        // Plane 1 without plane 0.
        assert_eq!(
            validate(&offered(), 100, 100, ARGB, &[plane(1, Modifier::Linear)]),
            Err(ParamsError::Incomplete)
        );
        let mixed = [plane(0, Modifier::Linear), plane(1, Modifier::I915_y_tiled)];
        assert!(matches!(
            validate(&offered(), 100, 100, Fourcc::Nv12 as u32, &mixed),
            Err(ParamsError::Format(_))
        ));
        let outside = [PlaneLayout {
            offset: 400 * 100,
            ..plane(0, Modifier::Linear)
        }];
        assert!(matches!(
            validate(&offered(), 100, 100, ARGB, &outside),
            Err(ParamsError::OutOfBounds(_))
        ));
        let huge = [PlaneLayout {
            stride: u32::MAX,
            file_size: None,
            ..plane(0, Modifier::Linear)
        }];
        assert!(matches!(
            validate(&offered(), 100, 100, ARGB, &huge),
            Err(ParamsError::OutOfBounds(_))
        ));
    }

    #[test]
    fn scanout_formats_must_be_renderable() {
        let render = offered();
        let planes = [
            Format {
                code: Fourcc::Argb8888,
                modifier: Modifier::I915_y_tiled,
            },
            Format {
                code: Fourcc::Xrgb8888,
                modifier: Modifier::Linear,
            },
        ];
        assert_eq!(scanout_subset(&render, &planes), vec![planes[0]]);
        assert!(scanout_subset(&render, &[]).is_empty());
    }
}
