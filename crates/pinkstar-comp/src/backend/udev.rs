// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Real hardware: DRM/KMS on the primary GPU with GBM buffers, GLES or the
//! Pixman software renderer, libseat for device access and VT switching,
//! libinput for input devices, udev for monitor hotplug.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use smithay::backend::allocator::dmabuf::Dmabuf;
use smithay::backend::allocator::format::FormatSet;
use smithay::backend::allocator::gbm::{GbmAllocator, GbmBufferFlags, GbmDevice};
use smithay::backend::allocator::{Format, Fourcc, Modifier};
use smithay::backend::drm::compositor::FrameFlags;
use smithay::backend::drm::exporter::gbm::GbmFramebufferExporter;
use smithay::backend::drm::output::{DrmOutput, DrmOutputManager, DrmOutputRenderElements};
use smithay::backend::drm::{
    DrmDevice, DrmDeviceFd, DrmEvent, DrmEventMetadata, DrmEventTime, DrmNode, NodeType,
};
use smithay::backend::egl::{EGLContext, EGLDisplay};
use smithay::backend::input::InputEvent;
use smithay::backend::libinput::{LibinputInputBackend, LibinputSessionInterface};
use smithay::backend::renderer::gles::{GlesRenderer, GlesTexture};
use smithay::backend::renderer::pixman::PixmanRenderer;
use smithay::backend::renderer::{
    Bind, ImportAll, ImportDma, ImportMem, ImportMemWl, Renderer, Texture,
};
use smithay::backend::session::libseat::LibSeatSession;
use smithay::backend::session::{Event as SessionEvent, Session};
use smithay::backend::udev::{primary_gpu, UdevBackend, UdevEvent};
use smithay::desktop::utils::OutputPresentationFeedback;
use smithay::output::{Mode as WlMode, Output, PhysicalProperties};
use smithay::reexports::calloop::{EventLoop, RegistrationToken};
use smithay::reexports::drm::control::{connector, crtc, ModeTypeFlags};
use smithay::reexports::input::{self, DeviceCapability, Libinput};
use smithay::reexports::rustix::fs::OFlags;
use smithay::reexports::wayland_protocols::wp::presentation_time::server::wp_presentation_feedback;
use smithay::reexports::wayland_server::backend::GlobalId;
use smithay::utils::{DeviceFd, Transform};
use smithay::wayland::dmabuf::{DmabufFeedbackBuilder, DmabufState};
use smithay::wayland::presentation::Refresh;
use smithay_drm_extras::drm_scanner::{DrmScanEvent, DrmScanner};
use tracing::{debug, error, info, warn};

use super::{frame_duration, Backend, Rendered};
use crate::config::InputConfig;
use crate::render::{self, OutputElement};
use crate::state::Comp;

type Manager = DrmOutputManager<
    GbmAllocator<DrmDeviceFd>,
    GbmFramebufferExporter<DrmDeviceFd>,
    Option<OutputPresentationFeedback>,
    DrmDeviceFd,
>;
type Surface = DrmOutput<
    GbmAllocator<DrmDeviceFd>,
    GbmFramebufferExporter<DrmDeviceFd>,
    Option<OutputPresentationFeedback>,
    DrmDeviceFd,
>;

// Only one instance exists per process, so the size difference between the
// variants does not matter.
#[allow(clippy::large_enum_variant)]
enum Renderers {
    Gles(GlesRenderer),
    Pixman(PixmanRenderer),
}

/// Which CRTC drives an output; stored in the output's user data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CrtcId(crtc::Handle);

struct OutputSurface {
    output: Output,
    drm_output: Surface,
    global: GlobalId,
}

struct Gpu {
    node: DrmNode,
    manager: Manager,
    scanner: DrmScanner,
    surfaces: HashMap<crtc::Handle, OutputSurface>,
    token: RegistrationToken,
}

