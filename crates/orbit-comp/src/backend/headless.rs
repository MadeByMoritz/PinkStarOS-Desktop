// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Headless backend: one virtual output rendered offscreen, for tests and
//! screenshots without a screen. Uses GLES on a render node when possible,
//! otherwise the Pixman software renderer.

use std::collections::HashMap;
use std::time::Duration;

use smithay::backend::allocator::dmabuf::Dmabuf;
use smithay::backend::allocator::Fourcc;
use smithay::backend::egl::{EGLContext, EGLDevice, EGLDisplay};
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::gles::{GlesRenderer, GlesTexture};
use smithay::backend::renderer::pixman::PixmanRenderer;
use smithay::backend::renderer::{
    Bind, ImportAll, ImportDma, ImportMem, ImportMemWl, Offscreen, Renderer,
};
use smithay::output::{Mode as OutputMode, Output, PhysicalProperties, Scale, Subpixel};
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::wayland_protocols::wp::presentation_time::server::wp_presentation_feedback;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Physical, Size, Transform};
use smithay::wayland::presentation::Refresh;
use tracing::{info, warn};

use super::Renderers;
use super::{frame_duration, Backend, Rendered};
use crate::colour::display::{Colours as Known, Hdr};
use crate::colour::draw::{coloured, solids, Paint, Target as Colours};
use crate::colour::math::Primaries;
use crate::render;
use crate::state::Comp;

enum Target {
    Gles(GlesTexture),
    Pixman(smithay::reexports::pixman::Image<'static, 'static>),
}

struct Surface {
    target: Target,
    tracker: OutputDamageTracker,
    rendered_once: bool,
}

pub struct HeadlessData {
    pub(super) renderer: Option<Renderers>,
    surfaces: HashMap<String, Surface>,
    /// Tests: a mode every virtual output announces but refuses to switch
    /// to, like a monitor that rejects a mode on real hardware. Taken from
    /// `ORBIT_HEADLESS_BROKEN_MODE` (`WIDTHxHEIGHT@HZ`).
    broken_mode: Option<OutputMode>,
    /// Size and scale of new outputs.
    pub default_size: (i32, i32),
    pub default_scale: f64,
    /// Render node of the GPU used by the GLES renderer.
    pub(super) render_node: Option<libc::dev_t>,
}

fn gles() -> Result<(GlesRenderer, Option<libc::dev_t>), String> {
    let device = EGLDevice::enumerate()
        .map_err(|e| e.to_string())?
        .find(|d| !d.is_software() && d.try_get_render_node().ok().flatten().is_some())
        .ok_or("no hardware EGL device")?;
    let node = device
        .try_get_render_node()
        .ok()
        .flatten()
        .map(|n| n.dev_id());
    // SAFETY: the display is created from a device enumerated by EGL itself
    // and is only used through Smithay.
    let display = unsafe { EGLDisplay::new(device) }.map_err(|e| e.to_string())?;
    let context = EGLContext::new(&display).map_err(|e| e.to_string())?;
    // SAFETY: the context was just created and is used by this renderer only.
    let renderer = unsafe { GlesRenderer::new(context) }.map_err(|e| e.to_string())?;
    Ok((renderer, node))
}

impl HeadlessData {
    pub fn new(software: bool) -> Self {
        let mut render_node = None;
        let renderer = if software {
            None
        } else {
            match gles() {
                Ok((r, node)) => {
                    info!("headless: GLES renderer");
                    render_node = node;
                    Some(Renderers::Gles(r))
                }
                Err(e) => {
                    warn!("headless: GLES unavailable ({e}), using Pixman");
                    None
                }
            }
        };
        let renderer = renderer.or_else(|| match PixmanRenderer::new() {
            Ok(r) => {
                info!("headless: Pixman renderer");
                Some(Renderers::Pixman(r))
            }
            Err(e) => {
                warn!("headless: no renderer at all: {e}");
                None
            }
        });
        Self {
            renderer,
            surfaces: HashMap::new(),
            broken_mode: std::env::var("ORBIT_HEADLESS_BROKEN_MODE")
                .ok()
                .and_then(|text| orbit_ipc::parse_mode(&text))
                .and_then(|(w, h, refresh)| {
                    Some(OutputMode {
                        size: (w, h).into(),
                        refresh: refresh?,
                    })
                }),
            default_size: (1920, 1080),
            default_scale: 1.0,
            render_node,
        }
    }

