// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! What each screen gets: its target colours while drawing, and the table
//! in the graphics card that does the rest (curves of the profile, evening
//! light, inverted colours).

use orbit_settings::access::ColourFilter;
use smithay::output::Output;
use tracing::{info, warn};

use super::display::{Colours, Hdr};
use super::draw::{Target, WHITE};
use super::icc::{self, Response};
use super::math::{invert, mul, Curve, Primaries, PQ_PEAK};
use super::protocol::description_of;
use crate::backend::Backend;
use crate::state::Comp;

/// Value of `profile` for what the screen says about itself.
pub const FROM_SCREEN: &str = "edid";
/// Curve of the pictures sent to screens with a profile; their own curve
/// follows in the graphics card.
const MIDDLE: f64 = 2.2;
/// Brightness of screens that show HDR but do not say how bright.
const USUAL_PEAK: f64 = 600.0;

/// What the user wants of the colours of a screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wish {
    pub hdr: bool,
    /// Brightness of white in HDR, in candela per square metre.
    pub white: u32,
    /// [`FROM_SCREEN`] or the path of an ICC profile.
    pub profile: Option<String>,
}

impl Default for Wish {
    fn default() -> Self {
        Self {
            hdr: false,
            white: WHITE as u32,
            profile: None,
        }
    }
}

/// Whites on offer for HDR.
pub const WHITES: std::ops::RangeInclusive<u32> = 80..=500;

#[derive(Debug, Clone)]
pub struct Screen {
    pub target: Target,
    /// Curves the screen really has, when a profile tells.
    response: Option<[Response; 3]>,
    card: Option<[Response; 3]>,
}

impl Default for Screen {
    fn default() -> Self {
        Self {
            target: Target::SRGB,
            response: None,
            card: None,
        }
    }
}

impl Screen {
    /// `known` is what the screen says about itself. Also tells what went
    /// wrong with a profile.
    pub fn new(wish: &Wish, known: &Colours) -> (Self, Option<String>) {
        if let Some(hdr) = known.hdr.filter(|_| wish.hdr) {
            return (Self::bright(wish, &hdr), None);
        }
        let usual = Self::default();
        match wish.profile.as_deref() {
            None => (usual, None),
            Some(FROM_SCREEN) => match known.primaries {
                Some(p) => {
                    let gamma = known.gamma.unwrap_or(MIDDLE);
                    let screen = Self {
                        target: Target {
                            curve: Curve::Gamma(MIDDLE),
                            primaries: p,
                            ..Target::SRGB
                        },
                        response: Some([0; 3].map(|_| Response::gamma(gamma))),
                        card: None,
                    };
                    (screen, None)
                }
                None => (
                    usual,
                    Some("the screen says nothing about its colours".into()),
                ),
            },
            Some(path) => match icc::load(std::path::Path::new(path)) {
                Ok(p) => {
                    let matrix = invert(&p.to_xyz)
                        .zip(Primaries::SRGB.to_xyz_d50())
                        .map(|(to, from)| mul(&to, &from));
                    let screen = Self {
                        target: Target {
                            curve: Curve::Gamma(MIDDLE),
                            matrix,
                            ..Target::SRGB
                        },
                        response: Some(p.curves),
                        card: p.card,
                    };
                    (screen, None)
                }
                Err(e) => (usual, Some(format!("{path}: {e}"))),
            },
        }
    }

    fn bright(wish: &Wish, hdr: &Hdr) -> Self {
        let white = f64::from(wish.white.clamp(*WHITES.start(), *WHITES.end()));
        let peak = if hdr.peak > 0.0 { hdr.peak } else { USUAL_PEAK };
        Self {
            target: Target {
                curve: Curve::Pq,
                primaries: Primaries::BT2020,
                matrix: None,
                white,
                peak: peak.max(white),
            },
            response: None,
            card: None,
        }
    }

    pub fn hdr(&self) -> bool {
        self.target.curve == Curve::Pq
    }

