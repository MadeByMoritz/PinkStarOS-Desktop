// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Draws the pieces of a picture in the colours of a screen: a shader
//! turns the numbers of a window into light, moves the light into the
//! primaries of the screen, presses what is too bright into what the screen
//! can show, and writes the numbers the screen wants.

use std::collections::HashMap;
use std::sync::Arc;

use smithay::backend::renderer::element::solid::SolidColorRenderElement;
use smithay::backend::renderer::element::{Element, Id, Kind, RenderElement, UnderlyingStorage};
use smithay::backend::renderer::gles::{
    GlesError, GlesFrame, GlesRenderer, GlesTexProgram, Uniform, UniformName, UniformType,
    UniformValue,
};
use smithay::backend::renderer::pixman::PixmanRenderer;
use smithay::backend::renderer::utils::{CommitCounter, DamageSet, OpaqueRegions};
use smithay::backend::renderer::{Color32F, ImportAll, ImportMem, Renderer};
use smithay::utils::user_data::UserDataMap;
use smithay::utils::{Buffer as BufferCoords, Physical, Point, Rectangle, Scale, Transform};
use tracing::warn;

use super::math::{between, Curve, Matrix, Primaries, IDENTITY, PQ_PEAK};
use crate::render::OutputElement;

/// White of the desktop on a screen without HDR. Only ratios matter there.
pub const WHITE: f64 = 203.0;

/// How the numbers of a window are meant.
#[derive(Debug, Clone, PartialEq)]
pub struct Description {
    pub curve: Curve,
    pub primaries: Primaries,
    /// Light of the number one, of white, and of the brightest spot, in
    /// candela per square metre.
    pub full: f64,
    pub white: f64,
    pub peak: f64,
}

impl Description {
    pub const SRGB: Self = Self {
        curve: Curve::Gamma(2.2),
        primaries: Primaries::SRGB,
        full: 80.0,
        white: 80.0,
        peak: 80.0,
    };

    /// The same as a picture without any description.
    pub fn plain(&self) -> bool {
        self.primaries == Primaries::SRGB
            && matches!(self.curve, Curve::Srgb | Curve::Gamma(_))
            && self.curve.decode(0.5) < 0.23
            && self.peak <= self.white * 1.01
    }
}

/// What a screen wants.
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub curve: Curve,
    pub primaries: Primaries,
    /// From linear sRGB to the screen, when its primaries come from a
    /// profile.
    pub matrix: Option<Matrix>,
    /// Light of the white of the desktop and the brightest light.
    pub white: f64,
    pub peak: f64,
}

impl Target {
    /// An ordinary screen; also what pictures of the screen are saved in.
    pub const SRGB: Self = Self {
        curve: Curve::Gamma(2.2),
        primaries: Primaries::SRGB,
        matrix: None,
        white: WHITE,
        peak: WHITE,
    };

    /// Ordinary windows need no conversion.
    pub fn plain(&self) -> bool {
        *self == Self::SRGB
    }

    /// The colour of a surface the desktop paints itself.
    fn solid(&self, c: Color32F) -> Color32F {
        let alpha = f64::from(c.a());
        if self.plain() || alpha <= 0.0 {
            return c;
        }
        let light =
            [c.r(), c.g(), c.b()].map(|v| Description::SRGB.curve.decode(f64::from(v) / alpha));
        let matrix = self.matrix_from(&Primaries::SRGB);
        let [r, g, b] = super::math::apply(&matrix, light).map(|l| {
            let code = self.curve.encode(l.max(0.0) * self.white / self.full());
            (code.clamp(0.0, 1.0) * alpha) as f32
        });
        Color32F::new(r, g, b, c.a())
    }

    fn full(&self) -> f64 {
        match self.curve {
            Curve::Pq => PQ_PEAK,
            _ => self.white,
        }
    }

    fn matrix_from(&self, from: &Primaries) -> Matrix {
        match &self.matrix {
            Some(m) => super::math::mul(m, &between(from, &Primaries::SRGB)),
            None if *from == self.primaries => IDENTITY,
            None => between(from, &self.primaries),
        }
    }
}

const SHADER: &str = "#version 100

//_DEFINES_

#if defined(EXTERNAL)
#extension GL_OES_EGL_image_external : require
#endif

