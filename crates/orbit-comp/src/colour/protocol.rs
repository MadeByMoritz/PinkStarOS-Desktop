// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `wp_color_management_v1`: windows say which colours and how much light
//! their numbers mean, and learn what the screen shows. Players and
//! browsers use it for HDR video, games through Vulkan.
//!
//! Offered are descriptions by named or free primaries and named curves.
//! Profiles from files are for screens here, not for windows.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use smithay::backend::renderer::element::Id;
use smithay::reexports::wayland_protocols::wp::color_management::v1::server::{
    wp_color_management_output_v1::{self as output_v1, WpColorManagementOutputV1},
    wp_color_management_surface_feedback_v1::{
        self as feedback_v1, WpColorManagementSurfaceFeedbackV1,
    },
    wp_color_management_surface_v1::{self as surface_v1, WpColorManagementSurfaceV1},
    wp_color_manager_v1::{
        self as manager_v1, Feature, Primaries as Named, RenderIntent, TransferFunction,
        WpColorManagerV1,
    },
    wp_image_description_creator_params_v1::{
        self as params_v1, WpImageDescriptionCreatorParamsV1,
    },
    wp_image_description_info_v1::{self as info_v1, WpImageDescriptionInfoV1},
    wp_image_description_v1::{self as description_v1, Cause, WpImageDescriptionV1},
};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::{
    Client, DataInit, DisplayHandle, New, Resource, WEnum, Weak,
};
use smithay::wayland::compositor::{with_states, Cacheable};
use smithay::wayland::{Dispatch2, GlobalDispatch2};

use super::draw::{Described, Description, Target};
use super::math::{Curve, Primaries, PQ_PEAK};
use crate::state::Comp;

const VERSION: u32 = 1;

const CURVES: [(TransferFunction, Curve); 7] = [
    (TransferFunction::Bt1886, Curve::Gamma(2.4)),
    (TransferFunction::Gamma22, Curve::Gamma(2.2)),
    (TransferFunction::Gamma28, Curve::Gamma(2.8)),
    (TransferFunction::Srgb, Curve::Srgb),
    (TransferFunction::ExtLinear, Curve::Linear),
    (TransferFunction::St2084Pq, Curve::Pq),
    (TransferFunction::Hlg, Curve::Hlg),
];

const NAMED: [(Named, Primaries); 9] = [
    (Named::Srgb, Primaries::SRGB),
    (Named::PalM, Primaries::PAL_M),
    (Named::Pal, Primaries::PAL),
    (Named::Ntsc, Primaries::NTSC),
    (Named::GenericFilm, Primaries::FILM),
    (Named::Bt2020, Primaries::BT2020),
    (Named::DciP3, Primaries::DCI_P3),
    (Named::DisplayP3, Primaries::DISPLAY_P3),
    (Named::AdobeRgb, Primaries::ADOBE_RGB),
];

/// Light a curve has by itself: of the number one, of white, brightest.
fn light(curve: Curve) -> (f64, f64, f64) {
    match curve {
        Curve::Pq => (PQ_PEAK, 203.0, 1000.0),
        Curve::Hlg => (1000.0, 203.0, 1000.0),
        Curve::Gamma(g) if g > 2.3 && g < 2.5 => (100.0, 100.0, 100.0),
        _ => (80.0, 80.0, 80.0),
    }
}

/// Descriptions are told apart by a number; equal numbers are equal.
static NEXT: AtomicU32 = AtomicU32::new(1);

#[derive(Debug, Clone)]
struct Known {
    description: Arc<Description>,
    identity: u32,
}

impl Known {
    fn new(description: Description) -> Self {
        // sRGB always has the same number, all others a new one.
        let identity = if description == Description::SRGB {
            0xFFFF_FFFF
        } else {
            NEXT.fetch_add(1, Ordering::Relaxed)
        };
        Self {
            description: Arc::new(description),
            identity,
        }
    }
}

/// What the colour objects of a compositor know.
#[derive(Debug, Default)]
pub struct Colours {
    /// Surfaces that ever described their colours.
    surfaces: Vec<Weak<WlSurface>>,
    outputs: Vec<(Weak<WpColorManagementOutputV1>, String)>,
    feedbacks: Vec<(Weak<WpColorManagementSurfaceFeedbackV1>, Weak<WlSurface>)>,
    /// What windows are told about the screens, by their names.
    shown: Vec<(String, Known)>,
}

/// The description in effect with the content of a surface.
#[derive(Debug, Clone, Default)]
struct SurfaceColours(Option<Arc<Description>>);

impl Cacheable for SurfaceColours {
    fn commit(&mut self, _dh: &DisplayHandle) -> Self {
        self.clone()
    }

