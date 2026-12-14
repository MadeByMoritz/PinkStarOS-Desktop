// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Assembling render elements per output, frame callbacks and screenshots.

use std::time::Duration;

use crate::deco::theme::colors;
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::element::memory::MemoryRenderBufferRenderElement;
use smithay::backend::renderer::element::solid::SolidColorRenderElement;
use smithay::backend::renderer::element::surface::{
    render_elements_from_surface_tree, WaylandSurfaceRenderElement,
};
use smithay::backend::renderer::element::{
    default_primary_scanout_output_compare, AsRenderElements, Kind, RenderElementStates,
};
use smithay::backend::renderer::{
    Bind, Color32F, ExportMem, ImportAll, ImportMem, Offscreen, Renderer, Texture,
};
use smithay::desktop::layer_map_for_output;
use smithay::desktop::utils::{
    send_frames_surface_tree, surface_presentation_feedback_flags_from_states,
    surface_primary_scanout_output, take_presentation_feedback_surface_tree,
    update_surface_primary_scanout_output, with_surfaces_surface_tree, OutputPresentationFeedback,
};
use smithay::input::pointer::{CursorImageStatus, CursorImageSurfaceData};
use smithay::output::Output;
use smithay::reexports::wayland_server::Resource;
use smithay::utils::{Logical, Physical, Point, Rectangle, Scale, Size, Transform};
use smithay::wayland::compositor::with_states;
use smithay::wayland::fractional_scale::with_fractional_scale;
use smithay::wayland::shell::wlr_layer::Layer;

use crate::layout::Mode;
use crate::state::Comp;

smithay::backend::renderer::element::render_elements! {
    pub OutputElement<R> where R: ImportAll + ImportMem;
    Surface = WaylandSurfaceRenderElement<R>,
    Memory = MemoryRenderBufferRenderElement<R>,
    Solid = SolidColorRenderElement,
}

/// Colour behind everything, visible only before the background loads.
pub fn clear_color() -> Color32F {
    let [r, g, b, a] = colors::INK.to_premultiplied_f32();
    Color32F::new(r, g, b, a)
}

fn output_scale(output: &Output) -> f64 {
    output.current_scale().fractional_scale()
}

/// Physical size of an output in its current mode, after transform.
pub fn output_physical_size(output: &Output) -> Size<i32, Physical> {
    output
        .current_mode()
        .map(|m| output.current_transform().transform_size(m.size))
        .unwrap_or_default()
}

