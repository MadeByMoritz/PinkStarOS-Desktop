// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Backends and the frame scheduling shared by them.
//!
//! Each output is in one of a few redraw states. A redraw is only started
//! when something asked for it, and the next one waits for the VBlank of the
//! previous frame. When a redraw finds no damage, frame callbacks still go
//! out, and a single timer of one refresh interval stands in for the VBlank
//! so clients that redraw without damage do not spin. With nothing to do,
//! no timer is armed and the event loop sleeps.

mod devices;
pub mod headless;
pub mod udev;

use std::cell::RefCell;
use std::path::Path;
use std::time::Duration;

use smithay::backend::allocator::dmabuf::Dmabuf;
use smithay::backend::allocator::{Format, Fourcc, Modifier};
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::renderer::pixman::PixmanRenderer;
use smithay::output::Output;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::RegistrationToken;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use tracing::{debug, info, warn};

use crate::state::Comp;

// Only one instance exists per process, so the size difference between the
// variants does not matter.
#[allow(clippy::large_enum_variant)]
pub(crate) enum Renderers {
    Gles(GlesRenderer),
    Pixman(PixmanRenderer),
}

pub enum Backend {
    Udev(Box<udev::UdevData>),
    Headless(Box<headless::HeadlessData>),
}

impl Backend {
    pub fn seat_name(&self) -> String {
        match self {
            Backend::Udev(data) => data.seat_name(),
            Backend::Headless(_) => "seat0".into(),
        }
    }
}

/// Outcome of one render attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rendered {
    /// A frame was queued; a VBlank (real or emulated) will follow.
    Submitted,
    /// Nothing changed on screen.
    NoDamage,
    /// Rendering is impossible right now (e.g. session inactive).
    Skipped,
}

#[derive(Debug, Default)]
enum RedrawState {
    #[default]
    Idle,
    Queued,
    WaitingForVBlank {
        redraw_needed: bool,
    },
    WaitingForEstimate {
        token: RegistrationToken,
        queued: bool,
    },
}

#[derive(Default)]
struct OutputRedraw(RefCell<RedrawState>);

fn with_state<T>(output: &Output, f: impl FnOnce(&mut RedrawState) -> T) -> T {
    let data = output.user_data();
    data.insert_if_missing(OutputRedraw::default);
    match data.get::<OutputRedraw>() {
        Some(cell) => f(&mut cell.0.borrow_mut()),
        None => f(&mut RedrawState::Idle),
    }
}

/// Duration of one refresh cycle of an output.
pub fn frame_duration(output: &Output) -> Duration {
    let mhz = output.current_mode().map(|m| m.refresh).unwrap_or(60_000);
    let mhz = if mhz <= 0 { 60_000 } else { mhz };
    Duration::from_nanos(1_000_000_000_000 / mhz as u64)
}

/// Ask for a new frame on `output`.
pub fn queue_redraw(comp: &mut Comp, output: &Output) {
    let start = with_state(output, |state| {
        debug!(state = ?state, "queue redraw");
        match state {
            RedrawState::Idle => {
                *state = RedrawState::Queued;
                true
            }
            RedrawState::Queued => false,
            RedrawState::WaitingForVBlank { redraw_needed } => {
                *redraw_needed = true;
                false
            }
            RedrawState::WaitingForEstimate { queued, .. } => {
                *queued = true;
                false
            }
        }
    });
    if start {
        let output = output.clone();
        comp.lh.insert_idle(move |comp| redraw(comp, &output));
    }
    // Screens that mirror this one show the same change.
    for mirror in comp.mirrors_of(output) {
        queue_redraw(comp, &mirror);
    }
}

pub fn queue_redraw_all(comp: &mut Comp) {
    for output in comp.outputs() {
        queue_redraw(comp, &output);
    }
}