    fn merge_into(self, into: &mut Self, _dh: &DisplayHandle) {
        *into = self;
    }
}

/// Marks a surface that has a colour object.
#[derive(Default)]
struct Taken(std::sync::atomic::AtomicBool);

/// What a screen with this target shows, told to windows.
pub fn description_of(target: &Target) -> Description {
    if target.curve == Curve::Pq {
        Description {
            curve: Curve::Pq,
            primaries: target.primaries,
            full: PQ_PEAK,
            white: target.white,
            peak: target.peak,
        }
    } else {
        Description::SRGB
    }
}

impl Comp {
    pub fn announce_colours(dh: &DisplayHandle) {
        dh.create_global::<Comp, WpColorManagerV1, _>(VERSION, Manager);
    }

    /// Windows with colours of their own, by the ids their pieces have
    /// while drawing.
    pub fn described(&mut self) -> Described {
        self.colours.surfaces.retain(|s| s.is_alive());
        self.colours
            .surfaces
            .iter()
            .filter_map(|s| s.upgrade().ok())
            .filter_map(|s| {
                let d = with_states(&s, |states| {
                    states
                        .cached_state
                        .get::<SurfaceColours>()
                        .current()
                        .0
                        .clone()
                })?;
                Some((Id::from_wayland_resource(&s), d))
            })
            .collect()
    }

    /// Tells windows what the screens show now.
    pub fn tell_colours(&mut self, screens: Vec<(String, Description)>) {
        let old = std::mem::take(&mut self.colours.shown);
        let mut changed = Vec::new();
        for (name, d) in screens {
            let known = old
                .iter()
                .find(|(n, k)| *n == name && *k.description == d)
                .map(|(_, k)| k.clone());
            if known.is_none() {
                changed.push(name.clone());
            }
            let known = known.unwrap_or_else(|| Known::new(d));
            self.colours.shown.push((name, known));
        }
        if changed.is_empty() {
            return;
        }
        self.colours.outputs.retain(|(o, _)| o.is_alive());
        for (object, name) in &self.colours.outputs {
            if changed.contains(name) {
                if let Ok(object) = object.upgrade() {
                    object.image_description_changed();
                }
            }
        }
        let preferred = self.preferred().identity;
        self.colours.feedbacks.retain(|(f, _)| f.is_alive());
        for (object, _) in &self.colours.feedbacks {
            if let Ok(object) = object.upgrade() {
                object.preferred_changed(preferred);
            }
        }
    }

    /// What windows best use: HDR as soon as a screen shows it.
    fn preferred(&self) -> Known {
        self.colours
            .shown
            .iter()
            .map(|(_, k)| k)
            .max_by(|a, b| a.description.peak.total_cmp(&b.description.peak))
            .cloned()
            .unwrap_or_else(|| Known::new(Description::SRGB))
    }

    fn of_screen(&self, name: &str) -> Option<Known> {
        self.colours
            .shown
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, k)| k.clone())
    }
}

pub struct Manager;

impl GlobalDispatch2<WpColorManagerV1, Comp> for Manager {
    fn bind(
        &self,
        _state: &mut Comp,
        _dh: &DisplayHandle,
        _client: &Client,
        resource: New<WpColorManagerV1>,
        data_init: &mut DataInit<'_, Comp>,
    ) {
        let manager = data_init.init(resource, Manager);
        manager.supported_intent(RenderIntent::Perceptual);
        for feature in [
            Feature::Parametric,
            Feature::SetPrimaries,
            Feature::SetTfPower,
            Feature::SetLuminances,
            Feature::SetMasteringDisplayPrimaries,
        ] {
            manager.supported_feature(feature);
        }
        for (name, _) in CURVES {
            manager.supported_tf_named(name);
        }
        for (name, _) in NAMED {
            manager.supported_primaries_named(name);
        }
        manager.done();
    }
}

/// Says that a description can be used.
fn ready(
    data_init: &mut DataInit<'_, Comp>,
    resource: New<WpImageDescriptionV1>,
    known: Option<Known>,
    tells: bool,
) {
    let identity = known.as_ref().map(|k| k.identity);
    let object = data_init.init(resource, DescriptionData { known, tells });
    match identity {
        Some(identity) => object.ready(identity),
        None => object.failed(Cause::NoOutput, "the screen is gone".into()),
    }
}