/// Everything visible on `output`, front to back.
pub fn output_elements<R>(
    comp: &mut Comp,
    renderer: &mut R,
    output: &Output,
    with_cursor: bool,
) -> Vec<OutputElement<R>>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Send + Clone + 'static,
{
    let mut elements: Vec<OutputElement<R>> = Vec::new();
    let Some(out_geo) = comp.space.output_geometry(output) else {
        return elements;
    };
    let scale = output_scale(output);
    let s = Scale::from(scale);
    let name = output.name();

    if with_cursor {
        elements.extend(cursor_elements(comp, renderer, output, out_geo.loc));
    }

    let fullscreen = comp
        .workspaces
        .get(&name)
        .and_then(|ws| ws.active().fullscreen_window())
        .is_some();

    // Layer shell: overlay and top lie above windows (top only without a
    // fullscreen window).
    {
        let map = layer_map_for_output(output);
        let mut upper: Vec<Layer> = vec![Layer::Overlay];
        if !fullscreen {
            upper.push(Layer::Top);
        }
        for layer_kind in upper {
            for layer in map.layers_on(layer_kind).rev() {
                if let Some(geo) = map.layer_geometry(layer) {
                    let loc = geo.loc.to_physical_precise_round(scale);
                    elements.extend(AsRenderElements::<R>::render_elements::<OutputElement<R>>(
                        layer, renderer, loc, s, 1.0,
                    ));
                }
            }
        }
    }

    // Windows, topmost first.
    let placements = comp.visible_placements(&name);
    for (id, mode) in placements.into_iter().rev() {
        let Some(info) = comp.windows.get_mut(&id) else {
            continue;
        };
        let Some((frame, client, _)) = info.frame else {
            continue;
        };
        let geo = info.window.geometry();
        let loc: Point<i32, Logical> =
            Point::from((client.x - out_geo.loc.x, client.y - out_geo.loc.y)) - geo.loc;
        elements.extend(AsRenderElements::<R>::render_elements::<OutputElement<R>>(
            &info.window,
            renderer,
            loc.to_physical_precise_round(scale),
            s,
            1.0,
        ));
        if comp_window_has_ssd(&info.window) && mode != Mode::Fullscreen {
            let origin = Point::from((frame.x - out_geo.loc.x, frame.y - out_geo.loc.y));
            elements.extend(
                info.decoration
                    .elements(renderer, origin, scale)
                    .into_iter()
                    .map(OutputElement::Memory),
            );
        }
    }

    // Tiled windows sit on a dark scrim: the thin gaps between them show a
    // calm, even line instead of slivers of the background picture.
    let tiled = comp
        .visible_placements(&name)
        .iter()
        .any(|(_, mode)| *mode == Mode::Tiled);
    if tiled {
        if let Some(work) = comp.work_area(output) {
            let buffer = comp.scrims.entry(name.clone()).or_default();
            let [r, g, b, a] = colors::INK.with_alpha(230).to_premultiplied_f32();
            buffer.update((work.w, work.h), Color32F::new(r, g, b, a));
            let loc = Point::<i32, Logical>::from((work.x - out_geo.loc.x, work.y - out_geo.loc.y))
                .to_physical_precise_round(scale);
            elements.push(OutputElement::Solid(SolidColorRenderElement::from_buffer(
                buffer,
                loc,
                s,
                1.0,
                Kind::Unspecified,
            )));
        }
    }

    {
        let map = layer_map_for_output(output);
        for layer_kind in [Layer::Bottom, Layer::Background] {
            for layer in map.layers_on(layer_kind).rev() {
                if let Some(geo) = map.layer_geometry(layer) {
                    let loc = geo.loc.to_physical_precise_round(scale);
                    elements.extend(AsRenderElements::<R>::render_elements::<OutputElement<R>>(
                        layer, renderer, loc, s, 1.0,
                    ));
                }
            }
        }
    }

    let phys = output_physical_size(output);
    if let Some((buffer, pixels)) = comp
        .background
        .buffer(&name, (phys.w.max(0) as u32, phys.h.max(0) as u32))
    {
        if let Some(el) =
            crate::decoration::stretched(renderer, (0.0, 0.0).into(), &buffer, pixels, out_geo.size)
        {
            elements.push(OutputElement::Memory(el));
        }
    }
    elements
}

/// Whether the window currently uses server side decorations.
pub fn comp_window_has_ssd(window: &smithay::desktop::Window) -> bool {
    use smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode as DecoMode;
    window
        .toplevel()
        .is_some_and(|t| t.with_pending_state(|s| s.decoration_mode) == Some(DecoMode::ServerSide))
}

fn cursor_elements<R>(
    comp: &mut Comp,
    renderer: &mut R,
    output: &Output,
    out_loc: Point<i32, Logical>,
) -> Vec<OutputElement<R>>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Send + Clone + 'static,
{
    let pos = comp.pointer_location();
    let Some(geo) = comp.space.output_geometry(output) else {
        return Vec::new();
    };
    if !geo.to_f64().contains(pos) {
        return Vec::new();
    }
    let scale = output_scale(output);
    let rel = pos - out_loc.to_f64();
    if let CursorImageStatus::Surface(surface) = &comp.cursor_status {
        if !surface.is_alive() {
            comp.cursor_status = CursorImageStatus::default_named();
        }
    }
    match &comp.cursor_status {
        CursorImageStatus::Hidden => Vec::new(),
        CursorImageStatus::Surface(surface) => {
            let hotspot = with_states(surface, |states| {
                states
                    .data_map
                    .get::<CursorImageSurfaceData>()
                    .and_then(|d| d.lock().ok().map(|a| a.hotspot))
                    .unwrap_or_default()
            });
            let loc = (rel - hotspot.to_f64()).to_physical(scale).to_i32_round();
            render_elements_from_surface_tree(renderer, surface, loc, scale, 1.0, Kind::Cursor)
        }
        CursorImageStatus::Named(icon) => {
            let image = comp.cursor.image(*icon, scale.ceil() as i32);
            let loc = (rel - image.hotspot.to_f64()).to_physical(scale);
            MemoryRenderBufferRenderElement::from_buffer(
                renderer,
                loc,
                &image.buffer,
                None,
                None,
                None,
                Kind::Cursor,
            )
            .map(|e| vec![OutputElement::Memory(e)])
            .unwrap_or_default()
        }
    }
}