fn redraw(comp: &mut Comp, output: &Output) {
    if !with_state(output, |s| matches!(s, RedrawState::Queued)) {
        return;
    }
    // Outputs that were removed meanwhile are no longer in the space; a
    // mirror never is, it draws the picture of its source.
    if !comp.space.outputs().any(|o| o == output) && comp.mirror_source(output).is_none() {
        with_state(output, |s| *s = RedrawState::Idle);
        return;
    }
    comp.check_lock_client();
    let result = if comp.idle.screen_off {
        // A blank screen shows nothing; the next input wakes it.
        Rendered::Skipped
    } else {
        match &comp.backend {
            _ if comp.is_virtual(output) => crate::virt::render(comp, output),
            Backend::Udev(_) => udev::render(comp, output),
            Backend::Headless(_) => headless::render(comp, output),
        }
    };
    if comp.lock.is_locked() {
        let name = output.name();
        if result == Rendered::Submitted {
            comp.lock.pending_frames.insert(name);
        } else {
            // Nothing changed, or nothing is shown at all: the screen
            // already hides the desktop.
            comp.lock_frame_shown(&name);
        }
    }
    comp.frame_stats.rendered(&output.name());
    if result != Rendered::Submitted {
        comp.frame_stats.not_submitted(&output.name());
    }
    debug!(result = ?result, "rendered");
    match result {
        Rendered::Submitted => {
            with_state(output, |s| {
                *s = RedrawState::WaitingForVBlank {
                    redraw_needed: false,
                }
            });
        }
        Rendered::NoDamage => {
            let o = output.clone();
            let token = comp.lh.insert_source(
                Timer::from_duration(frame_duration(output)),
                move |_, _, comp| {
                    estimate_elapsed(comp, &o);
                    TimeoutAction::Drop
                },
            );
            match token {
                Ok(token) => with_state(output, |s| {
                    *s = RedrawState::WaitingForEstimate {
                        token,
                        queued: false,
                    }
                }),
                Err(_) => with_state(output, |s| *s = RedrawState::Idle),
            }
        }
        Rendered::Skipped => with_state(output, |s| *s = RedrawState::Idle),
    }
}

/// Remembers per output whether the last check still saw an animation, so
/// that exactly one more frame shows the final state after it ended.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct AnimationTail {
    last: bool,
}

impl AnimationTail {
    /// Feed whether animations run now; returns whether a frame is wanted.
    pub fn step(&mut self, animating: bool) -> bool {
        let wanted = animating || self.last;
        self.last = animating;
        wanted
    }
}

/// Whether running (or just finished) animations on `output` need the next
/// frame. Animations drive themselves this way, with no input or client
/// event needed, and the compositor falls idle right after the last one.
fn animation_wants_frame(comp: &mut Comp, output: &Output) -> bool {
    let name = output.name();
    // A mirror has no animations of its own; it follows its source.
    let shown = comp
        .mirror_source(output)
        .map(|source| source.name())
        .unwrap_or_else(|| name.clone());
    let animating = comp.animating(&shown);
    comp.animation_tails
        .entry(name)
        .or_default()
        .step(animating)
}

fn estimate_elapsed(comp: &mut Comp, output: &Output) {
    // An animation must keep driving frames even when one step happened to
    // produce no damage (for example while a window is still transparent).
    let wants = animation_wants_frame(comp, output);
    let again = with_state(output, |s| {
        let again = wants || matches!(s, RedrawState::WaitingForEstimate { queued: true, .. });
        *s = if again {
            RedrawState::Queued
        } else {
            RedrawState::Idle
        };
        again
    });
    if again {
        redraw(comp, output);
    }
}

/// The frame queued on `output` is on screen now.
pub fn vblank(comp: &mut Comp, output: &Output) {
    if comp.lock.pending_frames.remove(&output.name()) {
        comp.lock_frame_shown(&output.name());
    }
    let duration = frame_duration(output);
    let wants = animation_wants_frame(comp, output);
    if !comp.first_frame_logged {
        comp.first_frame_logged = true;
        // XWayland is not needed for the first frame; start it right after.
        if !comp.greeter {
            comp.lh.insert_idle(|comp| comp.start_xwayland());
        }
        info!(
            elapsed_ms = comp.start.elapsed().as_millis() as u64,
            output = %output.name(),
            "first frame presented"
        );
    }
    let again = with_state(output, |s| {
        let again = wants
            || matches!(
                s,
                RedrawState::WaitingForVBlank {
                    redraw_needed: true
                }
            );
        *s = if again {
            RedrawState::Queued
        } else {
            RedrawState::Idle
        };
        again
    });
    comp.frame_stats.vblank(&output.name(), duration, again);
    if again {
        redraw(comp, output);
    }
}

/// Forget the redraw state, e.g. after a session switch.
pub fn reset_redraw(comp: &mut Comp, output: &Output) {
    let token = with_state(output, |s| {
        let token = match s {
            RedrawState::WaitingForEstimate { token, .. } => Some(*token),
            _ => None,
        };
        *s = RedrawState::Idle;
        token
    });
    if let Some(token) = token {
        comp.lh.remove(token);
    }
}

