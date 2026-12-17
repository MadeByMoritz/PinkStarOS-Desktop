// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Certificate files as schools and companies hand them out: DER or PEM,
//! one or several. They become PEM, which every network service reads.

use crate::{Error, Result};

const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
const END: &str = "-----END CERTIFICATE-----";
/// A bundle of every public authority has a quarter of this.
const MAX: usize = 1024 * 1024;

/// A certificate file that was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Certificate {
    /// Every certificate of the file as PEM.
    pub pem: String,
    /// Name in the first one: common name, else the organisation.
    pub name: String,
    /// End of the validity of the first one as `YYYY-MM-DD`.
    pub expires: String,
}

/// Reads a certificate file.
pub fn read(data: &[u8]) -> Result<Certificate> {
    if data.len() > MAX {
        return Err(bad("the file is too large for a certificate"));
    }
    let text = std::str::from_utf8(data).unwrap_or_default();
    let ders: Vec<Vec<u8>> = if text.contains(BEGIN) {
        text.split(BEGIN)
            .skip(1)
            .map(|part| {
                let body = part.split(END).next().unwrap_or_default();
                decode(body).ok_or_else(|| bad("the certificate is damaged"))
            })
            .collect::<Result<_>>()?
    } else if text.contains("PRIVATE KEY-----") {
        return Err(bad("the file holds a key and no certificate"));
    } else {
        vec![data.to_vec()]
    };
    let mut out = None;
    let mut pem = String::new();
    for der in &ders {
        let (name, expires) = parse(der).ok_or_else(|| bad("the file is no certificate"))?;
        pem.push_str(&encode(der));
        out.get_or_insert((name, expires));
    }
    let (name, expires) = out.ok_or_else(|| bad("the file is no certificate"))?;
    Ok(Certificate { pem, name, expires })
}

fn bad(message: &str) -> Error {
    Error::InvalidArgument(message.to_owned())
}

// --- DER ------------------------------------------------------------------

const SEQUENCE: u8 = 0x30;
const SET: u8 = 0x31;
const OID: u8 = 0x06;
const UTC_TIME: u8 = 0x17;
const GENERALIZED_TIME: u8 = 0x18;
/// The optional version in front of the serial number.
const VERSION: u8 = 0xa0;
const COMMON_NAME: &[u8] = &[0x55, 0x04, 0x03];
const ORGANISATION: &[u8] = &[0x55, 0x04, 0x0a];

/// The next element: its tag, its content and what follows.
fn element(data: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, rest) = data.split_first()?;
    let (&first, rest) = rest.split_first()?;
    let (len, rest) = if first < 0x80 {
        (usize::from(first), rest)
    } else {
        let count = usize::from(first & 0x7f);
        if count == 0 || count > 4 || count > rest.len() {
            return None;
        }
        let len = rest[..count]
            .iter()
            .fold(0usize, |n, b| (n << 8) | usize::from(*b));
        (len, &rest[count..])
    };
    (len <= rest.len()).then(|| (tag, &rest[..len], &rest[len..]))
}

fn expect(data: &[u8], tag: u8) -> Option<(&[u8], &[u8])> {
    let (t, content, rest) = element(data)?;
    (t == tag).then_some((content, rest))
}

/// Name and end of validity of an X.509 certificate.
fn parse(der: &[u8]) -> Option<(String, String)> {
    let (certificate, after) = expect(der, SEQUENCE)?;
    if !after.iter().all(u8::is_ascii_whitespace) {
        return None;
    }
    let (mut rest, _) = expect(certificate, SEQUENCE)?;
    if rest.first() == Some(&VERSION) {
        rest = element(rest)?.2;
    }
    // Serial number, signature algorithm, issuer.
    for _ in 0..3 {
        rest = element(rest)?.2;
    }
    let (validity, rest) = expect(rest, SEQUENCE)?;
    let (_, _, until) = element(validity)?;
    let (tag, time, _) = element(until)?;
    let (subject, _) = expect(rest, SEQUENCE)?;
    Some((subject_name(subject), date(tag, time)?))
}