pub struct UdevData {
    session: LibSeatSession,
    libinput: Libinput,
    input_devices: Vec<input::Device>,
    renderer: Option<Renderers>,
    gpu: Option<Gpu>,
    primary_path: Option<std::path::PathBuf>,
}

impl UdevData {
    pub fn seat_name(&self) -> String {
        self.session.seat()
    }

    pub fn change_vt(&mut self, vt: i32) -> Result<(), String> {
        info!(vt, "switching VT");
        self.session
            .change_vt(vt)
            .map_err(|e| format!("VT switch failed: {e}"))
    }

    pub fn import_dmabuf(&mut self, dmabuf: &Dmabuf) -> bool {
        match self.renderer.as_mut() {
            Some(Renderers::Gles(r)) => r.import_dmabuf(dmabuf, None).is_ok(),
            _ => false,
        }
    }

    pub fn apply_input_config(&mut self, config: &InputConfig) {
        for device in &mut self.input_devices {
            configure_device(device, config);
        }
    }
}

fn configure_device(device: &mut input::Device, config: &InputConfig) {
    if device.config_tap_finger_count() > 0 {
        let _ = device.config_tap_set_enabled(config.tap_to_click);
    }
    if device.config_scroll_has_natural_scroll() {
        let _ = device.config_scroll_set_natural_scroll_enabled(config.natural_scroll);
    }
    if device.config_accel_is_available() {
        let _ = device.config_accel_set_speed(config.pointer_speed);
    }
}

/// Second step of the start-up, run once the compositor state exists.
pub type Finish = Box<dyn FnOnce(&mut Comp) -> Result<(), String>>;

/// Start on real hardware. The session must come from libseat (seatd or
/// logind); see dev/README.md.
pub fn init(event_loop: &mut EventLoop<'static, Comp>) -> Result<(Backend, Finish), String> {
    let (session, notifier) = LibSeatSession::new()
        .map_err(|e| format!("no seat session (seatd or logind needed): {e}"))?;
    let mut libinput =
        Libinput::new_with_udev::<LibinputSessionInterface<LibSeatSession>>(session.clone().into());
    libinput
        .udev_assign_seat(&session.seat())
        .map_err(|()| "cannot assign libinput to the seat".to_owned())?;

    let data = UdevData {
        session,
        libinput: libinput.clone(),
        input_devices: Vec::new(),
        renderer: None,
        gpu: None,
        primary_path: None,
    };

    let lh = event_loop.handle();
    let finish = move |comp: &mut Comp| -> Result<(), String> {
        lh.insert_source(
            LibinputInputBackend::new(libinput.clone()),
            |mut event, _, comp| {
                if let InputEvent::DeviceAdded { device } = &mut event {
                    let config = comp.config.input.clone();
                    configure_device(device, &config);
                    if let Backend::Udev(data) = &mut comp.backend {
                        data.input_devices.push(device.clone());
                    }
                    if device.has_capability(DeviceCapability::Keyboard) {
                        debug!(name = %device.name(), "keyboard added");
                    }
                } else if let InputEvent::DeviceRemoved { device } = &event {
                    if let Backend::Udev(data) = &mut comp.backend {
                        data.input_devices.retain(|d| d != device);
                    }
                }
                comp.process_input(event);
            },
        )
        .map_err(|e| format!("cannot watch libinput: {e}"))?;

        lh.insert_source(notifier, move |event, _, comp| match event {
            SessionEvent::PauseSession => {
                info!("session paused");
                if let Backend::Udev(data) = &mut comp.backend {
                    data.libinput.suspend();
                    if let Some(gpu) = data.gpu.as_mut() {
                        gpu.manager.pause();
                    }
                }
            }
            SessionEvent::ActivateSession => {
                info!("session active");
                if let Backend::Udev(data) = &mut comp.backend {
                    if data.libinput.resume().is_err() {
                        warn!("cannot resume libinput");
                    }
                    if let Some(gpu) = data.gpu.as_mut() {
                        if let Err(e) = gpu.manager.lock().activate(false) {
                            warn!("cannot reactivate DRM device: {e}");
                        }
                    }
                }
                for output in comp.outputs() {
                    super::reset_redraw(comp, &output);
                }
                super::queue_redraw_all(comp);
            }
        })
        .map_err(|e| format!("cannot watch the session: {e}"))?;

        let seat = comp.backend.seat_name();
        let udev = UdevBackend::new(&seat).map_err(|e| format!("udev: {e}"))?;
        let primary = primary_gpu(&seat)
            .ok()
            .flatten()
            .or_else(|| udev.device_list().next().map(|(_, p)| p.to_owned()))
            .ok_or("no GPU found")?;
        info!(gpu = %primary.display(), "primary GPU");
        let node =
            DrmNode::from_path(&primary).map_err(|e| format!("{}: {e}", primary.display()))?;
        add_gpu(comp, node, &primary)?;

        lh.insert_source(udev, |event, _, comp| match event {
            UdevEvent::Changed { device_id } => {
                if let Ok(node) = DrmNode::from_dev_id(device_id) {
                    scan_connectors(comp, node);
                }
            }
            UdevEvent::Added { path, .. } => {
                debug!(path = %path.display(), "additional GPU ignored")
            }
            UdevEvent::Removed { device_id } => {
                let ours = match &comp.backend {
                    Backend::Udev(d) => {
                        d.gpu.as_ref().is_some_and(|g| g.node.dev_id() == device_id)
                    }
                    Backend::Headless(_) => false,
                };
                if ours {
                    remove_gpu(comp);
                }
            }
        })
        .map_err(|e| format!("cannot watch udev: {e}"))?;
        Ok(())
    };
    Ok((Backend::Udev(Box::new(data)), Box::new(finish)))
}