/// Keep a picture of a closing window for its fade-out.
pub fn snapshot_closing(comp: &mut Comp, id: crate::state::WinId) {
    if !comp.animations_enabled() {
        return;
    }
    let snapshot = match &comp.backend {
        Backend::Udev(_) => udev::snapshot(comp, id),
        Backend::Headless(_) => headless::snapshot(comp, id),
    };
    if let Some((output, frame, snapshot)) = snapshot {
        comp.closing.push(crate::anim::Closing {
            output: output.clone(),
            frame,
            snapshot,
            anim: crate::anim::Animation::new(crate::anim::OPEN_CLOSE_MS),
        });
        if let Some(o) = comp.output_by_name(&output) {
            queue_redraw(comp, &o);
        }
    }
}

/// Fresh RGBA8 pixels of an output (without the cursor).
pub fn capture(comp: &mut Comp, output: &Output) -> Result<(u32, u32, Vec<u8>), String> {
    capture_with_cursor(comp, output, false)
}

/// Fresh RGBA8 pixels of an output, with or without the cursor.
pub fn capture_with_cursor(
    comp: &mut Comp,
    output: &Output,
    cursor: bool,
) -> Result<(u32, u32, Vec<u8>), String> {
    match &comp.backend {
        Backend::Udev(_) => udev::capture(comp, output, cursor),
        Backend::Headless(_) => headless::capture(comp, output, cursor),
    }
}

/// The formats a client may give a GPU buffer for a capture, and the node
/// to allocate it on. `None` without a GPU.
pub fn capture_formats(
    comp: &Comp,
) -> Option<smithay::wayland::image_copy_capture::DmabufConstraints> {
    let (renderer, node) = match &comp.backend {
        Backend::Udev(d) => (d.renderer.as_ref()?, d.dmabuf.as_ref()?.1),
        Backend::Headless(d) => (d.renderer.as_ref()?, d.render_node?),
    };
    let Renderers::Gles(r) = renderer else {
        return None;
    };
    let mut formats: Vec<(Fourcc, Vec<Modifier>)> = Vec::new();
    for f in r.egl_context().dmabuf_render_formats().iter() {
        if !matches!(f.code, Fourcc::Xrgb8888 | Fourcc::Argb8888) {
            continue;
        }
        match formats.iter_mut().find(|(code, _)| *code == f.code) {
            Some((_, modifiers)) => modifiers.push(f.modifier),
            None => formats.push((f.code, vec![f.modifier])),
        }
    }
    (!formats.is_empty()).then_some(())?;
    Some(smithay::wayland::image_copy_capture::DmabufConstraints {
        node: smithay::backend::drm::DrmNode::from_dev_id(node).ok()?,
        formats,
    })
}

/// Paints a screen or window into a GPU buffer of a client.
pub fn capture_into(
    comp: &mut Comp,
    what: &crate::capture::Shot,
    cursor: bool,
    target: &mut smithay::backend::allocator::dmabuf::Dmabuf,
) -> Result<(), String> {
    use crate::capture::Shot;
    let (size, scale) = what.size(comp).ok_or("nothing to show")?;
    let taken = match &mut comp.backend {
        Backend::Udev(d) => d.renderer.take(),
        Backend::Headless(d) => d.renderer.take(),
    };
    let Some(mut renderer) = taken else {
        return Err("no renderer".into());
    };
    let result = match &mut renderer {
        Renderers::Gles(r) => {
            let elements = match what {
                Shot::Output(o) => crate::render::output_elements(comp, r, o, cursor),
                Shot::Window(id) => crate::render::window_alone(comp, r, *id),
            };
            crate::render::paint_into(r, target, size, scale, &elements)
        }
        Renderers::Pixman(_) => Err("no GPU".into()),
    };
    match &mut comp.backend {
        Backend::Udev(d) => d.renderer = Some(renderer),
        Backend::Headless(d) => d.renderer = Some(renderer),
    }
    result
}

/// RGBA8 pixels of a window with its frame.
pub fn capture_window(
    comp: &mut Comp,
    id: crate::state::WinId,
) -> Result<(u32, u32, Vec<u8>), String> {
    match &comp.backend {
        Backend::Udev(_) => udev::capture_window(comp, id),
        Backend::Headless(_) => headless::capture_window(comp, id),
    }
}

pub fn screenshot(
    comp: &mut Comp,
    output: &Output,
    path: &Path,
    presented: bool,
) -> Result<(), String> {
    let (w, h, pixels) = match &comp.backend {
        Backend::Udev(_) => udev::capture(comp, output, false)?,
        Backend::Headless(_) if presented => headless::presented(comp, output)?,
        Backend::Headless(_) => headless::capture(comp, output, false)?,
    };
    crate::render::write_png(path, w, h, &pixels)?;
    info!(path = %path.display(), "screenshot written");
    Ok(())
}

