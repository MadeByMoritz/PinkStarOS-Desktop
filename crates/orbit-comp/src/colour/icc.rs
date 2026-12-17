// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Reads ICC profiles of screens: primaries and curves of the matrix kind,
//! which is what calibration programs and manufacturers make for screens,
//! and the curves for the graphics card (`vcgt`).

use super::math::{invert, Matrix};

/// More than any profile of a screen has.
const LARGEST: usize = 4 << 20;

/// What a channel of the screen does with a number, from 0 to 1.
#[derive(Debug, Clone, PartialEq)]
pub enum Response {
    /// `parametricCurveType`: kind and up to seven numbers.
    Formula(u16, [f64; 7]),
    Table(Vec<u16>),
}

impl Response {
    pub fn gamma(g: f64) -> Self {
        Response::Formula(0, [g, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0])
    }

    pub fn at(&self, x: f64) -> f64 {
        let x = x.clamp(0.0, 1.0);
        match self {
            Response::Table(t) => interpolate(t, x),
            Response::Formula(kind, [g, a, b, c, d, e, f]) => {
                let power = |add: f64| (a * x + b).max(0.0).powf(*g) + add;
                let y = match kind {
                    0 => x.powf(*g),
                    1 if a * x + b >= 0.0 => power(0.0),
                    1 => 0.0,
                    2 if a * x + b >= 0.0 => power(*c),
                    2 => *c,
                    3 if x >= *d => power(0.0),
                    3 => c * x,
                    _ if x >= *d => power(*e),
                    _ => c * x + f,
                };
                y.clamp(0.0, 1.0)
            }
        }
    }

    /// The number that makes this much light.
    pub fn inverse(&self, light: f64) -> f64 {
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..24 {
            let middle = (low + high) / 2.0;
            if self.at(middle) < light {
                low = middle;
            } else {
                high = middle;
            }
        }
        (low + high) / 2.0
    }
}

fn interpolate(table: &[u16], x: f64) -> f64 {
    let last = table.len().saturating_sub(1);
    let place = x * last as f64;
    let i = (place.floor() as usize).min(last);
    let value = |i: usize| f64::from(table.get(i.min(last)).copied().unwrap_or(0)) / 65535.0;
    let part = place - i as f64;
    value(i) * (1.0 - part) + value(i + 1) * part
}