precision highp float;
#if defined(EXTERNAL)
uniform samplerExternalOES tex;
#else
uniform sampler2D tex;
#endif

uniform float alpha;
varying vec2 v_coords;

#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

uniform float curve_in;
uniform float gamma_in;
uniform float unit;
uniform mat3 colours;
uniform float peak_in;
uniform float peak_out;
uniform float curve_out;
uniform float gamma_out;
uniform float full_out;

const float M1 = 0.1593017578125;
const float M2 = 78.84375;
const float C1 = 0.8359375;
const float C2 = 18.8515625;
const float C3 = 18.6875;

vec3 srgb_light(vec3 v) {
    vec3 low = v / 12.92;
    vec3 high = pow((max(v, 0.0) + 0.055) / 1.055, vec3(2.4));
    return mix(high, low, vec3(lessThanEqual(v, vec3(0.04045))));
}

vec3 srgb_code(vec3 l) {
    vec3 low = l * 12.92;
    vec3 high = 1.055 * pow(max(l, 0.0), vec3(1.0 / 2.4)) - 0.055;
    return mix(high, low, vec3(lessThanEqual(l, vec3(0.0031308))));
}

vec3 pq_light(vec3 v) {
    vec3 p = pow(clamp(v, 0.0, 1.0), vec3(1.0 / M2));
    return pow(max(p - C1, 0.0) / (C2 - C3 * p), vec3(1.0 / M1));
}

vec3 pq_code(vec3 l) {
    vec3 p = pow(clamp(l, 0.0, 1.0), vec3(M1));
    return pow((C1 + C2 * p) / (1.0 + C3 * p), vec3(M2));
}

vec3 hlg_light(vec3 v) {
    vec3 low = v * v / 3.0;
    vec3 high = (exp((v - 0.55991073) / 0.17883277) + 0.28466892) / 12.0;
    vec3 l = mix(high, low, vec3(lessThanEqual(v, vec3(0.5))));
    float y = max(dot(l, vec3(0.2627, 0.6780, 0.0593)), 1e-6);
    return l * pow(y, 0.2);
}

void main() {
    vec4 color = texture2D(tex, v_coords);
#if defined(NO_ALPHA)
    color.a = 1.0;
#endif
    vec3 c = color.a > 0.0 ? color.rgb / color.a : vec3(0.0);

    vec3 light;
    if (curve_in < 0.5) light = srgb_light(c);
    else if (curve_in < 1.5) light = pow(max(c, 0.0), vec3(gamma_in));
    else if (curve_in < 2.5) light = c;
    else if (curve_in < 3.5) light = pq_light(c);
    else light = hlg_light(c);
    light = max(colours * light * unit, 0.0);

    if (peak_in > peak_out) {
        float top = max(max(light.r, light.g), light.b);
        float knee = 0.6 * peak_out;
        if (top > knee) {
            float room = peak_out - knee;
            float over = top - knee;
            float fit = (peak_in - knee + room) / (peak_in - knee);
            float wanted = min(knee + room * over / (over + room) * fit, peak_out);
            light *= wanted / top;
        }
    }

    vec3 l = light / full_out;
    vec3 code;
    if (curve_out < 0.5) code = srgb_code(min(l, 1.0));
    else if (curve_out < 1.5) code = pow(min(l, 1.0), vec3(1.0 / gamma_out));
    else code = pq_code(l);

    vec4 result = vec4(code * color.a, color.a) * alpha;
#if defined(DEBUG_FLAGS)
    if (tint == 1.0)
        result = vec4(0.0, 0.2, 0.0, 0.2) + result * 0.8;
#endif
    gl_FragColor = result;
}
";

const UNIFORMS: [(&str, UniformType); 9] = [
    ("curve_in", UniformType::_1f),
    ("gamma_in", UniformType::_1f),
    ("unit", UniformType::_1f),
    ("colours", UniformType::Matrix3x3),
    ("peak_in", UniformType::_1f),
    ("peak_out", UniformType::_1f),
    ("curve_out", UniformType::_1f),
    ("gamma_out", UniformType::_1f),
    ("full_out", UniformType::_1f),
];

fn kind(curve: Curve) -> (f32, f32) {
    match curve {
        Curve::Srgb => (0.0, 1.0),
        Curve::Gamma(g) => (1.0, g as f32),
        Curve::Linear => (2.0, 1.0),
        Curve::Pq => (3.0, 1.0),
        Curve::Hlg => (4.0, 1.0),
    }
}

