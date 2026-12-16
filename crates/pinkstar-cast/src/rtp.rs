// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The media packets of Cast Streaming: RTP with a few bytes more, each
//! frame encrypted as a whole, and the reports of the receiver (RTCP).

use aes::cipher::{KeyIvInit, StreamCipher};

type Aes = ctr::Ctr128BE<aes::Aes128>;

/// Fits into an Ethernet frame with room for tunnels.
pub const MAX_PACKET: usize = 1400;
/// RTP header plus the part of Cast.
const HEADER: usize = 12 + 7;
/// What one packet carries of a frame.
pub const PAYLOAD: usize = MAX_PACKET - HEADER;

const KEY_FRAME: u8 = 0x80;
const HAS_REFERENCE: u8 = 0x40;

/// Key and mask of one stream; the receiver gets them with the offer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Secret {
    pub key: [u8; 16],
    pub mask: [u8; 16],
}

impl Secret {
    /// Encrypts or decrypts a frame; both are the same operation.
    pub fn apply(&self, frame: u32, data: &mut [u8]) {
        let mut nonce = self.mask;
        for (n, f) in nonce[8..12].iter_mut().zip(frame.to_be_bytes()) {
            *n ^= f;
        }
        Aes::new(&self.key.into(), &nonce.into()).apply_keystream(data);
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// One encoded picture or piece of sound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub id: u32,
    /// Can be shown without earlier frames.
    pub key: bool,
    /// Time in the units of the stream.
    pub time: u32,
    pub data: Vec<u8>,
}

/// Turns the frames of one stream into packets.
pub struct Packetizer {
    ssrc: u32,
    payload_type: u8,
    secret: Secret,
    sequence: u16,
}

impl Packetizer {
    pub fn new(ssrc: u32, payload_type: u8, secret: Secret) -> Self {
        Self {
            ssrc,
            payload_type,
            secret,
            sequence: 0,
        }
    }

    /// The packets of a frame, encrypted.
    pub fn packets(&mut self, frame: &Frame) -> Vec<Vec<u8>> {
        let mut data = frame.data.clone();
        self.secret.apply(frame.id, &mut data);
        let count = data.len().div_ceil(PAYLOAD).clamp(1, usize::from(u16::MAX));
        let last = (count - 1) as u16;
        let reference = if frame.key {
            frame.id
        } else {
            frame.id.wrapping_sub(1)
        };
        (0..count)
            .map(|i| {
                let part =
                    &data[(i * PAYLOAD).min(data.len())..((i + 1) * PAYLOAD).min(data.len())];
                let mut p = Vec::with_capacity(HEADER + part.len());
                p.push(0x80);
                p.push(self.payload_type | if i == count - 1 { 0x80 } else { 0 });
                p.extend_from_slice(&self.next_sequence().to_be_bytes());
                p.extend_from_slice(&frame.time.to_be_bytes());
                p.extend_from_slice(&self.ssrc.to_be_bytes());
                p.push(HAS_REFERENCE | if frame.key { KEY_FRAME } else { 0 });
                p.push(frame.id as u8);
                p.extend_from_slice(&(i as u16).to_be_bytes());
                p.extend_from_slice(&last.to_be_bytes());
                p.push(reference as u8);
                p.extend_from_slice(part);
                p
            })
            .collect()
    }

    fn next_sequence(&mut self) -> u16 {
        let s = self.sequence;
        self.sequence = s.wrapping_add(1);
        s
    }

    /// Gives a packet that is sent again its own place in the sequence.
    pub fn renumber(&mut self, packet: &mut [u8]) {
        if let Some(at) = packet.get_mut(2..4) {
            at.copy_from_slice(&self.next_sequence().to_be_bytes());
        }
    }
}

/// Seconds since 1900, as NTP counts, in 32.32 bits.
pub fn ntp(since_epoch: std::time::Duration) -> u64 {
    const TO_1970: u64 = 2_208_988_800;
    let fraction = (u64::from(since_epoch.subsec_nanos()) << 32) / 1_000_000_000;
    (since_epoch.as_secs() + TO_1970) << 32 | fraction
}

/// Tells the receiver which moment a time of the stream stands for.
pub fn sender_report(ssrc: u32, now: u64, time: u32, packets: u32, bytes: u32) -> Vec<u8> {
    let mut p = vec![0x80, 200, 0, 6];
    p.extend_from_slice(&ssrc.to_be_bytes());
    p.extend_from_slice(&now.to_be_bytes());
    for v in [time, packets, bytes] {
        p.extend_from_slice(&v.to_be_bytes());
    }
    p
}

/// What the receiver says about one stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Report {
    /// Everything up to `checkpoint` (low 8 bits of the frame) arrived.
    /// Lost: frame and packet, `None` for all packets of the frame.
    Progress {
        ssrc: u32,
        checkpoint: u8,
        lost: Vec<(u8, Option<u16>)>,
    },
    /// The picture is broken until the next key frame.
    PictureLost { ssrc: u32 },
}

const PAYLOAD_FEEDBACK: u8 = 206;
const PICTURE_LOSS: u8 = 1;
const CAST_FEEDBACK: u8 = 15;

/// The reports in a datagram; other parts of it are skipped.
pub fn reports(mut p: &[u8]) -> Vec<Report> {
    let mut out = Vec::new();
    while let [first, kind, l1, l2, ..] = *p {
        let len = (usize::from(u16::from_be_bytes([l1, l2])) + 1) * 4;
        let Some(part) = p.get(..len) else {
            break;
        };
        p = &p[len..];
        if first >> 6 != 2 || kind != PAYLOAD_FEEDBACK {
            continue;
        }
        let Some(ssrc) = part.get(8..12).and_then(|b| b.try_into().ok()) else {
            continue;
        };
        let ssrc = u32::from_be_bytes(ssrc);
        match first & 0x1F {
            PICTURE_LOSS => out.push(Report::PictureLost { ssrc }),
            CAST_FEEDBACK => out.extend(progress(ssrc, &part[12..])),
            _ => {}
        }
    }
    out
}

