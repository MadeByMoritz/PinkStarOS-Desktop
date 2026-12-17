// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `CastMessage`, the envelope of everything on the control connection: a
//! Protocol Buffers message behind its length. The six fields are few
//! enough to read and write by hand.

/// Longest message a device accepts or sends.
pub const MAX_LEN: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Message {
    pub source: String,
    pub destination: String,
    pub namespace: String,
    /// JSON. Binary payloads are left out when reading; only the device
    /// authentication uses them.
    pub text: String,
}

fn varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn read_varint(p: &mut &[u8]) -> Option<u64> {
    let mut out = 0u64;
    for shift in (0..64).step_by(7) {
        let (&b, rest) = p.split_first()?;
        *p = rest;
        out |= u64::from(b & 0x7F) << shift;
        if b & 0x80 == 0 {
            return Some(out);
        }
    }
    None
}

impl Message {
    /// The message with its length in front, ready to send.
    pub fn encode(&self) -> Vec<u8> {
        // protocol_version CASTV2_1_0 and payload_type STRING are both 0.
        let mut body = vec![1 << 3, 0];
        for (field, text) in [
            (2u8, &self.source),
            (3, &self.destination),
            (4, &self.namespace),
        ] {
            body.push(field << 3 | 2);
            varint(&mut body, text.len() as u64);
            body.extend_from_slice(text.as_bytes());
        }
        body.extend_from_slice(&[5 << 3, 0, 6 << 3 | 2]);
        varint(&mut body, self.text.len() as u64);
        body.extend_from_slice(self.text.as_bytes());
        let mut out = (body.len() as u32).to_be_bytes().to_vec();
        out.extend(body);
        out
    }

    fn decode(mut p: &[u8]) -> Option<Self> {
        let mut m = Message::default();
        while !p.is_empty() {
            let tag = read_varint(&mut p)?;
            match tag & 7 {
                0 => {
                    read_varint(&mut p)?;
                }
                2 => {
                    let len = usize::try_from(read_varint(&mut p)?).ok()?;
                    let data = p.get(..len)?;
                    p = &p[len..];
                    let text = || String::from_utf8_lossy(data).into_owned();
                    match tag >> 3 {
                        2 => m.source = text(),
                        3 => m.destination = text(),
                        4 => m.namespace = text(),
                        6 => m.text = text(),
                        _ => {}
                    }
                }
                _ => return None,
            }
        }
        Some(m)
    }

    /// Takes the first whole message out of `buf`. `Ok(None)` waits for
    /// more bytes; `Err` means the connection makes no sense any more.
    pub fn take(buf: &mut Vec<u8>) -> Result<Option<Self>, String> {
        let Some(head) = buf.first_chunk::<4>() else {
            return Ok(None);
        };
        let len = u32::from_be_bytes(*head) as usize;
        if len > MAX_LEN {
            return Err(format!("message of {len} bytes"));
        }
        let Some(body) = buf.get(4..4 + len) else {
            return Ok(None);
        };
        let m = Self::decode(body).ok_or("malformed message")?;
        buf.drain(..4 + len);
        Ok(Some(m))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_survive_the_trip_in_pieces() {
        let m = Message {
            source: "sender-0".into(),
            destination: "receiver-0".into(),
            namespace: "urn:x-cast:com.google.cast.receiver".into(),
            text: format!("{{\"a\":\"{}\"}}", "ü".repeat(200)),
        };
        let wire = [m.encode(), m.encode()].concat();
        let mut buf = Vec::new();
        let mut got = Vec::new();
        for chunk in wire.chunks(7) {
            buf.extend_from_slice(chunk);
            while let Ok(Some(x)) = Message::take(&mut buf) {
                got.push(x);
            }
        }
        assert_eq!(got, [m.clone(), m]);
        assert!(buf.is_empty());
    }

    #[test]
    fn nonsense_ends_the_connection() {
        assert!(Message::take(&mut vec![0xFF, 0, 0, 0]).is_err());
        assert!(Message::take(&mut vec![0, 0, 0, 2, 0x12, 9]).is_err());
        assert_eq!(Message::take(&mut vec![0, 0, 0, 9, 1]), Ok(None));
    }
}