fn uniforms(from: &Description, to: &Target) -> Vec<Uniform<'static>> {
    let m = to.matrix_from(&from.primaries);
    // OpenGL wants the columns one after the other.
    let columns: [f32; 9] = std::array::from_fn(|i| m[i % 3][i / 3] as f32);
    let (curve_in, gamma_in) = kind(from.curve);
    let (curve_out, gamma_out) = match to.curve {
        Curve::Pq => (2.0, 1.0),
        other => kind(other),
    };
    // White of the window becomes white of the desktop.
    let exposure = to.white / from.white;
    let one = |name: &'static str, v: f64| Uniform::new(name, v as f32);
    vec![
        Uniform::new("curve_in", curve_in),
        Uniform::new("gamma_in", gamma_in),
        one("unit", from.full * exposure),
        Uniform::new(
            "colours",
            UniformValue::Matrix3x3 {
                matrices: vec![columns],
                transpose: false,
            },
        ),
        one("peak_in", from.peak * exposure),
        one("peak_out", to.peak),
        Uniform::new("curve_out", curve_out),
        Uniform::new("gamma_out", gamma_out),
        one("full_out", to.full()),
    ]
}

/// The shader and the values for one piece.
#[derive(Debug, Clone)]
pub struct Conversion(GlesTexProgram, Vec<Uniform<'static>>);

/// Windows that describe their colours, by the id of their pieces.
pub type Described = HashMap<Id, Arc<Description>>;

/// A renderer that may be able to convert colours.
pub trait Paint: Renderer {
    /// What turns `from` into `to`; `None` draws it as it is.
    fn conversion(&mut self, from: &Description, to: &Target) -> Option<Conversion>;

    fn draw_converted<E: RenderElement<Self>>(
        element: &E,
        conversion: &Conversion,
        frame: &mut Self::Frame<'_, '_>,
        place: Place<'_>,
    ) -> Result<(), Self::Error>
    where
        Self: Sized;
}

/// The arguments of [`RenderElement::draw`].
pub struct Place<'a> {
    src: Rectangle<f64, BufferCoords>,
    dst: Rectangle<i32, Physical>,
    damage: &'a [Rectangle<i32, Physical>],
    opaque: &'a [Rectangle<i32, Physical>],
    cache: Option<&'a UserDataMap>,
}

/// The compiled shader, kept with the context; `None` after a failure, so
/// that it is told once.
struct Compiled(Option<GlesTexProgram>);

impl Paint for GlesRenderer {
    fn conversion(&mut self, from: &Description, to: &Target) -> Option<Conversion> {
        if self.egl_context().user_data().get::<Compiled>().is_none() {
            let names = UNIFORMS.map(|(name, kind)| UniformName::new(name, kind));
            let program = match self.compile_custom_texture_shader(SHADER, &names) {
                Ok(p) => Some(p),
                Err(e) => {
                    warn!("colours are shown as they are: {e}");
                    None
                }
            };
            self.egl_context()
                .user_data()
                .insert_if_missing(|| Compiled(program));
        }
        let program = self
            .egl_context()
            .user_data()
            .get::<Compiled>()
            .and_then(|c| c.0.clone())?;
        Some(Conversion(program, uniforms(from, to)))
    }

    fn draw_converted<E: RenderElement<Self>>(
        element: &E,
        conversion: &Conversion,
        frame: &mut GlesFrame<'_, '_>,
        p: Place<'_>,
    ) -> Result<(), GlesError> {
        frame.override_default_tex_program(conversion.0.clone(), conversion.1.clone());
        let result = element.draw(frame, p.src, p.dst, p.damage, p.opaque, p.cache);
        frame.clear_tex_program_override();
        result
    }
}

/// Without a graphics card colours stay as they are.
impl Paint for PixmanRenderer {
    fn conversion(&mut self, _from: &Description, _to: &Target) -> Option<Conversion> {
        None
    }

    fn draw_converted<E: RenderElement<Self>>(
        element: &E,
        _conversion: &Conversion,
        frame: &mut Self::Frame<'_, '_>,
        p: Place<'_>,
    ) -> Result<(), Self::Error> {
        element.draw(frame, p.src, p.dst, p.damage, p.opaque, p.cache)
    }
}