fn data(comp: &mut Comp) -> Option<&mut UdevData> {
    match &mut comp.backend {
        Backend::Udev(d) => Some(d),
        Backend::Headless(_) => None,
    }
}

fn add_gpu(comp: &mut Comp, node: DrmNode, path: &Path) -> Result<(), String> {
    let Some(d) = data(comp) else {
        return Err("not the udev backend".into());
    };
    let fd = d
        .session
        .open(
            path,
            OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK,
        )
        .map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    let fd = DrmDeviceFd::new(DeviceFd::from(fd));
    let (drm, notifier) = DrmDevice::new(fd.clone(), true).map_err(|e| format!("DRM: {e}"))?;
    let gbm = GbmDevice::new(fd).map_err(|e| format!("GBM: {e}"))?;

    let renderer = if std::env::var_os("PINKSTAR_SOFTWARE").is_some() {
        None
    } else {
        // SAFETY: the GBM device stays alive inside the output manager for
        // as long as the display is used.
        match unsafe { EGLDisplay::new(gbm.clone()) }
            .and_then(|display| EGLContext::new(&display))
            .map_err(|e| e.to_string())
            // SAFETY: the context is fresh and owned by the renderer.
            .and_then(|ctx| unsafe { GlesRenderer::new(ctx) }.map_err(|e| e.to_string()))
        {
            Ok(r) => {
                info!("renderer: GLES");
                Some(Renderers::Gles(r))
            }
            Err(e) => {
                warn!("GLES unavailable ({e}), falling back to Pixman");
                None
            }
        }
    };
    let renderer = match renderer {
        Some(r) => r,
        None => Renderers::Pixman(PixmanRenderer::new().map_err(|e| format!("Pixman: {e}"))?),
    };
    let (render_formats, flags) = match &renderer {
        Renderers::Gles(r) => (
            r.egl_context().dmabuf_render_formats().clone(),
            GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT,
        ),
        Renderers::Pixman(_) => (
            [Fourcc::Argb8888, Fourcc::Xrgb8888]
                .into_iter()
                .map(|code| Format {
                    code,
                    modifier: Modifier::Linear,
                })
                .collect::<FormatSet>(),
            GbmBufferFlags::SCANOUT | GbmBufferFlags::LINEAR,
        ),
    };
    let allocator = GbmAllocator::new(gbm.clone(), flags);
    let exporter = GbmFramebufferExporter::new(gbm.clone(), Some(node).into());
    let manager = DrmOutputManager::new(
        drm,
        allocator,
        exporter,
        Some(gbm),
        [Fourcc::Argb8888, Fourcc::Abgr8888],
        render_formats,
    );

    let token = comp
        .lh
        .insert_source(notifier, move |event, metadata, comp| match event {
            DrmEvent::VBlank(crtc) => frame_finish(comp, crtc, metadata),
            DrmEvent::Error(e) => error!("DRM error: {e}"),
        })
        .map_err(|e| format!("cannot watch DRM events: {e}"))?;

    // Client buffers: shm always, dmabuf with GLES.
    let shm: Vec<_> = match &renderer {
        Renderers::Gles(r) => r.shm_formats().collect(),
        Renderers::Pixman(r) => r.shm_formats().collect(),
    };
    comp.shm_state.update_formats(shm);
    if let Renderers::Gles(r) = &renderer {
        let dev = node
            .node_with_type(NodeType::Render)
            .and_then(Result::ok)
            .unwrap_or(node)
            .dev_id();
        if let Ok(feedback) = DmabufFeedbackBuilder::new(dev, r.dmabuf_formats()).build() {
            let mut state = DmabufState::new();
            let global = state.create_global_with_default_feedback::<Comp>(&comp.dh, &feedback);
            comp.dmabuf = Some((state, global));
        }
    }

    if let Some(d) = data(comp) {
        d.renderer = Some(renderer);
        d.primary_path = Some(path.to_owned());
        d.gpu = Some(Gpu {
            node,
            manager,
            scanner: DrmScanner::new(),
            surfaces: HashMap::new(),
            token,
        });
    }
    scan_connectors(comp, node);
    Ok(())
}