    pub fn early_import(&mut self, surface: &WlSurface) {
        match self.renderer.as_mut() {
            Some(Renderers::Gles(r)) => render::import_committed(r, surface),
            Some(Renderers::Pixman(r)) => render::import_committed(r, surface),
            None => {}
        }
    }

    pub fn import_dmabuf(&mut self, dmabuf: &Dmabuf) -> bool {
        match self.renderer.as_mut() {
            Some(Renderers::Gles(r)) => r.import_dmabuf(dmabuf, None).is_ok(),
            _ => false,
        }
    }
}

/// Create the virtual output and the dmabuf global, if supported.
pub fn init(comp: &mut Comp, number: u8, size: (i32, i32), scale: f64) {
    let output = Output::new(
        format!("HEADLESS-{number}"),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: "PinkStarOS".into(),
            model: "Headless".into(),
            serial_number: String::new(),
        },
    );
    let mut broken_mode = None;
    if let Backend::Headless(data) = &mut comp.backend {
        data.default_size = size;
        data.default_scale = scale;
        broken_mode = data.broken_mode;
    }
    // Tests of HDR need a screen that has it.
    if std::env::var_os("ORBIT_HEADLESS_HDR").is_some() {
        output.user_data().insert_if_missing(|| Known {
            primaries: Some(Primaries::DISPLAY_P3),
            gamma: Some(2.2),
            hdr: Some(Hdr {
                peak: 1000.0,
                average: 400.0,
                darkest: 0.0,
            }),
        });
    }
    let mode = OutputMode {
        size: size.into(),
        refresh: 60_000,
    };
    // A few more modes, so that switching can be tried without a screen.
    let extra = [
        (size, 75_000),
        ((1920, 1080), 60_000),
        ((1280, 720), 60_000),
        ((1024, 768), 60_000),
    ];
    for (size, refresh) in extra {
        output.add_mode(OutputMode {
            size: size.into(),
            refresh,
        });
    }
    if let Some(broken) = broken_mode {
        output.add_mode(broken);
    }
    output.set_preferred(mode);
    output.change_current_state(
        Some(mode),
        Some(Transform::Normal),
        Some(Scale::Fractional(scale)),
        None,
    );

    let dmabuf: Option<(Vec<_>, libc::dev_t)> = match &comp.backend {
        Backend::Headless(data) => match (data.renderer.as_ref(), data.render_node) {
            (Some(Renderers::Gles(r)), Some(node)) => {
                Some((r.dmabuf_formats().into_iter().collect(), node))
            }
            _ => None,
        },
        Backend::Udev(_) => None,
    };
    if let Some((formats, device)) = dmabuf {
        super::create_dmabuf_global(comp, formats, device, &[]);
    }
    if let Backend::Headless(data) = &mut comp.backend {
        let shm = match data.renderer.as_ref() {
            Some(Renderers::Gles(r)) => r.shm_formats().collect::<Vec<_>>(),
            Some(Renderers::Pixman(r)) => r.shm_formats().collect::<Vec<_>>(),
            None => Vec::new(),
        };
        comp.shm_state.update_formats(shm);
    }
    comp.add_output(&output);
}

