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
use smithay::backend::drm::VrrSupport;
use smithay::backend::drm::{
    DrmDevice, DrmDeviceFd, DrmEvent, DrmEventMetadata, DrmEventTime, DrmNode, NodeType,
};
use smithay::backend::egl::{EGLContext, EGLDisplay};
use smithay::backend::input::InputEvent;
use smithay::backend::libinput::{LibinputInputBackend, LibinputSessionInterface};
use smithay::backend::renderer::element::{RenderElement, RenderElementStates};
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
use smithay::reexports::drm::control::{connector, crtc, Mode as DrmMode, ModeTypeFlags};
use smithay::reexports::input::{self, DeviceCapability, Libinput};
use smithay::reexports::rustix::fs::OFlags;
use smithay::reexports::wayland_protocols::wp::presentation_time::server::wp_presentation_feedback;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{DeviceFd, Transform};
use smithay::wayland::presentation::Refresh;
use tracing::{debug, error, info, warn};

use super::Renderers;
use super::{frame_duration, Backend, Rendered};
use crate::colour::draw::{coloured, solids, Paint, Target};
use crate::colour::math::Matrix;
use crate::colour::screen::Screen;
use crate::render::{self, OutputElement};
use crate::state::Comp;
use orbit_settings::InputSettings;
use smithay::input::tablet::{TabletDescriptor, TabletSeatTrait};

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

/// Which CRTC drives an output; stored in the output's user data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CrtcId(crtc::Handle);

struct OutputSurface {
    output: Output,
    drm_output: Surface,
    /// The modes of the screen in the words of clients and of the kernel.
    modes: Vec<(WlMode, DrmMode)>,
    /// The last frame showed a client buffer directly on the primary plane.
    scanout: bool,
    /// The screen can wait for a picture instead of keeping its pace, and
    /// switching that needs no new mode.
    adaptive: bool,
    /// The colours it gets, and what it was told about them.
    target: Target,
    metadata: Option<[u8; 32]>,
}

struct Gpu {
    node: DrmNode,
    manager: Manager,
    /// Connected connectors and the CRTC driving each.
    connectors: HashMap<connector::Handle, crtc::Handle>,
    surfaces: HashMap<crtc::Handle, OutputSurface>,
    token: RegistrationToken,
}

pub struct UdevData {
    session: LibSeatSession,
    libinput: Libinput,
    input_devices: Vec<input::Device>,
    pub(super) renderer: Option<Renderers>,
    gpu: Option<Gpu>,
    primary_path: Option<std::path::PathBuf>,
    /// What clients are told about GPU buffers: the formats the renderer
    /// samples and the device it runs on.
    pub(super) dmabuf: Option<(Vec<Format>, libc::dev_t)>,
}

impl UdevData {
    pub(super) fn take_renderer(&mut self) -> Option<Renderers> {
        self.session
            .is_active()
            .then(|| self.renderer.take())
            .flatten()
    }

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

    pub fn early_import(&mut self, surface: &WlSurface) {
        match self.renderer.as_mut() {
            Some(Renderers::Gles(r)) => render::import_committed(r, surface),
            Some(Renderers::Pixman(r)) => render::import_committed(r, surface),
            None => {}
        }
    }

