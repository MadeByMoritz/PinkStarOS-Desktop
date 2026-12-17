// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Primaries, transfer curves and the matrices between them.

pub type Matrix = [[f64; 3]; 3];

pub const IDENTITY: Matrix = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// Brightest light the PQ curve can say, in candela per square metre.
pub const PQ_PEAK: f64 = 10_000.0;

pub fn mul(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|r| std::array::from_fn(|c| (0..3).map(|k| a[r][k] * b[k][c]).sum()))
}

pub fn apply(m: &Matrix, v: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|r| (0..3).map(|c| m[r][c] * v[c]).sum())
}

/// `None` for a matrix that flattens colours.
pub fn invert(m: &Matrix) -> Option<Matrix> {
    let minor = |r: usize, c: usize| {
        let (a, b) = ((r + 1) % 3, (r + 2) % 3);
        let (x, y) = ((c + 1) % 3, (c + 2) % 3);
        m[a][x] * m[b][y] - m[a][y] * m[b][x]
    };
    let det: f64 = (0..3).map(|c| m[0][c] * minor(0, c)).sum();
    if det.abs() < 1e-9 || !det.is_finite() {
        return None;
    }
    Some(std::array::from_fn(|r| {
        std::array::from_fn(|c| minor(c, r) / det)
    }))
}

/// Where red, green, blue and white of a colour space lie in the CIE 1931
/// diagram.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Primaries {
    pub r: (f64, f64),
    pub g: (f64, f64),
    pub b: (f64, f64),
    pub w: (f64, f64),
}

const D65: (f64, f64) = (0.3127, 0.3290);
const D50: (f64, f64) = (0.3457, 0.3585);
const ILLUMINANT_C: (f64, f64) = (0.310, 0.316);

impl Primaries {
    const fn new(r: (f64, f64), g: (f64, f64), b: (f64, f64), w: (f64, f64)) -> Self {
        Self { r, g, b, w }
    }

    pub const SRGB: Self = Self::new((0.64, 0.33), (0.30, 0.60), (0.15, 0.06), D65);
    pub const PAL_M: Self = Self::new((0.67, 0.33), (0.21, 0.71), (0.14, 0.08), ILLUMINANT_C);
    pub const PAL: Self = Self::new((0.64, 0.33), (0.29, 0.60), (0.15, 0.06), D65);
    pub const NTSC: Self = Self::new((0.63, 0.34), (0.31, 0.595), (0.155, 0.07), D65);
    pub const FILM: Self = Self::new((0.681, 0.319), (0.243, 0.692), (0.145, 0.049), ILLUMINANT_C);
    pub const BT2020: Self = Self::new((0.708, 0.292), (0.170, 0.797), (0.131, 0.046), D65);
    pub const DCI_P3: Self = Self::new((0.68, 0.32), (0.265, 0.69), (0.15, 0.06), (0.314, 0.351));
    pub const DISPLAY_P3: Self = Self::new((0.68, 0.32), (0.265, 0.69), (0.15, 0.06), D65);
    pub const ADOBE_RGB: Self = Self::new((0.64, 0.33), (0.21, 0.71), (0.15, 0.06), D65);

    /// From linear RGB to XYZ, white having the luminance 1.
    pub fn to_xyz(&self) -> Option<Matrix> {
        let column = |(x, y): (f64, f64)| (y > 1e-6).then(|| [x / y, 1.0, (1.0 - x - y) / y]);
        let (r, g, b) = (column(self.r)?, column(self.g)?, column(self.b)?);
        let m: Matrix = std::array::from_fn(|i| [r[i], g[i], b[i]]);
        let s = apply(&invert(&m)?, column(self.w)?);
        Some(std::array::from_fn(|i| {
            [m[i][0] * s[0], m[i][1] * s[1], m[i][2] * s[2]]
        }))
    }

    /// Whether these can be the primaries of something real.
    pub fn sane(&self) -> bool {
        [self.r, self.g, self.b, self.w]
            .iter()
            .all(|(x, y)| (0.0..=1.0).contains(x) && (1e-3..=1.0).contains(y))
            && self.to_xyz().and_then(|m| invert(&m)).is_some()
    }

    /// The same primaries seen under the white of ICC profiles.
    pub fn to_xyz_d50(&self) -> Option<Matrix> {
        Some(mul(&adapt(self.w, D50)?, &self.to_xyz()?))
    }
}

/// Turns colours seen under one white into those seen the same under
/// another (Bradford).
fn adapt(from: (f64, f64), to: (f64, f64)) -> Option<Matrix> {
    const CONE: Matrix = [
        [0.8951, 0.2664, -0.1614],
        [-0.7502, 1.7135, 0.0367],
        [0.0389, -0.0685, 1.0296],
    ];
    let white = |(x, y): (f64, f64)| apply(&CONE, [x / y, 1.0, (1.0 - x - y) / y]);
    let (a, b) = (white(from), white(to));
    let scale: Matrix =
        std::array::from_fn(|r| std::array::from_fn(|c| if r == c { b[r] / a[r] } else { 0.0 }));
    Some(mul(&invert(&CONE)?, &mul(&scale, &CONE)))
}