#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub name: String,
    /// Linear RGB of the screen to XYZ under D50.
    pub to_xyz: Matrix,
    pub curves: [Response; 3],
    /// What the graphics card has to do for the profile to be true.
    pub card: Option<[Response; 3]>,
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn bytes(&self, at: usize, n: usize) -> Option<&'a [u8]> {
        self.0.get(at..at.checked_add(n)?)
    }

    fn u16(&self, at: usize) -> Option<u16> {
        self.bytes(at, 2)
            .and_then(|b| b.try_into().ok())
            .map(u16::from_be_bytes)
    }

    fn u32(&self, at: usize) -> Option<usize> {
        self.bytes(at, 4)
            .and_then(|b| b.try_into().ok())
            .map(|b| u32::from_be_bytes(b) as usize)
    }

    /// A number with 16 bits behind the point.
    fn fixed(&self, at: usize) -> Option<f64> {
        self.bytes(at, 4)
            .and_then(|b| b.try_into().ok())
            .map(|b| f64::from(i32::from_be_bytes(b)) / 65536.0)
    }

    fn tag(&self, name: &[u8; 4]) -> Option<Reader<'a>> {
        let count = self.u32(128)?.min(200);
        (0..count)
            .map(|i| 132 + i * 12)
            .find(|at| self.bytes(*at, 4) == Some(name))
            .and_then(|at| self.bytes(self.u32(at + 4)?, self.u32(at + 8)?))
            .map(Reader)
    }

    fn xyz(&self) -> Option<[f64; 3]> {
        (self.bytes(0, 4)? == b"XYZ ").then_some(())?;
        Some([self.fixed(8)?, self.fixed(12)?, self.fixed(16)?])
    }

    fn curve(&self) -> Option<Response> {
        match self.bytes(0, 4)? {
            b"curv" => match self.u32(8)? {
                0 => Some(Response::gamma(1.0)),
                1 => Some(Response::gamma(f64::from(self.u16(12)?) / 256.0)),
                n if n <= 65536 => (0..n)
                    .map(|i| self.u16(12 + 2 * i))
                    .collect::<Option<_>>()
                    .map(Response::Table),
                _ => None,
            },
            b"para" => {
                let kind = self.u16(8)?;
                let count = *[1, 3, 4, 5, 7].get(usize::from(kind))?;
                let mut numbers = [0.0; 7];
                for (i, n) in numbers.iter_mut().enumerate().take(count) {
                    *n = self.fixed(12 + 4 * i)?;
                }
                (numbers[0] > 0.0).then_some(Response::Formula(kind, numbers))
            }
            _ => None,
        }
    }

    fn card(&self) -> Option<[Response; 3]> {
        (self.bytes(0, 4)? == b"vcgt").then_some(())?;
        let mut out = Vec::new();
        if self.u32(8)? == 0 {
            let channels = usize::from(self.u16(12)?);
            let entries = usize::from(self.u16(14)?);
            let size = usize::from(self.u16(16)?);
            if !matches!(channels, 1 | 3) || entries < 2 || !matches!(size, 1 | 2) {
                return None;
            }
            for c in 0..3 {
                let start = 18 + c.min(channels - 1) * entries * size;
                let table = (0..entries).map(|i| {
                    if size == 1 {
                        Some(u16::from(*self.bytes(start + i, 1)?.first()?) * 257)
                    } else {
                        self.u16(start + 2 * i)
                    }
                });
                out.push(Response::Table(table.collect::<Option<_>>()?));
            }
        } else {
            for c in 0..3 {
                let at = 12 + c * 12;
                let (gamma, low, high) =
                    (self.fixed(at)?, self.fixed(at + 4)?, self.fixed(at + 8)?);
                if gamma <= 0.0 {
                    return None;
                }
                let table = (0..1024).map(|i| {
                    let v = low + (high - low) * (f64::from(i) / 1023.0).powf(gamma);
                    (v.clamp(0.0, 1.0) * 65535.0).round() as u16
                });
                out.push(Response::Table(table.collect()));
            }
        }
        out.try_into().ok()
    }

    fn name(&self) -> Option<String> {
        let text = match self.bytes(0, 4)? {
            b"desc" => {
                let n = self.u32(8)?.min(256);
                String::from_utf8_lossy(self.bytes(12, n)?).into_owned()
            }
            b"mluc" => {
                let (n, at) = (self.u32(20)?.min(512), self.u32(24)?);
                let units: Vec<u16> = self
                    .bytes(at, n)?
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| u16::from_be_bytes(*b))
                    .collect();
                String::from_utf16_lossy(&units)
            }
            _ => return None,
        };
        let text: String = text.chars().filter(|c| !c.is_control()).collect();
        Some(text.trim().to_owned())
    }
}

/// Why a file is of no use here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unusable {
    /// No ICC profile at all.
    Broken,
    /// For printers, scanners or grey.
    NotForScreens,
    /// Only tables between colours, no primaries.
    NoMatrix,
}

impl std::fmt::Display for Unusable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Unusable::Broken => "this is no ICC profile",
            Unusable::NotForScreens => "this profile is not for screens",
            Unusable::NoMatrix => "this profile has no primaries, only tables",
        })
    }
}

pub fn parse(data: &[u8]) -> Result<Profile, Unusable> {
    let r = Reader(data);
    if data.len() > LARGEST || r.bytes(36, 4) != Some(b"acsp") {
        return Err(Unusable::Broken);
    }
    let class = r.bytes(12, 4);
    if r.bytes(16, 4) != Some(b"RGB ") || !matches!(class, Some(b"mntr" | b"spac")) {
        return Err(Unusable::NotForScreens);
    }
    let column = |name| r.tag(name).and_then(|t| t.xyz());
    let (Some(red), Some(green), Some(blue)) = (column(b"rXYZ"), column(b"gXYZ"), column(b"bXYZ"))
    else {
        return Err(Unusable::NoMatrix);
    };
    let to_xyz: Matrix = std::array::from_fn(|i| [red[i], green[i], blue[i]]);
    if invert(&to_xyz).is_none() {
        return Err(Unusable::Broken);
    }
    let curve = |name| {
        r.tag(name)
            .and_then(|t| t.curve())
            .ok_or(Unusable::NoMatrix)
    };
    Ok(Profile {
        name: r.tag(b"desc").and_then(|t| t.name()).unwrap_or_default(),
        to_xyz,
        curves: [curve(b"rTRC")?, curve(b"gTRC")?, curve(b"bTRC")?],
        card: r.tag(b"vcgt").and_then(|t| t.card()),
    })
}