pub fn change_vt(comp: &mut Comp, vt: i32) -> Result<(), String> {
    match &mut comp.backend {
        Backend::Udev(data) => data.change_vt(vt),
        Backend::Headless(_) => {
            warn!(vt, "VT switch ignored in headless mode");
            Ok(())
        }
    }
}

pub fn import_dmabuf(comp: &mut Comp, dmabuf: &Dmabuf) -> bool {
    match &mut comp.backend {
        Backend::Udev(data) => data.import_dmabuf(dmabuf),
        Backend::Headless(data) => data.import_dmabuf(dmabuf),
    }
}

/// Offer dmabuf client buffers: the formats the renderer can sample, on
/// the GPU `device` (its render node), with the formats the primary plane
/// can show directly for fullscreen windows.
pub fn create_dmabuf_global(
    comp: &mut Comp,
    formats: Vec<Format>,
    device: libc::dev_t,
    scanout_formats: &[Format],
) {
    if formats.is_empty() {
        return;
    }
    let feedbacks = match crate::dmabuf::Feedbacks::new(device, &formats, scanout_formats) {
        Ok(f) => f,
        Err(e) => {
            warn!("no dmabuf support: {e}");
            return;
        }
    };
    match &comp.dmabuf {
        Some(global) => global.set_feedbacks(feedbacks),
        None => {
            comp.dmabuf = Some(crate::dmabuf::DmabufGlobal::new(
                &comp.dh, formats, feedbacks,
            ))
        }
    }
}

/// Import the buffers a commit attached to `surface` and its subsurfaces
/// right away instead of in the next render pass.
pub fn early_import(comp: &mut Comp, surface: &WlSurface) {
    match &mut comp.backend {
        Backend::Udev(data) => data.early_import(surface),
        Backend::Headless(data) => data.early_import(surface),
    }
}

/// Turn the screens on or off (DPMS on real outputs).
pub fn set_screen_power(comp: &mut Comp, on: bool) {
    if let Backend::Udev(_) = comp.backend {
        udev::set_screen_power(comp, on);
    }
    if on {
        for output in comp.rendered_outputs() {
            reset_redraw(comp, &output);
        }
    }
}

/// The renderer, for as long as a frame takes. `None` while there is none or
/// the session is in the background. [`put_renderer`] gives it back.
pub(crate) fn take_renderer(comp: &mut Comp) -> Option<Renderers> {
    match &mut comp.backend {
        Backend::Udev(data) => data.take_renderer(),
        Backend::Headless(data) => data.renderer.take(),
    }
}

pub(crate) fn put_renderer(comp: &mut Comp, renderer: Renderers) {
    match &mut comp.backend {
        Backend::Udev(data) => data.renderer = Some(renderer),
        Backend::Headless(data) => data.renderer = Some(renderer),
    }
}

/// Switch one output to another of its modes. On an error the output is
/// left in a state where switching back to the old mode may be tried.
pub fn set_output_mode(
    comp: &mut Comp,
    output: &Output,
    mode: smithay::output::Mode,
) -> Result<(), String> {
    match &comp.backend {
        _ if comp.is_virtual(output) => Ok(()),
        Backend::Udev(_) => udev::set_mode(comp, output, mode),
        Backend::Headless(_) => headless::set_mode(comp, output, mode),
    }
}

/// Switch one output off (it gets no more frames) or back on.
pub fn set_output_power(comp: &mut Comp, output: &Output, on: bool) {
    match &comp.backend {
        Backend::Udev(_) => udev::set_output_power(comp, output, on),
        Backend::Headless(_) => headless::set_output_power(comp, output, on),
    }
    reset_redraw(comp, output);
}

pub fn apply_input_config(comp: &mut Comp) {
    let input = comp.input_settings();
    if let Backend::Udev(data) = &mut comp.backend {
        data.apply_input_config(&input);
    }
    comp.follow_touchpad();
}

/// Lights caps, num and scroll lock on the keyboards.
pub fn show_leds(comp: &mut Comp, leds: smithay::input::keyboard::LedState) {
    if let Backend::Udev(data) = &mut comp.backend {
        data.show_leds(leds);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animation_gets_one_final_frame_then_idles() {
        let mut tail = AnimationTail::default();
        // Three animated frames, then the animation is over.
        let wanted: Vec<bool> = [true, true, true, false, false, false]
            .into_iter()
            .map(|a| tail.step(a))
            .collect();
        assert_eq!(wanted, vec![true, true, true, true, false, false]);
    }

    #[test]
    fn no_animation_means_no_frames() {
        let mut tail = AnimationTail::default();
        assert!(!tail.step(false));
        assert!(!tail.step(false));
    }
}