fn subject_name(mut subject: &[u8]) -> String {
    let mut found = [String::new(), String::new()];
    while let Some((SET, set, rest)) = element(subject) {
        subject = rest;
        let entry = expect(set, SEQUENCE).and_then(|(e, _)| {
            let (oid, value) = expect(e, OID)?;
            let (tag, text, _) = element(value)?;
            Some((oid, string(tag, text)))
        });
        match entry {
            Some((COMMON_NAME, t)) => found[0] = t,
            Some((ORGANISATION, t)) => found[1] = t,
            _ => {}
        }
    }
    let [name, organisation] = found;
    if name.is_empty() {
        organisation
    } else {
        name
    }
}

fn string(tag: u8, bytes: &[u8]) -> String {
    const BMP_STRING: u8 = 0x1e;
    let text = if tag == BMP_STRING {
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_be_bytes(*b))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };
    text.chars().filter(|c| !c.is_control()).collect()
}

fn date(tag: u8, time: &[u8]) -> Option<String> {
    let t = std::str::from_utf8(time).ok().filter(|t| t.is_ascii())?;
    let (year, rest) = match tag {
        UTC_TIME => {
            let y: u32 = t.get(..2)?.parse().ok()?;
            (if y < 50 { 2000 + y } else { 1900 + y }, t.get(2..)?)
        }
        GENERALIZED_TIME => (t.get(..4)?.parse().ok()?, t.get(4..)?),
        _ => return None,
    };
    Some(format!("{year}-{}-{}", rest.get(..2)?, rest.get(2..4)?))
}

// --- base64 ---------------------------------------------------------------

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn encode(der: &[u8]) -> String {
    let mut body = String::new();
    for chunk in der.chunks(3) {
        let n = chunk.iter().fold(0u32, |n, b| (n << 8) | u32::from(*b)) << (8 * (3 - chunk.len()));
        for i in 0..4 {
            let digit = (n >> (18 - 6 * i)) & 63;
            body.push(if i <= chunk.len() {
                char::from(ALPHABET[digit as usize])
            } else {
                '='
            });
        }
    }
    let mut out = format!("{BEGIN}\n");
    let mut rest = body.as_str();
    while !rest.is_empty() {
        let (line, next) = rest.split_at(rest.len().min(64));
        out.push_str(line);
        out.push('\n');
        rest = next;
    }
    out + END + "\n"
}

fn decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut bits, mut count) = (0u32, 0);
    for b in text.bytes().filter(|b| !b.is_ascii_whitespace()) {
        if b == b'=' {
            break;
        }
        let digit = ALPHABET.iter().position(|a| *a == b)?;
        bits = (bits << 6) | u32::try_from(digit).ok()?;
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PEM: &str = include_str!("../tests/data/school-ca.pem");

    #[test]
    fn pem_and_der_give_the_same() -> Result<()> {
        let a = read(PEM.as_bytes())?;
        assert_eq!(a.name, "FWH-WLAN CA");
        assert_eq!(a.expires, "2036-12-13");
        assert_eq!(a.pem, PEM);
        let der = decode(PEM.trim().trim_start_matches(BEGIN).trim_end_matches(END));
        assert_eq!(read(&der.unwrap_or_default())?, a);
        // Text around the certificates and several of them.
        let two = format!("subject=x\r\n{}{PEM}", PEM.replace('\n', "\r\n"));
        assert_eq!(read(two.as_bytes())?.pem, format!("{PEM}{PEM}"));
        Ok(())
    }

    #[test]
    fn other_files_are_refused() {
        for data in [
            &b""[..],
            b"hello",
            b"-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n",
            b"-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n",
            b"-----BEGIN CERTIFICATE-----\n%%%\n-----END CERTIFICATE-----\n",
            &[0x30, 0x84, 0xff, 0xff, 0xff, 0xff],
        ] {
            assert!(read(data).is_err(), "{data:?}");
        }
        let der =
            decode(PEM.trim().trim_start_matches(BEGIN).trim_end_matches(END)).unwrap_or_default();
        for n in 0..der.len() {
            assert!(read(&der[..n]).is_err());
        }
    }
}