/// Reads a profile from a file.
pub fn load(path: &std::path::Path) -> Result<Profile, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > LARGEST as u64 {
        return Err(Unusable::Broken.to_string());
    }
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    parse(&data).map_err(|e| e.to_string())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::colour::math::Primaries;

    /// A profile with the given tags, as a file.
    pub fn file(tags: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let mut head = vec![0u8; 128];
        head[12..16].copy_from_slice(b"mntr");
        head[16..20].copy_from_slice(b"RGB ");
        head[20..24].copy_from_slice(b"XYZ ");
        head[36..40].copy_from_slice(b"acsp");
        head.extend((tags.len() as u32).to_be_bytes());
        let mut at = 132 + 12 * tags.len();
        for (name, data) in tags {
            head.extend(*name);
            head.extend((at as u32).to_be_bytes());
            head.extend((data.len() as u32).to_be_bytes());
            at += data.len();
        }
        for (_, data) in tags {
            head.extend(data);
        }
        head
    }

    fn fixed(v: f64) -> [u8; 4] {
        ((v * 65536.0).round() as i32).to_be_bytes()
    }

    pub fn screen(primaries: &Primaries, gamma: f64) -> Vec<u8> {
        let m = primaries.to_xyz_d50().unwrap_or_default();
        let column = |c: usize| {
            let mut d = b"XYZ \0\0\0\0".to_vec();
            (0..3).for_each(|r| d.extend(fixed(m[r][c])));
            d
        };
        let mut curve = b"para\0\0\0\0\0\0\0\0".to_vec();
        curve.extend(fixed(gamma));
        let mut card = b"vcgt\0\0\0\0\0\0\0\0\0\x01\0\x02\0\x02".to_vec();
        card.extend([0, 0, 0xC0, 0]);
        let mut name = b"desc\0\0\0\0\0\0\0\x05".to_vec();
        name.extend(b"Test\0");
        file(&[
            (b"desc", name),
            (b"rXYZ", column(0)),
            (b"gXYZ", column(1)),
            (b"bXYZ", column(2)),
            (b"rTRC", curve.clone()),
            (b"gTRC", curve.clone()),
            (b"bTRC", curve),
            (b"vcgt", card),
        ])
    }

    #[test]
    fn a_profile_of_a_screen() {
        let p = parse(&screen(&Primaries::ADOBE_RGB, 2.2)).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(p.name, "Test");
        assert!((p.curves[1].at(0.5) - 0.5f64.powf(2.2)).abs() < 1e-3);
        let Some([card, ..]) = p.card else {
            panic!("no curves for the card");
        };
        assert!((card.at(1.0) - 0.75).abs() < 1e-3 && (card.at(0.5) - 0.375).abs() < 1e-3);
    }

    #[test]
    fn inverses_meet_their_curve() {
        let table = Response::Table((0..=255u32).map(|i| (i * i) as u16).collect());
        for r in [
            table,
            Response::gamma(1.8),
            Response::Formula(3, [2.4, 0.9479, 0.0521, 0.0774, 0.0405, 0.0, 0.0]),
        ] {
            for i in 1..10 {
                let light = f64::from(i) / 10.5;
                assert!((r.at(r.inverse(light)) - light).abs() < 2e-3, "{r:?}");
            }
        }
    }

    #[test]
    fn other_files_are_refused() {
        assert_eq!(parse(b"nothing"), Err(Unusable::Broken));
        let mut printer = screen(&Primaries::SRGB, 2.2);
        printer[12..16].copy_from_slice(b"prtr");
        assert_eq!(parse(&printer), Err(Unusable::NotForScreens));
        assert_eq!(parse(&file(&[])), Err(Unusable::NoMatrix));
        // Cut off anywhere it must not bring the desktop down.
        let whole = screen(&Primaries::SRGB, 2.2);
        for n in 0..whole.len() {
            let _ = parse(&whole[..n]);
        }
    }
}