/// Tests: plug in (`name` not present) or unplug (present) a virtual
/// output, like a monitor cable.
pub fn hotplug(comp: &mut Comp, name: &str) -> Result<(), String> {
    if !matches!(comp.backend, Backend::Headless(_)) {
        return Err("output hotplug only works in the headless backend".into());
    }
    if let Some(output) = comp.head(name).map(|h| h.output.clone()) {
        if let Backend::Headless(data) = &mut comp.backend {
            data.surfaces.remove(name);
        }
        comp.remove_output(&output);
        return Ok(());
    }
    let Backend::Headless(data) = &mut comp.backend else {
        return Err("output hotplug only works in the headless backend".into());
    };
    let number: u8 = name
        .strip_prefix("HEADLESS-")
        .and_then(|n| n.parse().ok())
        .filter(|n| (1..=9).contains(n))
        .ok_or("headless outputs are called HEADLESS-1 to HEADLESS-9")?;
    let (size, scale) = (data.default_size, data.default_scale);
    init(comp, number, size, scale);
    Ok(())
}

/// Switch a virtual output to another mode: the next frame gets a target
/// of the new size.
pub fn set_mode(comp: &mut Comp, output: &Output, mode: OutputMode) -> Result<(), String> {
    let Backend::Headless(data) = &mut comp.backend else {
        return Err("not the headless backend".into());
    };
    if data.broken_mode == Some(mode) {
        return Err("the virtual screen refuses this mode".into());
    }
    data.surfaces.remove(&output.name());
    Ok(())
}

/// A virtual output that is off keeps no picture.
pub fn set_output_power(comp: &mut Comp, output: &Output, on: bool) {
    if let (false, Backend::Headless(data)) = (on, &mut comp.backend) {
        data.surfaces.remove(&output.name());
    }
}

fn take(comp: &mut Comp) -> Option<(Renderers, Option<Surface>)> {
    let Backend::Headless(data) = &mut comp.backend else {
        return None;
    };
    data.renderer.take().map(|r| (r, None))
}

fn put_back(comp: &mut Comp, renderer: Renderers) {
    if let Backend::Headless(data) = &mut comp.backend {
        data.renderer = Some(renderer);
    }
}

fn surface_for(comp: &mut Comp, renderer: &mut Renderers, output: &Output) -> Option<Surface> {
    let Backend::Headless(data) = &mut comp.backend else {
        return None;
    };
    let size = render::output_physical_size(output);
    let scale = output.current_scale().fractional_scale();
    if let Some(s) = data.surfaces.remove(&output.name()) {
        return Some(s);
    }
    let buffer_size = size.to_logical(1).to_buffer(1, Transform::Normal);
    let target = match renderer {
        Renderers::Gles(r) => Target::Gles(
            Offscreen::<GlesTexture>::create_buffer(r, Fourcc::Abgr8888, buffer_size).ok()?,
        ),
        Renderers::Pixman(r) => {
            Target::Pixman(r.create_buffer(Fourcc::Abgr8888, buffer_size).ok()?)
        }
    };
    Some(Surface {
        target,
        tracker: OutputDamageTracker::new(size, scale, Transform::Normal),
        rendered_once: false,
    })
}

fn composite<R, T, E>(
    renderer: &mut R,
    target: &mut T,
    tracker: &mut OutputDamageTracker,
    age: usize,
    elements: &[E],
) -> Result<
    (
        bool,
        smithay::backend::renderer::element::RenderElementStates,
    ),
    String,
>
where
    R: Renderer + Bind<T>,
    R::TextureId: Send + Clone + 'static,
    E: smithay::backend::renderer::element::RenderElement<R>,
{
    let mut fb = renderer.bind(target).map_err(|e| e.to_string())?;
    let result = tracker
        .render_output(renderer, &mut fb, age, elements, render::clear_color())
        .map_err(|e| format!("{e:?}"))?;
    Ok((result.damage.is_some(), result.states))
}

fn draw<R, T>(
    comp: &mut Comp,
    renderer: &mut R,
    target: &mut T,
    tracker: &mut OutputDamageTracker,
    age: usize,
    output: &Output,
) -> Result<
    (
        bool,
        smithay::backend::renderer::element::RenderElementStates,
    ),
    String,