impl Dispatch2<WpColorManagerV1, Comp> for Manager {
    fn request(
        &self,
        state: &mut Comp,
        _client: &Client,
        resource: &WpColorManagerV1,
        request: manager_v1::Request,
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Comp>,
    ) {
        match request {
            manager_v1::Request::GetOutput { id, output } => {
                let name = smithay::output::Output::from_resource(&output)
                    .map(|o| o.name())
                    .unwrap_or_default();
                let object = data_init.init(id, OutputData(name.clone()));
                state.colours.outputs.push((object.downgrade(), name));
            }
            manager_v1::Request::GetSurface { id, surface } => {
                let taken = with_states(&surface, |states| {
                    states
                        .data_map
                        .get_or_insert_threadsafe(Taken::default)
                        .0
                        .swap(true, Ordering::Relaxed)
                });
                if taken {
                    resource.post_error(
                        manager_v1::Error::SurfaceExists,
                        "the surface has a colour object already",
                    );
                    return;
                }
                data_init.init(id, SurfaceData(surface.downgrade()));
                state.colours.surfaces.push(surface.downgrade());
            }
            manager_v1::Request::GetSurfaceFeedback { id, surface } => {
                let object = data_init.init(id, FeedbackData(surface.downgrade()));
                state
                    .colours
                    .feedbacks
                    .push((object.downgrade(), surface.downgrade()));
            }
            manager_v1::Request::CreateParametricCreator { obj } => {
                data_init.init(obj, ParamsData::default());
            }
            manager_v1::Request::CreateIccCreator { .. }
            | manager_v1::Request::CreateWindowsScrgb { .. } => {
                resource.post_error(
                    manager_v1::Error::UnsupportedFeature,
                    "this feature was not offered",
                );
            }
            // `destroy`; the rest is newer than what is offered.
            _ => {}
        }
    }
}

pub struct OutputData(String);

impl Dispatch2<WpColorManagementOutputV1, Comp> for OutputData {
    fn request(
        &self,
        state: &mut Comp,
        _client: &Client,
        _resource: &WpColorManagementOutputV1,
        request: output_v1::Request,
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Comp>,
    ) {
        if let output_v1::Request::GetImageDescription { image_description } = request {
            let known = state.of_screen(&self.0);
            ready(data_init, image_description, known, true);
        }
    }
}

pub struct FeedbackData(Weak<WlSurface>);

impl Dispatch2<WpColorManagementSurfaceFeedbackV1, Comp> for FeedbackData {
    fn request(
        &self,
        state: &mut Comp,
        _client: &Client,
        resource: &WpColorManagementSurfaceFeedbackV1,
        request: feedback_v1::Request,
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Comp>,
    ) {
        let id = match request {
            feedback_v1::Request::GetPreferred { image_description }
            | feedback_v1::Request::GetPreferredParametric { image_description } => {
                image_description
            }
            _ => return,
        };
        if !self.0.is_alive() {
            resource.post_error(feedback_v1::Error::Inert, "the surface is gone");
            return;
        }
        ready(data_init, id, Some(state.preferred()), true);
    }
}

pub struct SurfaceData(Weak<WlSurface>);

impl SurfaceData {
    fn set(&self, description: Option<Arc<Description>>) -> bool {
        let Ok(surface) = self.0.upgrade() else {
            return false;
        };
        with_states(&surface, |states| {
            states.cached_state.get::<SurfaceColours>().pending().0 = description;
        });
        true
    }
}

impl Dispatch2<WpColorManagementSurfaceV1, Comp> for SurfaceData {
    fn request(
        &self,
        _state: &mut Comp,
        _client: &Client,
        resource: &WpColorManagementSurfaceV1,
        request: surface_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Comp>,
    ) {
        let alive = match request {
            surface_v1::Request::SetImageDescription {
                image_description,
                render_intent,
            } => {
                if render_intent != WEnum::Value(RenderIntent::Perceptual) {
                    resource.post_error(
                        surface_v1::Error::RenderIntent,
                        "this intent was not offered",
                    );
                    return;
                }
                let Some(known) = image_description
                    .data::<DescriptionData>()
                    .and_then(|d| d.known.clone())
                else {
                    resource.post_error(
                        surface_v1::Error::ImageDescription,
                        "the description is not ready",
                    );
                    return;
                };
                self.set(Some(known.description))
            }
            surface_v1::Request::UnsetImageDescription => self.set(None),
            _ => {
                // `destroy` takes the description along.
                if let Ok(surface) = self.0.upgrade() {
                    self.set(None);
                    with_states(&surface, |states| {
                        if let Some(taken) = states.data_map.get::<Taken>() {
                            taken.0.store(false, Ordering::Relaxed);
                        }
                    });
                }
                true
            }
        };
        if !alive {
            resource.post_error(surface_v1::Error::Inert, "the surface is gone");
        }
    }
}