    /// The table for the graphics card: one column each for red, green and
    /// blue, whose light is dimmed by `light`.
    pub fn tables(&self, light: [f64; 3], filter: ColourFilter, size: usize) -> [Vec<u16>; 3] {
        let last = size.saturating_sub(1).max(1) as f64;
        std::array::from_fn(|c| {
            (0..size)
                .map(|i| {
                    let v = self.code(c, i as f64 / last, light[c], filter);
                    (v.clamp(0.0, 1.0) * f64::from(u16::MAX)).round() as u16
                })
                .collect()
        })
    }

    fn code(&self, channel: usize, v: f64, light: f64, filter: ColourFilter) -> f64 {
        if self.hdr() {
            // The evening dims light here, not numbers.
            let l = Curve::Pq.decode(v) * light.powf(MIDDLE);
            return Curve::Pq.encode(l);
        }
        let v = if filter == ColourFilter::Inverted {
            1.0 - v
        } else {
            v
        };
        let v = match &self.response {
            Some(curves) => curves[channel].inverse(v.powf(MIDDLE)),
            None => v,
        };
        let v = v * light;
        match &self.card {
            Some(curves) => curves[channel].at(v),
            None => v,
        }
    }

    /// `HDR_OUTPUT_METADATA` for the connector; `None` without HDR.
    pub fn metadata(&self) -> Option<[u8; 32]> {
        if !self.hdr() {
            return None;
        }
        let t = &self.target;
        let mut out = [0u8; 32];
        let mut at = 0;
        let mut put = |bytes: &[u8]| {
            out[at..at + bytes.len()].copy_from_slice(bytes);
            at += bytes.len();
        };
        // Static metadata, type 1: the PQ curve.
        put(&0u32.to_ne_bytes());
        put(&[2, 0]);
        let p = t.primaries;
        for (x, y) in [p.r, p.g, p.b, p.w] {
            for v in [x, y] {
                put(&((v * 50_000.0).round() as u16).to_ne_bytes());
            }
        }
        let peak = t.peak.min(PQ_PEAK).round() as u16;
        for v in [peak, 1, peak, 0] {
            put(&v.to_ne_bytes());
        }
        Some(out)
    }
}

/// Colours a screen says it has, kept with its output.
pub fn known(output: &Output) -> Colours {
    output
        .user_data()
        .get::<Colours>()
        .copied()
        .unwrap_or_default()
}

impl Comp {
    /// The target of drawing on a screen. A mirror has its own.
    pub fn target(&self, output: &str) -> Target {
        self.colours_of
            .get(output)
            .map_or(Target::SRGB, |s| s.target.clone())
    }