fn remove_gpu(comp: &mut Comp) {
    let Some(d) = data(comp) else {
        return;
    };
    let Some(mut gpu) = d.gpu.take() else {
        return;
    };
    let token = gpu.token;
    let outputs: Vec<(Output, GlobalId)> = gpu
        .surfaces
        .drain()
        .map(|(_, s)| (s.output, s.global))
        .collect();
    comp.lh.remove(token);
    for (output, global) in outputs {
        comp.remove_output(&output);
        comp.dh.remove_global::<Comp>(global);
    }
}

fn scan_connectors(comp: &mut Comp, node: DrmNode) {
    let Some(d) = data(comp) else {
        return;
    };
    let Some(gpu) = d.gpu.as_mut().filter(|g| g.node.dev_id() == node.dev_id()) else {
        return;
    };
    let events = match gpu.scanner.scan_connectors(gpu.manager.device()) {
        Ok(result) => result.into_iter().collect::<Vec<_>>(),
        Err(e) => {
            warn!("cannot scan connectors: {e}");
            return;
        }
    };
    for event in events {
        match event {
            DrmScanEvent::Connected {
                connector,
                crtc: Some(crtc),
            } => connector_connected(comp, connector, crtc),
            DrmScanEvent::Disconnected {
                crtc: Some(crtc), ..
            } => connector_disconnected(comp, crtc),
            _ => {}
        }
    }
}