/// What a client has put together so far.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Parts {
    curve: Option<Curve>,
    primaries: Option<Primaries>,
    /// Darkest, brightest and white.
    light: Option<(f64, f64, f64)>,
    mastering: bool,
    mastering_peak: Option<f64>,
    cll: Option<f64>,
    fall: bool,
}

impl Parts {
    fn finish(&self) -> Option<Description> {
        let (curve, primaries) = (self.curve?, self.primaries?);
        let (mut full, mut white, mut peak) = light(curve);
        if let Some((_, max, reference)) = self.light {
            // The numbers of PQ stand for themselves.
            if curve != Curve::Pq {
                full = max;
                peak = max;
            }
            white = reference;
        }
        if let Some(p) = self.cll.or(self.mastering_peak) {
            peak = p;
        }
        Some(Description {
            curve,
            primaries,
            full,
            white,
            // Less bright than white makes no sense to press anything into.
            peak: peak.max(white),
        })
    }
}

#[derive(Default)]
pub struct ParamsData(Mutex<Parts>);

/// Chromaticities as they come: millionths.
fn free(v: [i32; 8]) -> Primaries {
    let n = |i: usize| f64::from(v[i]) / 1e6;
    Primaries {
        r: (n(0), n(1)),
        g: (n(2), n(3)),
        b: (n(4), n(5)),
        w: (n(6), n(7)),
    }
}

impl Dispatch2<WpImageDescriptionCreatorParamsV1, Comp> for ParamsData {
    fn request(
        &self,
        _state: &mut Comp,
        _client: &Client,
        resource: &WpImageDescriptionCreatorParamsV1,
        request: params_v1::Request,
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Comp>,
    ) {
        use params_v1::{Error, Request};
        let mut parts = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let twice = match &request {
            Request::SetTfNamed { .. } | Request::SetTfPower { .. } => parts.curve.is_some(),
            Request::SetPrimariesNamed { .. } | Request::SetPrimaries { .. } => {
                parts.primaries.is_some()
            }
            Request::SetLuminances { .. } => parts.light.is_some(),
            Request::SetMasteringDisplayPrimaries { .. } => parts.mastering,
            Request::SetMasteringLuminance { .. } => parts.mastering_peak.is_some(),
            Request::SetMaxCll { .. } => parts.cll.is_some(),
            Request::SetMaxFall { .. } => parts.fall,
            _ => false,
        };
        if twice {
            resource.post_error(Error::AlreadySet, "this was set already");
            return;
        }
        match request {
            Request::Create { image_description } => match parts.finish() {
                Some(d) => {
                    let known = Some(Known::new(d));
                    ready(data_init, image_description, known, false);
                }
                None => {
                    resource.post_error(Error::IncompleteSet, "a curve and primaries are needed")
                }
            },
            Request::SetTfNamed { tf } => {
                let found = CURVES
                    .iter()
                    .find(|(name, _)| WEnum::Value(*name) == tf)
                    .map(|(_, c)| *c);
                if found.is_none() {
                    resource.post_error(Error::InvalidTf, "this curve was not offered");
                }
                parts.curve = found;
            }
            Request::SetTfPower { eexp } => {
                if !(10_000..=100_000).contains(&eexp) {
                    resource.post_error(Error::InvalidTf, "the exponent is out of range");
                    return;
                }
                parts.curve = Some(Curve::Gamma(f64::from(eexp) / 10_000.0));
            }
            Request::SetPrimariesNamed { primaries } => {
                let found = NAMED
                    .iter()
                    .find(|(name, _)| WEnum::Value(*name) == primaries)
                    .map(|(_, p)| *p);
                if found.is_none() {
                    resource.post_error(
                        Error::InvalidPrimariesNamed,
                        "these primaries were not offered",
                    );
                }
                parts.primaries = found;
            }
            Request::SetPrimaries {
                r_x,
                r_y,
                g_x,
                g_y,
                b_x,
                b_y,
                w_x,
                w_y,
            } => {
                let p = free([r_x, r_y, g_x, g_y, b_x, b_y, w_x, w_y]);
                // Impossible ones make a description that fails, which the
                // plain primaries stand in for.
                parts.primaries = Some(if p.sane() { p } else { Primaries::SRGB });
            }
            Request::SetLuminances {
                min_lum,
                max_lum,
                reference_lum,
            } => {
                let (min, max, reference) = (
                    f64::from(min_lum) / 10_000.0,
                    f64::from(max_lum),
                    f64::from(reference_lum),
                );
                if max <= min || reference <= min {
                    resource.post_error(Error::InvalidLuminance, "the light goes backwards");
                    return;
                }
                parts.light = Some((min, max, reference));
            }
            Request::SetMasteringDisplayPrimaries { .. } => parts.mastering = true,
            Request::SetMasteringLuminance { min_lum, max_lum } => {
                if f64::from(max_lum) <= f64::from(min_lum) / 10_000.0 {
                    resource.post_error(Error::InvalidLuminance, "the light goes backwards");
                    return;
                }
                parts.mastering_peak = Some(f64::from(max_lum));
            }
            Request::SetMaxCll { max_cll } => {
                parts.cll = (max_cll > 0).then(|| f64::from(max_cll));
            }
            Request::SetMaxFall { .. } => parts.fall = true,
            _ => {}
        }
    }
}