fn progress(ssrc: u32, p: &[u8]) -> Option<Report> {
    let rest = p.strip_prefix(b"CAST")?;
    let [checkpoint, fields, _, _, ref losses @ ..] = *rest else {
        return None;
    };
    let mut lost = Vec::new();
    for field in losses.as_chunks::<4>().0.iter().take(usize::from(fields)) {
        let [frame, a, b, mask] = *field;
        let packet = u16::from_be_bytes([a, b]);
        if packet == u16::MAX {
            lost.push((frame, None));
            continue;
        }
        lost.push((frame, Some(packet)));
        for bit in 0..8 {
            if mask & 1 << bit != 0 {
                lost.push((frame, Some(packet.wrapping_add(bit + 1))));
            }
        }
    }
    Some(Report::Progress {
        ssrc,
        checkpoint,
        lost,
    })
}

/// The newest frame not after `latest` whose low 8 bits are `low`.
pub fn expand(low: u8, latest: u32) -> u32 {
    latest.wrapping_sub(u32::from((latest as u8).wrapping_sub(low)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: Secret = Secret {
        key: [7; 16],
        mask: [9; 16],
    };

    #[test]
    fn frames_come_back_together() {
        let frame = Frame {
            id: 300,
            key: true,
            time: 9000,
            data: (0..3000).map(|i| i as u8).collect(),
        };
        let mut z = Packetizer::new(0x0102_0304, 96, SECRET);
        let packets = z.packets(&frame);
        assert_eq!(packets.len(), 3);
        let mut data = Vec::new();
        for (i, p) in packets.iter().enumerate() {
            assert!(p.len() <= MAX_PACKET);
            assert_eq!(p[0], 0x80);
            assert_eq!(p[1], if i == 2 { 96 | 0x80 } else { 96 });
            assert_eq!(p[2..4], (i as u16).to_be_bytes());
            assert_eq!(p[4..8], 9000u32.to_be_bytes());
            assert_eq!(p[8..12], [1, 2, 3, 4]);
            assert_eq!(p[12..19], [0xC0, 44, 0, i as u8, 0, 2, 44]);
            data.extend_from_slice(&p[19..]);
        }
        assert_ne!(data, frame.data);
        SECRET.apply(300, &mut data);
        assert_eq!(data, frame.data);
    }

    #[test]
    fn later_frames_name_the_one_before() {
        let mut z = Packetizer::new(1, 127, SECRET);
        let p = z.packets(&Frame {
            id: 256,
            key: false,
            time: 0,
            data: Vec::new(),
        });
        assert_eq!(p.len(), 1);
        assert_eq!(p[0][12..19], [0x40, 0, 0, 0, 0, 0, 255]);
    }

    /// NIST SP 800-38A, F.5.1: the counter starts at the mask.
    #[test]
    fn encryption_is_aes_ctr() {
        let secret = Secret {
            key: [
                0x2b, 0x7e, 0x15, 0x16, 0x28, 0xae, 0xd2, 0xa6, 0xab, 0xf7, 0x15, 0x88, 0x09, 0xcf,
                0x4f, 0x3c,
            ],
            mask: [
                0xf0, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa, 0xfb, 0xfc, 0xfd,
                0xfe, 0xff,
            ],
        };
        let mut block = [
            0x6b, 0xc1, 0xbe, 0xe2, 0x2e, 0x40, 0x9f, 0x96, 0xe9, 0x3d, 0x7e, 0x11, 0x73, 0x93,
            0x17, 0x2a,
        ];
        secret.apply(0, &mut block);
        assert_eq!(hex(&block), "874d6191b620e3261bef6864990db6ce");
    }

    #[test]
    fn feedback_is_read_out_of_a_compound_packet() {
        let mut p = vec![0x80, 201, 0, 1, 0, 0, 0, 5];
        // Two losses: packets 4, 5 and 7 of frame 11, all of frame 12.
        p.extend_from_slice(&[0x8F, 206, 0, 6, 0, 0, 0, 5, 0, 0, 0, 1]);
        p.extend_from_slice(b"CAST");
        p.extend_from_slice(&[10, 2, 1, 0x90, 11, 0, 4, 0b101, 12, 0xFF, 0xFF, 0]);
        p.extend_from_slice(&[0x81, 206, 0, 2, 0, 0, 0, 5, 0, 0, 0, 2]);
        assert_eq!(
            reports(&p),
            [
                Report::Progress {
                    ssrc: 1,
                    checkpoint: 10,
                    lost: vec![(11, Some(4)), (11, Some(5)), (11, Some(7)), (12, None)],
                },
                Report::PictureLost { ssrc: 2 },
            ]
        );
        for n in 0..p.len() {
            reports(&p[..n]);
        }
    }

    #[test]
    fn short_numbers_mean_the_latest_frame_they_can() {
        assert_eq!(expand(250, 260), 250);
        assert_eq!(expand(4, 260), 260);
        assert_eq!(expand(5, 260), 5);
        assert_eq!(expand(255, 1000), 767);
    }

    #[test]
    fn ntp_counts_from_1900() {
        let t = std::time::Duration::from_millis(1500);
        assert_eq!(ntp(t) >> 32, 2_208_988_801);
        assert_eq!(ntp(t) as u32, 1 << 31);
    }
}