fn connector_connected(comp: &mut Comp, connector: connector::Info, crtc: crtc::Handle) {
    let name = format!(
        "{}-{}",
        connector.interface().as_str(),
        connector.interface_id()
    );
    let Some(d) = data(comp) else {
        return;
    };
    let (Some(gpu), Some(renderer)) = (d.gpu.as_mut(), d.renderer.as_mut()) else {
        return;
    };
    let Some(drm_mode) = connector
        .modes()
        .iter()
        .find(|m| m.mode_type().contains(ModeTypeFlags::PREFERRED))
        .or_else(|| connector.modes().first())
        .copied()
    else {
        warn!(output = %name, "connector without modes");
        return;
    };
    let wl_mode = WlMode::from(drm_mode);
    let (w_mm, h_mm) = connector.size().unwrap_or((0, 0));
    let output = Output::new(
        name.clone(),
        PhysicalProperties {
            size: (w_mm as i32, h_mm as i32).into(),
            subpixel: connector.subpixel().into(),
            make: "PinkStarOS".into(),
            model: name.clone(),
            serial_number: String::new(),
        },
    );
    output.set_preferred(wl_mode);
    output.change_current_state(Some(wl_mode), Some(Transform::Normal), None, None);
    output.user_data().insert_if_missing(|| CrtcId(crtc));
    let planes = gpu.manager.device().planes(&crtc).ok();
    let mut locked = gpu.manager.lock();
    let result = match renderer {
        Renderers::Gles(r) => locked
            .initialize_output::<_, OutputElement<GlesRenderer>>(
                crtc,
                drm_mode,
                &[connector.handle()],
                &output,
                planes,
                r,
                &DrmOutputRenderElements::default(),
            )
            .map_err(|e| e.to_string()),
        Renderers::Pixman(r) => locked
            .initialize_output::<_, OutputElement<PixmanRenderer>>(
                crtc,
                drm_mode,
                &[connector.handle()],
                &output,
                planes,
                r,
                &DrmOutputRenderElements::default(),
            )
            .map_err(|e| e.to_string()),
    };
    drop(locked);
    let drm_output = match result {
        Ok(o) => o,
        Err(e) => {
            warn!(output = %name, "cannot set up output: {e}");
            return;
        }
    };
    info!(
        output = %name,
        width = wl_mode.size.w,
        height = wl_mode.size.h,
        refresh_mhz = wl_mode.refresh,
        "output connected"
    );
    let global = output.create_global::<Comp>(&comp.dh);
    if let Some(gpu) = data(comp).and_then(|d| d.gpu.as_mut()) {
        gpu.surfaces.insert(
            crtc,
            OutputSurface {
                output: output.clone(),
                drm_output,
                global,
            },
        );
    }
    comp.add_output(&output);
    super::queue_redraw(comp, &output);
}

fn connector_disconnected(comp: &mut Comp, crtc: crtc::Handle) {
    let Some(surface) = data(comp)
        .and_then(|d| d.gpu.as_mut())
        .and_then(|g| g.surfaces.remove(&crtc))
    else {
        return;
    };
    info!(output = %surface.output.name(), "output disconnected");
    comp.remove_output(&surface.output);
    comp.dh.remove_global::<Comp>(surface.global);
}

fn frame_finish(comp: &mut Comp, crtc: crtc::Handle, metadata: &mut Option<DrmEventMetadata>) {
    let Some(surface) = data(comp)
        .and_then(|d| d.gpu.as_mut())
        .and_then(|g| g.surfaces.get_mut(&crtc))
    else {
        return;
    };
    let output = surface.output.clone();
    let submitted = surface.drm_output.frame_submitted();
    let refresh = frame_duration(&output);
    let (time, flags) = match metadata.as_ref().map(|m| m.time) {
        Some(DrmEventTime::Monotonic(t)) if !t.is_zero() => (
            t,
            wp_presentation_feedback::Kind::Vsync
                | wp_presentation_feedback::Kind::HwClock
                | wp_presentation_feedback::Kind::HwCompletion,
        ),
        _ => (
            Duration::from(comp.clock.now()),
            wp_presentation_feedback::Kind::Vsync,
        ),
    };
    let seq = metadata.as_ref().map(|m| m.sequence).unwrap_or(0);
    match submitted {
        Ok(Some(Some(mut feedback))) => {
            feedback.presented(
                smithay::utils::Time::<smithay::utils::Monotonic>::from(time),
                Refresh::fixed(refresh),
                u64::from(seq),
                flags,
            );
        }
        Ok(_) => {}
        Err(e) => warn!("frame submission failed: {e}"),
    }
    super::vblank(comp, &output);
}