/// A piece of a picture with the way its colours go.
#[derive(Debug)]
pub struct Coloured<E> {
    inner: E,
    conversion: Option<Conversion>,
}

/// Gives every piece its conversion for `target`.
pub fn coloured<R: Paint, E: Element>(
    renderer: &mut R,
    elements: Vec<E>,
    described: &Described,
    target: &Target,
) -> Vec<Coloured<E>> {
    let usual = if target.plain() {
        None
    } else {
        renderer.conversion(&Description::SRGB, target)
    };
    elements
        .into_iter()
        .map(|inner| {
            let conversion = match described.get(inner.id()) {
                Some(d) if !(d.plain() && target.plain()) => renderer.conversion(d, target),
                _ => usual.clone(),
            };
            Coloured { inner, conversion }
        })
        .collect()
}

/// Colours of plain areas, which no shader touches, for `target`.
pub fn solids<R>(elements: &mut [OutputElement<R>], target: &Target)
where
    R: Renderer + ImportAll + ImportMem,
{
    if target.plain() {
        return;
    }
    for element in elements {
        if let OutputElement::Solid(s) = element {
            let geometry = s.geometry(Scale::from(1.0));
            let color = target.solid(s.color());
            let (id, commit) = (s.id().clone(), s.current_commit());
            *s = SolidColorRenderElement::new(id, geometry, commit, color, s.kind());
        }
    }
}

impl<E: Element> Element for Coloured<E> {
    fn id(&self) -> &Id {
        self.inner.id()
    }

    fn current_commit(&self) -> CommitCounter {
        self.inner.current_commit()
    }

    fn location(&self, scale: Scale<f64>) -> Point<i32, Physical> {
        self.inner.location(scale)
    }

    fn src(&self) -> Rectangle<f64, BufferCoords> {
        self.inner.src()
    }

    fn transform(&self) -> Transform {
        self.inner.transform()
    }

    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.inner.geometry(scale)
    }

    fn damage_since(
        &self,
        scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        self.inner.damage_since(scale, commit)
    }

    fn opaque_regions(&self, scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        self.inner.opaque_regions(scale)
    }

    fn alpha(&self) -> f32 {
        self.inner.alpha()
    }

    fn kind(&self) -> Kind {
        self.inner.kind()
    }
}

impl<R: Paint, E: RenderElement<R>> RenderElement<R> for Coloured<E> {
    fn draw(
        &self,
        frame: &mut R::Frame<'_, '_>,
        src: Rectangle<f64, BufferCoords>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque: &[Rectangle<i32, Physical>],
        cache: Option<&UserDataMap>,
    ) -> Result<(), R::Error> {
        match &self.conversion {
            None => self.inner.draw(frame, src, dst, damage, opaque, cache),
            Some(c) => R::draw_converted(
                &self.inner,
                c,
                frame,
                Place {
                    src,
                    dst,
                    damage,
                    opaque,
                    cache,
                },
            ),
        }
    }

    /// What has to be converted cannot go to the screen directly.
    fn underlying_storage(&self, renderer: &mut R) -> Option<UnderlyingStorage<'_>> {
        match self.conversion {
            None => self.inner.underlying_storage(renderer),
            Some(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_windows_need_nothing() {
        assert!(Description::SRGB.plain() && Target::SRGB.plain());
        let wide = Description {
            primaries: Primaries::DISPLAY_P3,
            ..Description::SRGB
        };
        assert!(!wide.plain());
        let bright = Description {
            peak: 1000.0,
            ..Description::SRGB
        };
        assert!(!bright.plain());
    }

    #[test]
    fn plain_areas_have_the_white_of_the_desktop() {
        let hdr = Target {
            curve: Curve::Pq,
            primaries: Primaries::BT2020,
            matrix: None,
            white: 203.0,
            peak: 1000.0,
        };
        let white = hdr.solid(Color32F::new(1.0, 1.0, 1.0, 1.0));
        assert!((white.r() - 0.5807).abs() < 0.001, "{white:?}");
        let half = hdr.solid(Color32F::new(0.5, 0.5, 0.5, 0.5));
        assert!((half.r() - white.r() / 2.0).abs() < 0.001);
        let clear = Color32F::new(0.0, 0.0, 0.0, 0.0);
        assert_eq!(hdr.solid(clear), clear);
    }
}