    /// Switches screens to what they are to show: 10 bits and the signal for
    /// HDR, or back. Returns those where it did not work.
    pub fn prepare_colours(&mut self, screens: &HashMap<String, Screen>) -> Vec<String> {
        let mut failed = Vec::new();
        let Some(gpu) = self.gpu.as_mut() else {
            return failed;
        };
        let formats = match &self.renderer {
            Some(Renderers::Gles(r)) => r.egl_context().dmabuf_render_formats().clone(),
            _ => FormatSet::default(),
        };
        let usual = Screen::default();
        for (crtc, surface) in &mut gpu.surfaces {
            let name = surface.output.name();
            let screen = screens.get(&name).unwrap_or(&usual);
            if surface.target == screen.target {
                continue;
            }
            let connector = gpu
                .connectors
                .iter()
                .find(|(_, c)| *c == crtc)
                .map(|(c, _)| *c);
            let metadata = screen.metadata();
            if let Some(connector) = connector.filter(|_| surface.metadata != metadata) {
                let device = gpu.manager.device();
                let allocator = gpu.manager.allocator().clone();
                let result =
                    set_depth(surface, allocator, &formats, metadata.is_some()).and_then(|()| {
                        set_signal(device, connector, metadata).map_err(|e| e.to_string())
                    });
                if let Err(e) = result {
                    warn!(output = %name, "HDR not switched: {e}");
                    // Back to what every screen understands.
                    let _ = set_signal(device, connector, None);
                    let allocator = gpu.manager.allocator().clone();
                    let _ = set_depth(surface, allocator, &formats, false);
                    surface.metadata = None;
                    surface.target = Target::SRGB;
                    surface.drm_output.reset_buffers();
                    failed.push(name);
                    continue;
                }
                info!(output = %name, hdr = metadata.is_some(), "signal of the screen");
                surface.metadata = metadata;
            }
            surface.target = screen.target.clone();
            surface.drm_output.reset_buffers();
        }
        failed
    }

    /// Loads colour tables into every screen that can take them; `tables`
    /// makes them for a screen and a number of steps. `matrix` mixes the
    /// colours before.
    pub fn set_colours(
        &mut self,
        tables: impl Fn(&str, usize) -> [Vec<u16>; 3],
        matrix: impl Fn(&str) -> Option<Matrix>,
    ) {
        use smithay::reexports::drm::control::Device as _;
        let Some(gpu) = &self.gpu else {
            return;
        };
        for (crtc, surface) in &gpu.surfaces {
            let device = gpu.manager.device();
            let size = device.get_crtc(*crtc).map_or(0, |c| c.gamma_length());
            if size == 0 {
                continue;
            }
            let name = surface.output.name();
            let [r, g, b] = tables(&name, size as usize);
            if let Err(e) = device.set_gamma(*crtc, &r, &g, &b) {
                warn!(output = %surface.output.name(), "colours not set: {e}");
            }
            if let Err(e) = set_matrix(device, *crtc, matrix(&name)) {
                debug!(output = %surface.output.name(), "colour matrix not set: {e}");
            }
        }
    }

    pub fn show_leds(&mut self, leds: smithay::input::keyboard::LedState) {
        for device in &mut self.input_devices {
            if device.has_capability(DeviceCapability::Keyboard) {
                device.led_update(leds.into());
            }
        }
    }

    pub fn apply_input_config(&mut self, settings: &InputSettings) {
        for device in &mut self.input_devices {
            super::devices::configure(device, settings);
        }
    }
}

/// A number the way the kernel wants it in a colour matrix: sign and size,
/// 32 bits behind the point.
fn fixed(v: f64) -> u64 {
    let size = (v.abs() * 2f64.powi(32)).round() as u64;
    if v < 0.0 {
        size | 1 << 63
    } else {
        size
    }
}

/// Gives a screen its colour matrix; `None` takes it away.
fn set_matrix(
    device: &smithay::backend::drm::DrmDevice,
    crtc: crtc::Handle,
    matrix: Option<Matrix>,
) -> std::io::Result<()> {
    use smithay::reexports::drm::control::{property, Device as _};
    let known = device.get_properties(crtc)?;
    let Some(ctm) = known.iter().map(|(id, _)| *id).find(|id| {
        device
            .get_property(*id)
            .is_ok_and(|p| p.name().to_bytes() == b"CTM")
    }) else {
        return Ok(());
    };
    let value = match matrix {
        None => 0,
        Some(rows) => {
            let numbers: [u64; 9] = std::array::from_fn(|i| fixed(rows[i / 3][i % 3]));
            match device.create_property_blob(&numbers)? {
                property::Value::Blob(id) => id,
                _ => 0,
            }
        }
    };
    device.set_property(crtc, ctm, value)
}