/// Linear RGB of one space into that of another, white staying white.
pub fn between(from: &Primaries, to: &Primaries) -> Matrix {
    let matrix = || {
        let a = mul(&adapt(from.w, to.w)?, &from.to_xyz()?);
        Some(mul(&invert(&to.to_xyz()?)?, &a))
    };
    matrix().unwrap_or(IDENTITY)
}

/// How numbers of a picture stand for light.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Curve {
    Srgb,
    Gamma(f64),
    /// One stands for the white of the desktop, more is brighter.
    Linear,
    /// Absolute light up to [`PQ_PEAK`].
    Pq,
    Hlg,
}

impl Curve {
    /// Light for a number: 1.0 is white, for [`Curve::Pq`] it is
    /// [`PQ_PEAK`].
    pub fn decode(self, v: f64) -> f64 {
        match self {
            Curve::Srgb if v <= 0.04045 => v / 12.92,
            Curve::Srgb => ((v + 0.055) / 1.055).powf(2.4),
            Curve::Gamma(g) => v.max(0.0).powf(g),
            Curve::Linear => v,
            Curve::Pq => {
                let p = v.clamp(0.0, 1.0).powf(1.0 / PQ_M2);
                ((p - PQ_C1).max(0.0) / (PQ_C2 - PQ_C3 * p)).powf(1.0 / PQ_M1)
            }
            Curve::Hlg if v <= 0.5 => v * v / 3.0,
            Curve::Hlg => (((v - HLG_C) / HLG_A).exp() + HLG_B) / 12.0,
        }
    }

    pub fn encode(self, l: f64) -> f64 {
        match self {
            Curve::Srgb if l <= 0.003_130_8 => l * 12.92,
            Curve::Srgb => 1.055 * l.powf(1.0 / 2.4) - 0.055,
            Curve::Gamma(g) => l.max(0.0).powf(1.0 / g),
            Curve::Linear => l,
            Curve::Pq => {
                let p = l.clamp(0.0, 1.0).powf(PQ_M1);
                ((PQ_C1 + PQ_C2 * p) / (1.0 + PQ_C3 * p)).powf(PQ_M2)
            }
            Curve::Hlg if l <= 1.0 / 12.0 => (3.0 * l).sqrt(),
            Curve::Hlg => HLG_A * (12.0 * l - HLG_B).ln() + HLG_C,
        }
    }
}

const PQ_M1: f64 = 2610.0 / 16384.0;
const PQ_M2: f64 = 2523.0 / 4096.0 * 128.0;
const PQ_C1: f64 = 3424.0 / 4096.0;
const PQ_C2: f64 = 2413.0 / 4096.0 * 32.0;
const PQ_C3: f64 = 2392.0 / 4096.0 * 32.0;
const HLG_A: f64 = 0.178_832_77;
const HLG_B: f64 = 0.284_668_92;
const HLG_C: f64 = 0.559_910_73;

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-3, "{a} is not {b}");
    }

    #[test]
    fn srgb_has_its_known_matrix() {
        let m = Primaries::SRGB.to_xyz().unwrap_or(IDENTITY);
        near(m[0][0], 0.4124);
        near(m[1][1], 0.7152);
        near(m[2][2], 0.9505);
        let m = Primaries::SRGB.to_xyz_d50().unwrap_or(IDENTITY);
        near(m[0][0], 0.4361);
        near(m[1][0], 0.2225);
    }

    #[test]
    fn white_stays_white() {
        for p in [Primaries::BT2020, Primaries::DCI_P3, Primaries::NTSC] {
            for v in apply(&between(&Primaries::SRGB, &p), [1.0; 3]) {
                near(v, 1.0);
            }
        }
        let red = apply(
            &between(&Primaries::SRGB, &Primaries::BT2020),
            [1.0, 0.0, 0.0],
        );
        near(red[0], 0.6274);
        near(red[1], 0.0691);
    }

    #[test]
    fn curves_go_there_and_back() {
        for c in [Curve::Srgb, Curve::Gamma(2.2), Curve::Pq, Curve::Hlg] {
            for i in 0..=20 {
                let v = f64::from(i) / 20.0;
                near(c.encode(c.decode(v)), v);
            }
        }
        // 203 candela, the white of HDR pictures, is 58 percent.
        near(Curve::Pq.encode(203.0 / PQ_PEAK), 0.5807);
    }

    #[test]
    fn nonsense_is_no_colour_space() {
        let mut p = Primaries::SRGB;
        assert!(p.sane());
        p.g = p.r;
        assert!(!p.sane());
        p.g = (0.3, 0.0);
        assert!(!p.sane());
    }
}