/// After rendering: frame callbacks, scan-out bookkeeping and preferred
/// fractional scales for everything on `output`.
pub fn post_repaint(comp: &mut Comp, output: &Output, states: Option<&RenderElementStates>) {
    let time = comp.clock.now();
    let throttle = Some(Duration::from_secs(1));
    let scale = output.current_scale().fractional_scale();
    let update = |surface: &smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
                  data: &smithay::wayland::compositor::SurfaceData| {
        if let Some(states) = states {
            update_surface_primary_scanout_output(
                surface,
                output,
                data,
                None,
                states,
                default_primary_scanout_output_compare,
            );
        }
        if surface_primary_scanout_output(surface, data).as_ref() == Some(output) {
            with_fractional_scale(data, |fs| fs.set_preferred_scale(scale));
        }
    };

    for window in comp.space.elements() {
        if comp.space.outputs_for_element(window).contains(output) {
            window.with_surfaces(|s, d| update(s, d));
            window.send_frame(output, time, throttle, surface_primary_scanout_output);
        }
    }
    let map = layer_map_for_output(output);
    for layer in map.layers() {
        layer.with_surfaces(|s, d| update(s, d));
        layer.send_frame(output, time, throttle, surface_primary_scanout_output);
    }
    drop(map);
    if let CursorImageStatus::Surface(surface) = &comp.cursor_status {
        with_surfaces_surface_tree(surface, |s, d| update(s, d));
        send_frames_surface_tree(
            surface,
            output,
            time,
            throttle,
            surface_primary_scanout_output,
        );
    }
}

/// Presentation feedback for everything shown on `output`.
pub fn presentation_feedback(
    comp: &Comp,
    output: &Output,
    states: &RenderElementStates,
) -> OutputPresentationFeedback {
    let mut feedback = OutputPresentationFeedback::new(output);
    for window in comp.space.elements() {
        if comp.space.outputs_for_element(window).contains(output) {
            window.take_presentation_feedback(
                &mut feedback,
                surface_primary_scanout_output,
                |surface, _| surface_presentation_feedback_flags_from_states(surface, None, states),
            );
        }
    }
    let map = layer_map_for_output(output);
    for layer in map.layers() {
        layer.take_presentation_feedback(
            &mut feedback,
            surface_primary_scanout_output,
            |surface, _| surface_presentation_feedback_flags_from_states(surface, None, states),
        );
    }
    drop(map);
    if let CursorImageStatus::Surface(surface) = &comp.cursor_status {
        take_presentation_feedback_surface_tree(
            surface,
            &mut feedback,
            surface_primary_scanout_output,
            |surface, _| surface_presentation_feedback_flags_from_states(surface, None, states),
        );
    }
    feedback
}

/// Render `elements` offscreen and read back RGBA8 pixels.
pub fn capture<R, T>(
    renderer: &mut R,
    size: Size<i32, Physical>,
    scale: f64,
    elements: &[OutputElement<R>],
) -> Result<Vec<u8>, String>
where
    R: Renderer + ImportAll + ImportMem + Offscreen<T> + Bind<T> + ExportMem,
    R::TextureId: Send + Clone + Texture + 'static,
{
    if size.w <= 0 || size.h <= 0 {
        return Err("output has no size".into());
    }
    let buffer_size = size.to_logical(1).to_buffer(1, Transform::Normal);
    let mut target = renderer
        .create_buffer(Fourcc::Abgr8888, buffer_size)
        .map_err(|e| format!("cannot create offscreen buffer: {e}"))?;
    let mut framebuffer = renderer
        .bind(&mut target)
        .map_err(|e| format!("cannot bind offscreen buffer: {e}"))?;
    let mut tracker = OutputDamageTracker::new(size, scale, Transform::Normal);
    tracker
        .render_output(renderer, &mut framebuffer, 0, elements, clear_color())
        .map_err(|e| format!("rendering failed: {e:?}"))?;
    let mapping = renderer
        .copy_framebuffer(
            &framebuffer,
            Rectangle::from_size(buffer_size),
            Fourcc::Abgr8888,
        )
        .map_err(|e| format!("cannot read back pixels: {e}"))?;
    let data = renderer
        .map_texture(&mapping)
        .map_err(|e| format!("cannot map pixels: {e}"))?;
    Ok(data.to_vec())
}

/// Write RGBA8 pixels as PNG.
pub fn write_png(
    path: &std::path::Path,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    // Screenshots are opaque; force alpha so viewers do not show holes where
    // a client left its buffer translucent.
    let mut data = rgba.to_vec();
    for px in data.as_chunks_mut::<4>().0 {
        px[3] = 255;
    }
    writer.write_image_data(&data).map_err(|e| e.to_string())?;
    Ok(())
}
