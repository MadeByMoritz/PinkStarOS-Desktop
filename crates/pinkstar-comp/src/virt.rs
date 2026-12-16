// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Screens without a socket: a program asks for one over the IPC, takes its
//! picture like that of any other screen and sends it somewhere, such as to
//! a wireless display. The screen lasts as long as the connection that asked
//! for it, so it never outlives a program that crashed.

use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::renderer::element::RenderElementStates;
use smithay::backend::renderer::{ImportAll, ImportMem, Renderer};
use smithay::output::{Mode, Output, PhysicalProperties, Scale, Subpixel};
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::wayland_protocols::wp::presentation_time::server::wp_presentation_feedback;
use smithay::utils::Transform;
use smithay::wayland::presentation::Refresh;
use tracing::{info, warn};

use crate::backend::{self, Rendered, Renderers};
use crate::render;
use crate::state::Comp;

/// Frames a second: what displays in the network get.
const REFRESH: i32 = 30_000;
/// As many as can be told apart in the settings.
const MOST: usize = 4;
const SIZES: std::ops::RangeInclusive<u32> = 320..=7680;

pub struct Virtual {
    output: Output,
    /// Nothing is drawn here, captures do that. The tracker tells what
    /// changed and which windows are visible.
    tracker: OutputDamageTracker,
    drawn: bool,
    /// The IPC connection that owns it.
    owner: u64,
}

impl Comp {
    pub fn is_virtual(&self, output: &Output) -> bool {
        self.virtuals.iter().any(|v| v.output == *output)
    }

    /// Adds a screen for the connection `owner` and returns its name.
    /// `label` is what people call it; its place is remembered by that.
    pub fn add_virtual(
        &mut self,
        owner: u64,
        label: &str,
        (width, height): (u32, u32),
    ) -> Result<String, String> {
        if !SIZES.contains(&width) || !SIZES.contains(&height) {
            return Err(format!("a screen cannot have {width}x{height} pixels"));
        }
        let name = (1..=MOST)
            .map(|n| format!("CAST-{n}"))
            .find(|n| self.head(n).is_none())
            .ok_or("too many virtual screens")?;
        let output = Output::new(
            name.clone(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: String::new(),
                model: label.to_owned(),
                serial_number: String::new(),
            },
        );
        let mode = Mode {
            size: (width as i32, height as i32).into(),
            refresh: REFRESH,
        };
        output.add_mode(mode);
        output.set_preferred(mode);
        output.change_current_state(
            Some(mode),
            Some(Transform::Normal),
            Some(Scale::Integer(1)),
            None,
        );
        output
            .user_data()
            .insert_if_missing(|| crate::outputs::ScreenId(format!("virtual {label}")));
        info!(output = %name, label, width, height, "virtual screen");
        self.virtuals.push(Virtual {
            output: output.clone(),
            tracker: OutputDamageTracker::from_output(&output),
            drawn: false,
            owner,
        });
        self.add_output(&output);
        backend::queue_redraw(self, &output);
        Ok(name)
    }

    /// The connection `owner` is gone, and with it its screens.
    pub fn remove_virtuals(&mut self, owner: u64) {
        let (gone, rest) = std::mem::take(&mut self.virtuals)
            .into_iter()
            .partition(|v| v.owner == owner);
        self.virtuals = rest;
        let gone: Vec<Virtual> = gone;
        for v in gone {
            self.remove_output(&v.output);
        }
    }
}

fn track<R>(
    comp: &mut Comp,
    renderer: &mut R,
    output: &Output,
) -> Option<(bool, RenderElementStates)>
where
    R: Renderer + ImportAll + ImportMem,
    R::TextureId: Send + Clone + 'static,
{
    let elements = render::output_elements(comp, renderer, output, true);
    let v = comp.virtuals.iter_mut().find(|v| v.output == *output)?;
    match v.tracker.damage_output(usize::from(v.drawn), &elements) {
        Ok((damage, states)) => {
            v.drawn = true;
            Some((damage.is_some(), states))
        }
        Err(e) => {
            warn!("virtual screen: {e}");
            None
        }
    }
}

/// One frame of a virtual screen: tells captures and windows about it.
pub fn render(comp: &mut Comp, output: &Output) -> Rendered {
    // As a mirror it has no picture of its own; captures get the source's.
    if comp.mirror_source(output).is_some() {
        return Rendered::Skipped;
    }
    let Some(mut renderer) = backend::take_renderer(comp) else {
        return Rendered::Skipped;
    };
    let result = match &mut renderer {
        Renderers::Gles(r) => track(comp, r, output),
        Renderers::Pixman(r) => track(comp, r, output),
    };
    backend::put_renderer(comp, renderer);
    let Some((changed, states)) = result else {
        return Rendered::Skipped;
    };
    render::post_repaint(comp, output, Some(&states));
    if !changed {
        return Rendered::NoDamage;
    }
    let mut feedback = render::presentation_feedback(comp, output, &states);
    let o = output.clone();
    let refresh = backend::frame_duration(output);
    let timer = comp
        .lh
        .insert_source(Timer::from_duration(refresh), move |_, _, comp| {
            feedback.presented(
                comp.clock.now(),
                Refresh::Fixed(refresh),
                0,
                wp_presentation_feedback::Kind::empty(),
            );
            backend::vblank(comp, &o);
            TimeoutAction::Drop
        });
    match timer {
        Ok(_) => Rendered::Submitted,
        Err(_) => Rendered::Skipped,
    }
}