    /// Takes up the wishes for the colours of all screens.
    pub fn refresh_colours(&mut self) {
        let mut screens = std::collections::HashMap::new();
        for head in &self.heads {
            let name = head.output.name();
            let (screen, problem) = Screen::new(&head.colours, &known(&head.output));
            if let Some(problem) = problem {
                warn!(output = %name, "no colour profile: {problem}");
            }
            let old = self.colours_of.get(&name).map(|s| s.target.clone());
            if old.unwrap_or(Target::SRGB) != screen.target {
                info!(output = %name, hdr = screen.hdr(), profile = ?head.colours.profile, "colours of the screen");
            }
            screens.insert(name, screen);
        }
        self.colours_of = screens;
        if let Backend::Udev(data) = &mut self.backend {
            let failed = data.prepare_colours(&self.colours_of);
            for name in failed {
                // The picture has to fit what the screen expects.
                self.colours_of.insert(name, Screen::default());
            }
        }
        self.apply_night();
        let told = self
            .colours_of
            .iter()
            .map(|(name, s)| (name.clone(), description_of(&s.target)))
            .collect();
        self.tell_colours(told);
        crate::backend::queue_redraw_all(self);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [f64; 3] = [1.0; 3];

    fn bright_screen() -> Colours {
        Colours {
            primaries: Some(Primaries::DISPLAY_P3),
            gamma: Some(2.2),
            hdr: Some(Hdr {
                peak: 1000.0,
                average: 400.0,
                darkest: 0.0,
            }),
        }
    }

    #[test]
    fn without_wishes_nothing_changes() {
        let (s, problem) = Screen::new(&Wish::default(), &bright_screen());
        assert!(s.target.plain() && problem.is_none());
        let [r, _, _] = s.tables(ALL, ColourFilter::None, 256);
        assert_eq!((r[0], r[51], r[255]), (0, 51 * 257, u16::MAX));
        let [r, _, _] = s.tables(ALL, ColourFilter::Inverted, 256);
        assert_eq!((r[0], r[255]), (u16::MAX, 0));
    }

    #[test]
    fn hdr_only_where_the_screen_can() {
        let wish = Wish {
            hdr: true,
            white: 250,
            profile: None,
        };
        let (s, _) = Screen::new(&wish, &Colours::default());
        assert!(!s.hdr() && s.metadata().is_none());
        let (s, _) = Screen::new(&wish, &bright_screen());
        assert_eq!((s.target.white, s.target.peak), (250.0, 1000.0));
        let Some(m) = s.metadata() else {
            panic!("no metadata");
        };
        assert_eq!(m[4], 2);
        assert_eq!(u16::from_ne_bytes([m[6], m[7]]), 35_400);
        assert_eq!(u16::from_ne_bytes([m[22], m[23]]), 1000);
        // The evening takes light away, blue most of all.
        let [r, _, b] = s.tables([1.0, 0.8, 0.5], ColourFilter::None, 1024);
        assert!((i32::from(r[500]) - 500 * 65535 / 1023).abs() < 3);
        assert!(b[500] < r[500]);
    }

    #[test]
    fn the_profile_of_the_screen_itself() {
        let wish = Wish {
            profile: Some(FROM_SCREEN.into()),
            ..Wish::default()
        };
        let (s, problem) = Screen::new(&wish, &bright_screen());
        assert_eq!(problem, None);
        assert_eq!(s.target.primaries, Primaries::DISPLAY_P3);
        // Gamma 2.2 in and out: the table stays straight.
        let [r, _, _] = s.tables(ALL, ColourFilter::None, 256);
        assert!((i32::from(r[128]) - 128 * 257).abs() < 10);
        let (s, problem) = Screen::new(&wish, &Colours::default());
        assert!(s.target.plain() && problem.is_some());
    }

    #[test]
    fn a_profile_from_a_file() {
        let path = std::env::temp_dir().join(format!("orbit-{}.icc", std::process::id()));
        let data = icc::tests::screen(&Primaries::ADOBE_RGB, 1.8);
        std::fs::write(&path, data).unwrap_or_else(|e| panic!("{e}"));
        let mut wish = Wish {
            profile: Some(path.to_string_lossy().into_owned()),
            ..Wish::default()
        };
        let (s, problem) = Screen::new(&wish, &Colours::default());
        assert_eq!(problem, None);
        let m = s.target.matrix.unwrap_or_default();
        // Green of sRGB is a mix on a screen with a wider green.
        assert!(m[0][1] > 0.2 && m[1][1] < 1.0, "{m:?}");
        let white = super::super::math::apply(&m, [1.0; 3]);
        assert!(white.iter().all(|v| (v - 1.0).abs() < 0.01), "{white:?}");
        let [r, _, _] = s.tables(ALL, ColourFilter::None, 256);
        // Curve 1.8 of the screen, then three quarters by the card table.
        let half = (0.5f64.powf(2.2)).powf(1.0 / 1.8) * 0.75;
        let found = f64::from(s.tables(ALL, ColourFilter::None, 3)[0][1]) / 65535.0;
        assert!((found - half).abs() < 0.002, "{found} {half}");
        assert!(r.windows(2).all(|w| w[0] <= w[1]));
        let _ = std::fs::remove_file(&path);
        wish.profile = Some("/nowhere.icc".into());
        assert!(Screen::new(&wish, &Colours::default()).1.is_some());
    }
}