>
where
    R: Paint + ImportAll + ImportMem + Bind<T>,
    R::TextureId: Send + Clone + 'static,
{
    use crate::perf::{Part, Scope};
    let colours = comp.target(&output.name());
    let described = comp.described();
    if let Some(fit) = comp.mirror_fit(output).or_else(|| comp.zoom_fit(output)) {
        let elements = {
            let _scope = Scope::new(Part::Build);
            let pieces = render::mirror_elements(comp, renderer, &fit, true, &colours);
            coloured(renderer, pieces, &described, &colours)
        };
        let _scope = Scope::new(Part::Composite);
        return composite(renderer, target, tracker, age, &elements);
    }
    let elements = {
        let _scope = Scope::new(Part::Build);
        let mut pieces = render::output_elements(comp, renderer, output, true);
        solids(&mut pieces, &colours);
        coloured(renderer, pieces, &described, &colours)
    };
    let _scope = Scope::new(Part::Composite);
    composite(renderer, target, tracker, age, &elements)
}

pub fn render(comp: &mut Comp, output: &Output) -> Rendered {
    let Some((mut renderer, _)) = take(comp) else {
        return Rendered::Skipped;
    };
    let Some(mut surface) = surface_for(comp, &mut renderer, output) else {
        put_back(comp, renderer);
        return Rendered::Skipped;
    };
    let age = usize::from(surface.rendered_once);
    let result = match (&mut renderer, &mut surface.target) {
        (Renderers::Gles(r), Target::Gles(t)) => {
            draw(comp, r, t, &mut surface.tracker, age, output)
        }
        (Renderers::Pixman(r), Target::Pixman(t)) => {
            draw(comp, r, t, &mut surface.tracker, age, output)
        }
        _ => Err("renderer and target do not match".into()),
    };
    surface.rendered_once = true;
    put_back(comp, renderer);
    if let Backend::Headless(data) = &mut comp.backend {
        data.surfaces.insert(output.name(), surface);
    }
    match result {
        Ok((damaged, states)) => {
            {
                let _scope = crate::perf::Scope::new(crate::perf::Part::Post);
                render::post_repaint(comp, output, Some(&states));
            }
            if !damaged {
                return Rendered::NoDamage;
            }
            let mut feedback = render::presentation_feedback(comp, output, &states);
            let o = output.clone();
            let refresh = frame_duration(output);
            let inserted =
                comp.lh
                    .insert_source(Timer::from_duration(refresh), move |_, _, comp| {
                        let now = comp.clock.now();
                        feedback.presented(
                            now,
                            Refresh::Fixed(refresh),
                            0,
                            wp_presentation_feedback::Kind::Vsync,
                        );
                        super::vblank(comp, &o);
                        TimeoutAction::Drop
                    });
            if inserted.is_err() {
                return Rendered::Skipped;
            }
            Rendered::Submitted
        }
        Err(e) => {
            warn!("headless render failed: {e}");
            Rendered::Skipped
        }
    }
}

pub fn capture(
    comp: &mut Comp,
    output: &Output,
    cursor: bool,
) -> Result<(u32, u32, Vec<u8>), String> {
    // A mirror shows its source; that is the picture to save.
    let source = comp.mirror_source(output);
    let output = source.as_ref().unwrap_or(output);
    let Some((mut renderer, _)) = take(comp) else {
        return Err("no renderer".into());
    };
    let size: Size<i32, Physical> = render::output_physical_size(output);
    let scale = output.current_scale().fractional_scale();
    let result = match &mut renderer {
        Renderers::Gles(r) => {
            let elements = render::output_elements(comp, r, output, cursor);
            let elements = coloured(r, elements, &comp.described(), &Colours::SRGB);
            render::capture::<_, GlesTexture>(r, size, scale, &elements)
        }
        Renderers::Pixman(r) => {
            let elements = render::output_elements(comp, r, output, cursor);
            render::capture::<_, smithay::reexports::pixman::Image<'static, 'static>>(
                r, size, scale, &elements,
            )
        }
    };
    put_back(comp, renderer);
    result.map(|px| (size.w as u32, size.h as u32, px))
}