pub struct DescriptionData {
    /// `None` when making it failed.
    known: Option<Known>,
    /// Descriptions of screens can be asked what they are.
    tells: bool,
}

impl Dispatch2<WpImageDescriptionV1, Comp> for DescriptionData {
    fn request(
        &self,
        state: &mut Comp,
        _client: &Client,
        resource: &WpImageDescriptionV1,
        request: description_v1::Request,
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Comp>,
    ) {
        let description_v1::Request::GetInformation { information } = request else {
            return;
        };
        let Some(known) = &self.known else {
            resource.post_error(description_v1::Error::NotReady, "the description failed");
            return;
        };
        if !self.tells {
            resource.post_error(
                description_v1::Error::NoInformation,
                "the client made this description itself",
            );
            return;
        }
        let info = data_init.init(information, InfoData);
        let description = known.description.clone();
        // `done` ends the object, which has to exist until this request is
        // through: the library gives up the whole compositor otherwise.
        state.lh.insert_idle(move |_| {
            tell(&info, &description);
            info.done();
        });
    }
}

fn tell(info: &WpImageDescriptionInfoV1, d: &Description) {
    let p = d.primaries;
    let m = |v: f64| (v * 1e6).round() as i32;
    let [r, g, b, w] = [p.r, p.g, p.b, p.w].map(|(x, y)| (m(x), m(y)));
    info.primaries(r.0, r.1, g.0, g.1, b.0, b.1, w.0, w.1);
    if let Some((name, _)) = NAMED.iter().find(|(_, known)| *known == p) {
        info.primaries_named(*name);
    }
    if let Some((name, _)) = CURVES.iter().find(|(_, c)| *c == d.curve) {
        info.tf_named(*name);
    }
    if let Curve::Gamma(g) = d.curve {
        info.tf_power((g * 10_000.0).round() as u32);
    }
    let (full, white) = (d.full.round() as u32, d.white.round() as u32);
    info.luminances(if d.curve == Curve::Pq { 50 } else { 2000 }, full, white);
    info.target_primaries(r.0, r.1, g.0, g.1, b.0, b.1, w.0, w.1);
    info.target_luminance(0, d.peak.round() as u32);
    if d.curve == Curve::Pq {
        info.target_max_cll(d.peak.round() as u32);
    }
}

pub struct InfoData;

impl Dispatch2<WpImageDescriptionInfoV1, Comp> for InfoData {
    fn request(
        &self,
        _state: &mut Comp,
        _client: &Client,
        _resource: &WpImageDescriptionInfoV1,
        _request: info_v1::Request,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Comp>,
    ) {
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hdr_video_is_understood() {
        let parts = Parts {
            curve: Some(Curve::Pq),
            primaries: Some(Primaries::BT2020),
            mastering_peak: Some(4000.0),
            cll: Some(800.0),
            ..Parts::default()
        };
        let Some(d) = parts.finish() else {
            panic!("no description");
        };
        assert_eq!((d.full, d.white, d.peak), (10_000.0, 203.0, 800.0));
        assert_eq!(Parts::default().finish(), None);
    }

    #[test]
    fn light_of_a_linear_picture_is_what_it_says() {
        let parts = Parts {
            curve: Some(Curve::Linear),
            primaries: Some(Primaries::SRGB),
            light: Some((0.0, 400.0, 200.0)),
            ..Parts::default()
        };
        let d = parts.finish();
        assert_eq!(
            d.map(|d| (d.full, d.white, d.peak)),
            Some((400.0, 200.0, 400.0))
        );
    }

    #[test]
    fn ordinary_screens_are_srgb() {
        assert_eq!(description_of(&Target::SRGB), Description::SRGB);
        let hdr = Target {
            curve: Curve::Pq,
            primaries: Primaries::BT2020,
            matrix: None,
            white: 203.0,
            peak: 600.0,
        };
        assert_eq!(description_of(&hdr).peak, 600.0);
    }
}
