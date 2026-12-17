// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! What a screen says about its colours in its EDID: primaries, gamma, and
//! whether and how bright it shows high dynamic range.

use super::math::Primaries;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hdr {
    /// Brightest light of a small spot and of the whole screen, in candela
    /// per square metre; 0 if the screen does not say.
    pub peak: f64,
    pub average: f64,
    pub darkest: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Colours {
    pub primaries: Option<Primaries>,
    pub gamma: Option<f64>,
    /// The screen takes the PQ curve and BT.2020.
    pub hdr: Option<Hdr>,
}

const CTA: u8 = 0x02;
const DISPLAY_ID: u8 = 0x70;

pub fn parse(edid: &[u8]) -> Colours {
    let mut colours = Colours::default();
    if edid.len() < 128 {
        return colours;
    }
    colours.primaries = primaries(edid).filter(Primaries::sane);
    colours.gamma = match edid[23] {
        0xFF => None,
        v => Some((f64::from(v) + 100.0) / 100.0),
    };
    let mut found = Found::default();
    for block in edid[128..].as_chunks::<128>().0 {
        match block[0] {
            CTA => {
                let end = usize::from(block[2]).clamp(4, 127);
                found.blocks(&block[4..end]);
            }
            // Panels of laptops wrap the same blocks into a DisplayID.
            DISPLAY_ID => {
                let mut rest = &block[5..127];
                while let [tag, _, length, data @ ..] = rest {
                    let n = usize::from(*length).min(data.len());
                    if *tag == 0x81 {
                        found.blocks(&data[..n]);
                    }
                    if *tag == 0 && n == 0 {
                        break;
                    }
                    rest = &data[n..];
                }
            }
            _ => {}
        }
    }
    colours.hdr = found.hdr.filter(|_| found.wide);
    colours
}

/// Ten bits for each number, the lower two apart from the others.
fn primaries(edid: &[u8]) -> Option<Primaries> {
    let low = [edid[25], edid[26]];
    let high = &edid[27..35];
    let number = |i: usize| {
        let bits = (low[i / 4] >> (6 - 2 * (i % 4))) & 3;
        f64::from(u16::from(high[i]) << 2 | u16::from(bits)) / 1024.0
    };
    let p = Primaries {
        r: (number(0), number(1)),
        g: (number(2), number(3)),
        b: (number(4), number(5)),
        w: (number(6), number(7)),
    };
    (p.w.1 > 0.0).then_some(p)
}

#[derive(Default)]
struct Found {
    hdr: Option<Hdr>,
    wide: bool,
}

impl Found {
    /// The data blocks of CTA-861.
    fn blocks(&mut self, mut rest: &[u8]) {
        while let [head, data @ ..] = rest {
            let n = usize::from(head & 0x1F).min(data.len());
            let block = &data[..n];
            rest = &data[n..];
            if head >> 5 != 7 {
                continue;
            }
            match block {
                // Colorimetry: BT.2020 as RGB or YCC.
                [0x05, flags, ..] => self.wide = flags & 0b1110_0000 != 0,
                [0x06, curves, _, light @ ..] if curves & 0b100 != 0 => {
                    let code = |i: usize| light.get(i).copied().filter(|v| *v > 0);
                    let bright = |v: u8| 50.0 * 2f64.powf(f64::from(v) / 32.0);
                    let peak = code(0).map_or(0.0, bright);
                    self.hdr = Some(Hdr {
                        peak,
                        average: code(1).map_or(0.0, bright),
                        darkest: code(2)
                            .map_or(0.0, |v| peak * (f64::from(v) / 255.0).powi(2) / 100.0),
                    });
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The EDID of a screen with sRGB primaries and the data blocks of one
    /// extension.
    pub fn edid(tag: u8, blocks: &[u8]) -> Vec<u8> {
        let mut e = vec![0u8; 256];
        e[..8].copy_from_slice(&[0, 255, 255, 255, 255, 255, 255, 0]);
        e[23] = 120;
        e[25..35].copy_from_slice(&[0xEE, 0x91, 0xA3, 0x54, 0x4C, 0x99, 0x26, 0x0F, 0x50, 0x54]);
        e[128] = tag;
        if tag == CTA {
            e[130] = 4 + blocks.len() as u8;
            e[132..132 + blocks.len()].copy_from_slice(blocks);
        } else {
            e[133..136].copy_from_slice(&[0x81, 0, blocks.len() as u8]);
            e[136..136 + blocks.len()].copy_from_slice(blocks);
        }
        e
    }

    const HDR: [u8; 12] = [
        0x23, 9, 7, 7, // speakers, skipped
        0xE3, 0x05, 0xC0, 0x00, // BT.2020
        0xE3, 0x06, 0x05, 0x01, // PQ, no brightness
    ];

    #[test]
    fn primaries_and_gamma() {
        let c = parse(&edid(CTA, &[]));
        let Some(p) = c.primaries else {
            panic!("no primaries");
        };
        assert!((p.r.0 - 0.64).abs() < 0.002 && (p.w.1 - 0.329).abs() < 0.002);
        assert_eq!((c.gamma, c.hdr), (Some(2.2), None));
    }

    #[test]
    fn hdr_is_found_in_both_places() {
        for tag in [CTA, DISPLAY_ID] {
            assert!(parse(&edid(tag, &HDR)).hdr.is_some(), "{tag:#x}");
        }
        let bright = [0xE3, 0x05, 0xC0, 0, 0xE6, 0x06, 0x05, 1, 138, 96, 20];
        let Some(h) = parse(&edid(CTA, &bright)).hdr else {
            panic!("no HDR");
        };
        assert!((h.peak - 993.0).abs() < 2.0 && (h.average - 400.0).abs() < 1.0);
        assert!(h.darkest > 0.0 && h.darkest < 0.1);
    }

    #[test]
    fn broken_data_is_survived() {
        for n in [0, 127, 128, 200, 256] {
            parse(&vec![0xFF; n]);
        }
        assert_eq!(parse(&edid(CTA, &[0xFF; 100])).hdr, None);
        // The curve alone, without the colours for it.
        assert_eq!(parse(&edid(CTA, &HDR[8..])).hdr, None);
    }
}