fn draw<R>(comp: &mut Comp, renderer: &mut R, output: &Output, crtc: crtc::Handle) -> Rendered
where
    R: Renderer + ImportAll + ImportMem + Bind<Dmabuf>,
    R::TextureId: Texture + Send + Clone + 'static,
    R::Error: Send + Sync + 'static,
{
    let elements: Vec<OutputElement<R>> = render::output_elements(comp, renderer, output, true);
    let Some(surface) = data(comp)
        .and_then(|d| d.gpu.as_mut())
        .and_then(|g| g.surfaces.get_mut(&crtc))
    else {
        return Rendered::Skipped;
    };
    let result = surface.drm_output.render_frame(
        renderer,
        &elements,
        render::clear_color(),
        FrameFlags::DEFAULT,
    );
    let (empty, states) = match result {
        Ok(r) => (r.is_empty, r.states),
        Err(e) => {
            warn!("render failed: {e}");
            return Rendered::Skipped;
        }
    };
    render::post_repaint(comp, output, Some(&states));
    if empty {
        return Rendered::NoDamage;
    }
    let feedback = render::presentation_feedback(comp, output, &states);
    let Some(surface) = data(comp)
        .and_then(|d| d.gpu.as_mut())
        .and_then(|g| g.surfaces.get_mut(&crtc))
    else {
        return Rendered::Skipped;
    };
    match surface.drm_output.queue_frame(Some(feedback)) {
        Ok(()) => Rendered::Submitted,
        Err(e) => {
            warn!("cannot queue frame: {e}");
            Rendered::Skipped
        }
    }
}

pub fn render(comp: &mut Comp, output: &Output) -> Rendered {
    let Some(CrtcId(crtc)) = output.user_data().get::<CrtcId>().copied() else {
        return Rendered::Skipped;
    };
    let Some(d) = data(comp) else {
        return Rendered::Skipped;
    };
    if !d.session.is_active() {
        return Rendered::Skipped;
    }
    let Some(mut renderer) = d.renderer.take() else {
        return Rendered::Skipped;
    };
    let result = match &mut renderer {
        Renderers::Gles(r) => draw(comp, r, output, crtc),
        Renderers::Pixman(r) => draw(comp, r, output, crtc),
    };
    if let Some(d) = data(comp) {
        d.renderer = Some(renderer);
    }
    result
}

pub fn capture(comp: &mut Comp, output: &Output) -> Result<(u32, u32, Vec<u8>), String> {
    let Some(mut renderer) = data(comp).and_then(|d| d.renderer.take()) else {
        return Err("no renderer".into());
    };
    let size = render::output_physical_size(output);
    let scale = output.current_scale().fractional_scale();
    let result = match &mut renderer {
        Renderers::Gles(r) => {
            let elements = render::output_elements(comp, r, output, false);
            render::capture::<_, GlesTexture>(r, size, scale, &elements)
        }
        Renderers::Pixman(r) => {
            let elements = render::output_elements(comp, r, output, false);
            render::capture::<_, smithay::reexports::pixman::Image<'static, 'static>>(
                r, size, scale, &elements,
            )
        }
    };
    if let Some(d) = data(comp) {
        d.renderer = Some(renderer);
    }
    result.map(|px| (size.w as u32, size.h as u32, px))
}

/// Snapshot of a closing window, see [`super::snapshot_closing`].
pub fn snapshot(
    comp: &mut Comp,
    id: crate::state::WinId,
) -> Option<(String, crate::layout::Rect, Box<dyn std::any::Any>)> {
    let mut renderer = data(comp)?.renderer.take()?;
    let result = match &mut renderer {
        Renderers::Gles(r) => render::snapshot_window(comp, r, id)
            .map(|(o, f, t)| (o, f, Box::new(t) as Box<dyn std::any::Any>)),
        Renderers::Pixman(_) => None,
    };
    if let Some(d) = data(comp) {
        d.renderer = Some(renderer);
    }
    result
}