/// Ten bits for each colour, which the steep PQ curve needs, or eight.
fn set_depth(
    surface: &OutputSurface,
    allocator: GbmAllocator<DrmDeviceFd>,
    formats: &FormatSet,
    ten: bool,
) -> Result<(), String> {
    let codes: &[Fourcc] = if ten {
        &[Fourcc::Xrgb2101010, Fourcc::Xbgr2101010]
    } else {
        &[Fourcc::Argb8888, Fourcc::Abgr8888]
    };
    let mut last = "the graphics card has no format with ten bits".to_owned();
    for code in codes {
        let modifiers: Vec<Modifier> = formats
            .iter()
            .filter(|f| f.code == *code)
            .map(|f| f.modifier)
            .collect();
        if modifiers.is_empty() {
            continue;
        }
        let set = surface
            .drm_output
            .with_compositor(|c| c.set_format(allocator.clone(), *code, modifiers));
        match set {
            Ok(()) => return Ok(()),
            Err(e) => last = e.to_string(),
        }
    }
    Err(last)
}

/// Tells a screen what the signal means: HDR as `metadata` says, or the
/// usual colours.
fn set_signal(
    device: &DrmDevice,
    connector: connector::Handle,
    metadata: Option<[u8; 32]>,
) -> std::io::Result<()> {
    use smithay::reexports::drm::control::{property, Device as _};
    let known = device.get_properties(connector)?;
    let infos: Vec<property::Info> = known
        .iter()
        .filter_map(|(id, _)| device.get_property(*id).ok())
        .collect();
    let find = |name: &[u8]| infos.iter().find(|p| p.name().to_bytes() == name);
    let now = |p: &property::Info| {
        let mut all = known.iter();
        all.find(|(id, _)| **id == p.handle())
            .map_or(0, |(_, v)| *v)
    };
    let Some(hdr) = find(b"HDR_OUTPUT_METADATA") else {
        return match metadata {
            None => Ok(()),
            Some(_) => Err(std::io::Error::other("the driver knows no HDR")),
        };
    };
    if metadata.is_none() && now(hdr) == 0 {
        return Ok(());
    }
    if let Some(depth) = find(b"max bpc") {
        if let property::ValueType::UnsignedRange(low, high) = depth.value_type() {
            // The driver goes lower by itself when the cable is too slow.
            let wanted = if metadata.is_some() { 10 } else { high };
            device.set_property(connector, depth.handle(), wanted.clamp(low, high))?;
        }
    }
    if let Some(space) = find(b"Colorspace") {
        if let property::ValueType::Enum(values) = space.value_type() {
            let wanted: &[u8] = if metadata.is_some() {
                b"BT2020_RGB"
            } else {
                b"Default"
            };
            let (_, list) = values.values();
            if let Some(v) = list.iter().find(|v| v.name().to_bytes() == wanted) {
                device.set_property(connector, space.handle(), v.value())?;
            }
        }
    }
    let blob = match metadata {
        None => 0,
        Some(data) => match device.create_property_blob(&data)? {
            property::Value::Blob(id) => id,
            _ => 0,
        },
    };
    device.set_property(connector, hdr.handle(), blob)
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
        dmabuf: None,
    };

    let lh = event_loop.handle();
    let finish = move |comp: &mut Comp| -> Result<(), String> {
        lh.insert_source(
            LibinputInputBackend::new(libinput.clone()),
            |mut event, _, comp| {
                if let InputEvent::DeviceAdded { device } = &mut event {
                    super::devices::configure(device, &comp.input_settings());
                    if let Backend::Udev(data) = &mut comp.backend {
                        data.input_devices.push(device.clone());
                    }
                    // Announced only with a touch screen: pages and
                    // toolkits switch to a layout for fingers otherwise.
                    if device.has_capability(DeviceCapability::Touch)
                        && comp.seat.get_touch().is_none()
                    {
                        comp.seat.add_touch();
                    }
                    if device.has_capability(DeviceCapability::TabletTool) {
                        info!(name = %device.name(), "graphics tablet added");
                        let dh = comp.dh.clone();
                        comp.seat
                            .tablet_seat()
                            .add_wp_tablet(&dh, &TabletDescriptor::from(&*device));
                    }
                    if device.has_capability(DeviceCapability::Keyboard) {
                        debug!(name = %device.name(), "keyboard added");
                        device.led_update(comp.typing.leds.into());
                    }
                } else if let InputEvent::DeviceRemoved { device } = &event {
                    if let Backend::Udev(data) = &mut comp.backend {
                        data.input_devices.retain(|d| d != device);
                    }
                    if device.has_capability(DeviceCapability::TabletTool) {
                        let seat = comp.seat.tablet_seat();
                        seat.remove_tablet(&TabletDescriptor::from(device));
                        if seat.count_tablets() == 0 {
                            seat.clear_tools();
                        }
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
                    // Another session may have had its own colours.
                    for s in data.gpu.iter_mut().flat_map(|g| g.surfaces.values_mut()) {
                        s.target = Target::SRGB;
                        s.metadata = None;
                    }
                    comp.refresh_colours();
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
    // Keep the current display state: the mode the console already uses can
    // be taken over without switching the screen off and on.
    let (drm, notifier) = DrmDevice::new(fd.clone(), false).map_err(|e| format!("DRM: {e}"))?;
    let gbm = GbmDevice::new(fd).map_err(|e| format!("GBM: {e}"))?;

    let renderer = if std::env::var_os("ORBIT_SOFTWARE").is_some() {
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
    // Clients must render on the node they may open: the render node of
    // the GPU, not the card node that only the session owner controls.
    let client_node = node
        .node_with_type(NodeType::Render)
        .and_then(Result::ok)
        .unwrap_or(node);
    let dmabuf = match &renderer {
        Renderers::Gles(r) => Some((
            r.dmabuf_formats().into_iter().collect::<Vec<_>>(),
            client_node.dev_id(),
        )),
        Renderers::Pixman(_) => None,
    };
    if let Some((formats, device)) = &dmabuf {
        info!(
            node = ?client_node.dev_path(),
            formats = formats.len(),
            "GPU buffers of clients are imported directly"
        );
        super::create_dmabuf_global(comp, formats.clone(), *device, &[]);
    }

    if let Some(d) = data(comp) {
        d.dmabuf = dmabuf;
        d.renderer = Some(renderer);
        d.primary_path = Some(path.to_owned());
        d.gpu = Some(Gpu {
            node,
            manager,
            connectors: HashMap::new(),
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
    let outputs: Vec<Output> = gpu.surfaces.drain().map(|(_, s)| s.output).collect();
    comp.lh.remove(token);
    for output in outputs {
        comp.remove_output(&output);
    }
}

/// Compare the connectors with what is known and set up or tear down
/// outputs.
///
/// The kernel's cached connector state is used instead of a forced probe:
/// a forced probe checks every DDC line and took almost two seconds at start
/// on the test laptop. Connection changes arrive as udev events, after the
/// kernel has probed by itself, so the cached state is current then.
fn scan_connectors(comp: &mut Comp, node: DrmNode) {
    use smithay::reexports::drm::control::Device as _;
    let Some(d) = data(comp) else {
        return;
    };
    let Some(gpu) = d.gpu.as_mut().filter(|g| g.node.dev_id() == node.dev_id()) else {
        return;
    };
    let drm = gpu.manager.device();
    let Ok(resources) = drm.resource_handles() else {
        warn!("cannot read DRM resources");
        return;
    };
    let mut connected = Vec::new();
    let mut gone = Vec::new();
    let mut used: Vec<crtc::Handle> = gpu.connectors.values().copied().collect();
    for &handle in resources.connectors() {
        let Ok(mut info) = drm.get_connector(handle, false) else {
            continue;
        };
        let is_connected = info.state() == connector::State::Connected;
        match (is_connected, gpu.connectors.get(&handle)) {
            (true, None) => {
                if info.modes().is_empty() {
                    // Never probed yet: ask the kernel for this one only.
                    match drm.get_connector(handle, true) {
                        Ok(probed) => info = probed,
                        Err(_) => continue,
                    }
                }
                // Keep the CRTC the firmware or console already lights the
                // connector with, otherwise take a free compatible one.
                let current = info
                    .current_encoder()
                    .and_then(|e| drm.get_encoder(e).ok())
                    .and_then(|e| e.crtc())
                    .filter(|c| !used.contains(c));
                let free = || {
                    info.encoders().iter().find_map(|e| {
                        let encoder = drm.get_encoder(*e).ok()?;
                        resources
                            .filter_crtcs(encoder.possible_crtcs())
                            .into_iter()
                            .find(|c| !used.contains(c))
                    })
                };
                if let Some(crtc) = current.or_else(free) {
                    used.push(crtc);
                    connected.push((info, crtc));
                }
            }
            (false, Some(&crtc)) => gone.push((handle, crtc)),
            _ => {}
        }
    }
    for (handle, _) in &gone {
        gpu.connectors.remove(handle);
    }
    for (info, crtc) in &connected {
        gpu.connectors.insert(info.handle(), *crtc);
    }
    for (_, crtc) in gone {
        connector_disconnected(comp, crtc);
    }
    for (info, crtc) in connected {
        connector_connected(comp, info, crtc);
    }
}

fn connector_connected(comp: &mut Comp, connector: connector::Info, crtc: crtc::Handle) {
    let name = format!(
        "{}-{}",
        connector.interface().as_str(),
        connector.interface_id()
    );
    let config = comp.config.clone();
    let Some(d) = data(comp) else {
        return;
    };
    let (Some(gpu), Some(renderer)) = (d.gpu.as_mut(), d.renderer.as_mut()) else {
        return;
    };
    let Some(preferred) = connector
        .modes()
        .iter()
        .find(|m| m.mode_type().contains(ModeTypeFlags::PREFERRED))
        .or_else(|| connector.modes().first())
        .copied()
    else {
        warn!(output = %name, "connector without modes");
        return;
    };
    let raw = read_edid(gpu.manager.device(), connector.handle()).unwrap_or_default();
    let identity = crate::outputs::parse_edid(&raw);
    let edid = identity
        .as_ref()
        .map(|(make, model, serial)| crate::outputs::screen_id(make, model, serial))
        .unwrap_or_default();
    // A session before may have left the screen in HDR.
    if let Err(e) = set_signal(gpu.manager.device(), connector.handle(), None) {
        debug!(output = %name, "signal not reset: {e}");
    }
    let modes: Vec<(WlMode, DrmMode)> = connector
        .modes()
        .iter()
        .map(|m| (WlMode::from(*m), *m))
        .collect();
    // The saved mode right away: the screen switches once, not twice.
    let offered: Vec<WlMode> = modes.iter().map(|(m, _)| *m).collect();
    let drm_mode = crate::outputs::startup_mode(&config, &name, &edid, &offered)
        .and_then(|wanted| modes.iter().find(|(m, _)| *m == wanted))
        .map_or(preferred, |(_, m)| *m);
    let wl_mode = WlMode::from(drm_mode);
    let (w_mm, h_mm) = connector.size().unwrap_or((0, 0));
    let (make, model, serial_number) =
        identity.unwrap_or_else(|| ("PinkStarOS".into(), name.clone(), String::new()));
    let output = Output::new(
        name.clone(),
        PhysicalProperties {
            size: (w_mm as i32, h_mm as i32).into(),
            subpixel: connector.subpixel().into(),
            make,
            model,
            serial_number,
        },
    );
    for (mode, _) in &modes {
        output.add_mode(*mode);
    }
    output.set_preferred(WlMode::from(preferred));
    output.change_current_state(Some(wl_mode), Some(Transform::Normal), None, None);
    output.user_data().insert_if_missing(|| CrtcId(crtc));
    output
        .user_data()
        .insert_if_missing(|| crate::colour::display::parse(&raw));
    output
        .user_data()
        .insert_if_missing(|| crate::outputs::ScreenId(edid));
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
    // Fullscreen windows are told which formats the primary plane shows
    // without compositing.
    let plane_formats: Vec<Format> =
        drm_output.with_compositor(|c| c.surface().plane_info().formats.iter().copied().collect());
    if let Some((formats, device)) = data(comp).and_then(|d| d.dmabuf.clone()) {
        super::create_dmabuf_global(comp, formats, device, &plane_formats);
    }
    let adaptive = drm_output.with_compositor(|c| {
        matches!(
            c.vrr_supported(connector.handle()),
            Ok(VrrSupport::Supported)
        )
    });
    if adaptive {
        info!(output = %name, "variable refresh rate for fullscreen windows");
    }
    if let Some(gpu) = data(comp).and_then(|d| d.gpu.as_mut()) {
        gpu.surfaces.insert(
            crtc,
            OutputSurface {
                output: output.clone(),
                drm_output,
                modes,
                scanout: false,
                adaptive,
                target: Target::SRGB,
                metadata: None,
            },
        );
    }
    comp.add_output(&output);
    comp.apply_night();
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
    R: Paint + ImportAll + ImportMem + Bind<Dmabuf>,
    R::TextureId: Texture + Send + Clone + 'static,
    R::Error: Send + Sync + 'static,
{
    use crate::perf::{Part, Scope};
    // A fullscreen window may go straight to the primary plane (no copy
    // through the renderer) when its buffer fits; otherwise everything is
    // composited as before.
    let fullscreen = comp
        .workspaces
        .get(&output.name())
        .and_then(|ws| ws.active().fullscreen_window())
        .is_some()
        && !comp.lock.is_locked();
    let mirror = comp.mirror_fit(output).or_else(|| comp.zoom_fit(output));
    let target = comp.target(&output.name());
    let described = comp.described();
    let mut elements = Vec::new();
    let mut mirrored = Vec::new();
    {
        let _scope = Scope::new(Part::Build);
        match &mirror {
            Some(fit) => {
                let pieces = render::mirror_elements(comp, renderer, fit, true, &target);
                mirrored = coloured(renderer, pieces, &described, &target);
            }
            None => {
                let mut pieces = render::output_elements(comp, renderer, output, true);
                solids(&mut pieces, &target);
                elements = coloured(renderer, pieces, &described, &target);
            }
        }
    }
    let Some(surface) = data(comp)
        .and_then(|d| d.gpu.as_mut())
        .and_then(|g| g.surfaces.get_mut(&crtc))
    else {
        return Rendered::Skipped;
    };
    if surface.adaptive {
        // Games and videos set the pace of the screen while they fill it.
        // On the desktop it would flicker with every blinking cursor.
        let changed = surface.drm_output.with_compositor(|c| {
            if c.vrr_enabled() == fullscreen {
                return Ok(());
            }
            c.use_vrr(fullscreen)
        });
        if let Err(e) = changed {
            warn!(output = %output.name(), "variable refresh rate not switched: {e}");
            surface.adaptive = false;
        }
    }
    let flags = if fullscreen {
        FrameFlags::DEFAULT | FrameFlags::ALLOW_PRIMARY_PLANE_SCANOUT_ANY
    } else {
        FrameFlags::DEFAULT
    };
    let result = {
        let _scope = Scope::new(Part::Composite);
        if mirror.is_some() {
            composite(surface, renderer, &mirrored, flags)
        } else {
            composite(surface, renderer, &elements, flags)
        }
    };
    let (empty, states) = match result {
        Ok((scanout, empty, states)) => {
            if scanout != surface.scanout {
                surface.scanout = scanout;
                info!(output = %output.name(), scanout, "primary plane scanout");
            }
            (empty, states)
        }
        Err(e) => {
            warn!("render failed: {e}");
            return Rendered::Skipped;
        }
    };
    {
        let _scope = Scope::new(Part::Post);
        render::post_repaint(comp, output, Some(&states));
    }
    if empty {
        return Rendered::NoDamage;
    }
    let _scope = Scope::new(Part::Submit);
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

/// DPMS: turn every output off (a cleared CRTC) or back on. The first frame
/// after waking redraws everything and re-enables the CRTC.
pub fn set_screen_power(comp: &mut Comp, on: bool) {
    let Some(gpu) = data(comp).and_then(|d| d.gpu.as_mut()) else {
        return;
    };
    for surface in gpu.surfaces.values_mut() {
        if on {
            surface.drm_output.reset_buffers();
        } else if let Err(e) = surface.drm_output.with_compositor(|c| c.clear()) {
            warn!(output = %surface.output.name(), "cannot turn the screen off: {e}");
        }
    }
}

/// Switch one output to another mode it offers.
pub fn set_mode(comp: &mut Comp, output: &Output, mode: WlMode) -> Result<(), String> {
    let Some(CrtcId(crtc)) = output.user_data().get::<CrtcId>().copied() else {
        return Err("the output has no CRTC".into());
    };
    let Some(d) = data(comp) else {
        return Err("not the udev backend".into());
    };
    let (Some(gpu), Some(renderer)) = (d.gpu.as_mut(), d.renderer.as_mut()) else {
        return Err("no graphics card".into());
    };
    let surface = gpu
        .surfaces
        .get_mut(&crtc)
        .ok_or("the output is not set up")?;
    let drm_mode = surface
        .modes
        .iter()
        .find(|(m, _)| *m == mode)
        .map(|(_, m)| *m)
        .ok_or("the screen does not offer this mode")?;
    info!(output = %output.name(), ?mode, "switching the mode");
    match renderer {
        Renderers::Gles(r) => surface
            .drm_output
            .use_mode::<_, OutputElement<GlesRenderer>>(
                drm_mode,
                r,
                &DrmOutputRenderElements::default(),
            )
            .map_err(|e| e.to_string()),
        Renderers::Pixman(r) => surface
            .drm_output
            .use_mode::<_, OutputElement<PixmanRenderer>>(
                drm_mode,
                r,
                &DrmOutputRenderElements::default(),
            )
            .map_err(|e| e.to_string()),
    }
}

/// Switch one output off (a cleared CRTC) or back on; the next frame then
/// draws everything and lights the screen up.
pub fn set_output_power(comp: &mut Comp, output: &Output, on: bool) {
    let Some(CrtcId(crtc)) = output.user_data().get::<CrtcId>().copied() else {
        return;
    };
    let Some(surface) = data(comp)
        .and_then(|d| d.gpu.as_mut())
        .and_then(|g| g.surfaces.get_mut(&crtc))
    else {
        return;
    };
    if on {
        surface.drm_output.reset_buffers();
    } else if let Err(e) = surface.drm_output.with_compositor(|c| c.clear()) {
        warn!(output = %output.name(), "cannot turn the screen off: {e}");
    }
}

/// The EDID of a connector, from the blob its property names.
fn read_edid(drm: &DrmDevice, connector: connector::Handle) -> Option<Vec<u8>> {
    use smithay::reexports::drm::control::{property, Device as _};
    let properties = drm.get_properties(connector).ok()?;
    let (handles, values) = properties.as_props_and_values();
    handles.iter().zip(values).find_map(|(handle, value)| {
        let info = drm.get_property(*handle).ok()?;
        if info.name().to_bytes() != b"EDID" {
            return None;
        }
        match info.value_type().convert_value(*value) {
            property::Value::Blob(blob) if *value != 0 => drm.get_property_blob(blob).ok(),
            _ => None,
        }
    })
}

/// What a rendered frame told: shown directly by the primary plane, nothing
/// changed, and what became of the elements.
type Composited = (bool, bool, RenderElementStates);

fn composite<R, E>(
    surface: &mut OutputSurface,
    renderer: &mut R,
    elements: &[E],
    flags: FrameFlags,
) -> Result<Composited, String>
where
    R: Renderer + Bind<Dmabuf>,
    R::TextureId: Texture + 'static,
    R::Error: Send + Sync + 'static,
    E: RenderElement<R>,
{
    let frame = surface
        .drm_output
        .render_frame(renderer, elements, render::clear_color(), flags)
        .map_err(|e| e.to_string())?;
    let scanout = matches!(
        frame.primary_element,
        smithay::backend::drm::compositor::PrimaryPlaneElement::Element(_)
    );
    Ok((scanout, frame.is_empty, frame.states))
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

pub fn capture(
    comp: &mut Comp,
    output: &Output,
    cursor: bool,
) -> Result<(u32, u32, Vec<u8>), String> {
    // A mirror shows its source; that is the picture to save.
    let source = comp.mirror_source(output);
    let output = source.as_ref().unwrap_or(output);
    let Some(mut renderer) = data(comp).and_then(|d| d.renderer.take()) else {
        return Err("no renderer".into());
    };
    let size = render::output_physical_size(output);
    let scale = output.current_scale().fractional_scale();
    let result = match &mut renderer {
        Renderers::Gles(r) => {
            // Saved pictures have the usual colours, whatever the screen.
            let elements = render::output_elements(comp, r, output, cursor);
            let elements = coloured(r, elements, &comp.described(), &Target::SRGB);
            render::capture::<_, GlesTexture>(r, size, scale, &elements)
        }
        Renderers::Pixman(r) => {
            let elements = render::output_elements(comp, r, output, cursor);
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

pub fn capture_window(
    comp: &mut Comp,
    id: crate::state::WinId,
) -> Result<(u32, u32, Vec<u8>), String> {
    let Some(mut renderer) = data(comp).and_then(|d| d.renderer.take()) else {
        return Err("no renderer".into());
    };
    let result = match &mut renderer {
        Renderers::Gles(r) => render::capture_window::<_, GlesTexture>(comp, r, id),
        Renderers::Pixman(r) => render::capture_window::<
            _,
            smithay::reexports::pixman::Image<'static, 'static>,
        >(comp, r, id),
    };
    if let Some(d) = data(comp) {
        d.renderer = Some(renderer);
    }
    result
}

/// Snapshot of a closing window, see [`super::snapshot_closing`].
pub fn snapshot(
    comp: &mut Comp,
    id: crate::state::WinId,
) -> Option<(String, crate::layout::Rect, Box<dyn std::any::Any>)> {
    let mut renderer = data(comp)?.renderer.take()?;
    let result = match &mut renderer {
        Renderers::Gles(r) => render::snapshot_window::<_, GlesTexture>(comp, r, id)
            .map(|(o, f, t)| (o, f, Box::new(t) as Box<dyn std::any::Any>)),
        Renderers::Pixman(r) => render::snapshot_window::<
            _,
            smithay::reexports::pixman::Image<'static, 'static>,
        >(comp, r, id)
        .map(|(o, f, t)| (o, f, Box::new(t) as Box<dyn std::any::Any>)),
    };
    if let Some(d) = data(comp) {
        d.renderer = Some(renderer);
    }
    result
}