pub fn capture_window(
    comp: &mut Comp,
    id: crate::state::WinId,
) -> Result<(u32, u32, Vec<u8>), String> {
    let Some((mut renderer, _)) = take(comp) else {
        return Err("no renderer".into());
    };
    let result = match &mut renderer {
        Renderers::Gles(r) => render::capture_window::<_, GlesTexture>(comp, r, id),
        Renderers::Pixman(r) => render::capture_window::<
            _,
            smithay::reexports::pixman::Image<'static, 'static>,
        >(comp, r, id),
    };
    put_back(comp, renderer);
    result
}

/// Delay helper used by `--screenshot`.
pub fn after(comp: &mut Comp, delay: Duration, f: impl FnOnce(&mut Comp) + 'static) {
    let mut f = Some(f);
    let _ = comp
        .lh
        .insert_source(Timer::from_duration(delay), move |_, _, comp| {
            if let Some(f) = f.take() {
                f(comp);
            }
            TimeoutAction::Drop
        });
}

/// Snapshot of a closing window, see [`super::snapshot_closing`].
pub fn snapshot(
    comp: &mut Comp,
    id: crate::state::WinId,
) -> Option<(String, crate::layout::Rect, Box<dyn std::any::Any>)> {
    let (mut renderer, _) = take(comp)?;
    let result = match &mut renderer {
        Renderers::Gles(r) => render::snapshot_window::<_, GlesTexture>(comp, r, id)
            .map(|(o, f, t)| (o, f, Box::new(t) as Box<dyn std::any::Any>)),
        Renderers::Pixman(r) => render::snapshot_window::<
            _,
            smithay::reexports::pixman::Image<'static, 'static>,
        >(comp, r, id)
        .map(|(o, f, t)| (o, f, Box::new(t) as Box<dyn std::any::Any>)),
    };
    put_back(comp, renderer);
    result
}

fn read_target<R, T>(
    renderer: &mut R,
    target: &mut T,
    size: Size<i32, Physical>,
) -> Result<Vec<u8>, String>
where
    R: Renderer + Bind<T> + smithay::backend::renderer::ExportMem,
{
    let buffer_size = size.to_logical(1).to_buffer(1, Transform::Normal);
    let fb = renderer.bind(target).map_err(|e| e.to_string())?;
    let mapping = renderer
        .copy_framebuffer(
            &fb,
            smithay::utils::Rectangle::from_size(buffer_size),
            Fourcc::Abgr8888,
        )
        .map_err(|e| e.to_string())?;
    renderer
        .map_texture(&mapping)
        .map(<[u8]>::to_vec)
        .map_err(|e| e.to_string())
}

/// The frame last presented on `output`, exactly as rendered (with cursor).
pub fn presented(comp: &mut Comp, output: &Output) -> Result<(u32, u32, Vec<u8>), String> {
    let size: Size<i32, Physical> = render::output_physical_size(output);
    let Some((mut renderer, _)) = take(comp) else {
        return Err("no renderer".into());
    };
    let result = match &mut comp.backend {
        Backend::Headless(data) => match (data.surfaces.get_mut(&output.name()), &mut renderer) {
            (
                Some(Surface {
                    target: Target::Gles(t),
                    ..
                }),
                Renderers::Gles(r),
            ) => read_target(r, t, size),
            (
                Some(Surface {
                    target: Target::Pixman(t),
                    ..
                }),
                Renderers::Pixman(r),
            ) => read_target(r, t, size),
            _ => Err("nothing presented yet".into()),
        },
        Backend::Udev(_) => Err("not headless".into()),
    };
    put_back(comp, renderer);
    result.map(|px| (size.w as u32, size.h as u32, px))
}
