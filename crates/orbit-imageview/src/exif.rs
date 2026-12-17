// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! A small EXIF reader and the in-place orientation writer for JPEG.
//!
//! EXIF is a TIFF structure: a byte-order mark, then linked directories
//! (IFDs) of 12-byte entries. Only the handful of tags an image viewer
//! shows are read. Every offset is bounds-checked and each directory is
//! visited at most once, so damaged or hostile data yields `None` fields,
//! never a panic or a loop.

use crate::transform::Orientation;

/// Metadata shown in an info panel.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Metadata {
    /// Camera maker.
    pub make: Option<String>,
    /// Camera model.
    pub model: Option<String>,
    /// Lens model.
    pub lens: Option<String>,
    /// Software that wrote the file.
    pub software: Option<String>,
    /// When the picture was taken (`YYYY:MM:DD HH:MM:SS` as stored).
    pub taken: Option<String>,
    /// Exposure time in seconds.
    pub exposure_time: Option<f64>,
    /// Aperture as f-number.
    pub f_number: Option<f64>,
    /// ISO sensitivity.
    pub iso: Option<u32>,
    /// Focal length in millimetres.
    pub focal_length: Option<f64>,
    /// Focal length for a 35 mm film camera.
    pub focal_length_35mm: Option<u32>,
    /// Whether the flash fired.
    pub flash_fired: Option<bool>,
    /// Latitude and longitude in degrees (south and west negative).
    pub gps: Option<(f64, f64)>,
    /// Stored orientation.
    pub orientation: Option<Orientation>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Endian {
    Little,
    Big,
}

struct Tiff<'a> {
    data: &'a [u8],
    endian: Endian,
}

const TAG_ORIENTATION: u16 = 0x0112;

impl<'a> Tiff<'a> {
    fn parse(raw: &'a [u8]) -> Option<Self> {
        let data = raw.strip_prefix(b"Exif\0\0").unwrap_or(raw);
        let endian = match data.get(..4)? {
            b"II*\0" => Endian::Little,
            b"MM\0*" => Endian::Big,
            _ => return None,
        };
        Some(Self { data, endian })
    }

    fn u16_at(&self, off: usize) -> Option<u16> {
        let b: [u8; 2] = self.data.get(off..off + 2)?.try_into().ok()?;
        Some(match self.endian {
            Endian::Little => u16::from_le_bytes(b),
            Endian::Big => u16::from_be_bytes(b),
        })
    }

    fn u32_at(&self, off: usize) -> Option<u32> {
        let b: [u8; 4] = self.data.get(off..off + 4)?.try_into().ok()?;
        Some(match self.endian {
            Endian::Little => u32::from_le_bytes(b),
            Endian::Big => u32::from_be_bytes(b),
        })
    }

    fn first_ifd(&self) -> Option<usize> {
        usize::try_from(self.u32_at(4)?).ok()
    }

    /// Entries of the IFD at `off`: (tag, type, count, offset of value field).
    fn entries(&self, off: usize) -> impl Iterator<Item = (u16, u16, u32, usize)> + '_ {
        let n = self.u16_at(off).unwrap_or(0) as usize;
        (0..n).filter_map(move |i| {
            let e = off + 2 + i * 12;
            Some((
                self.u16_at(e)?,
                self.u16_at(e + 2)?,
                self.u32_at(e + 4)?,
                e + 8,
            ))
        })
    }

    fn type_size(kind: u16) -> usize {
        match kind {
            1 | 2 | 6 | 7 => 1,
            3 | 8 => 2,
            4 | 9 | 11 => 4,
            5 | 10 | 12 => 8,
            _ => 0,
        }
    }

    /// Where the value bytes of an entry are: inline if they fit four
    /// bytes, else at the stored offset.
    fn value_pos(&self, kind: u16, count: u32, field: usize) -> Option<usize> {
        let len = Self::type_size(kind).checked_mul(count as usize)?;
        if len <= 4 {
            Some(field)
        } else {
            let off = usize::try_from(self.u32_at(field)?).ok()?;
            self.data.get(off..off.checked_add(len)?)?;
            Some(off)
        }
    }

    fn ascii(&self, kind: u16, count: u32, field: usize) -> Option<String> {
        if kind != 2 {
            return None;
        }
        let pos = self.value_pos(kind, count, field)?;
        let bytes = self.data.get(pos..pos + count as usize)?;
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        let s = String::from_utf8_lossy(&bytes[..end]).trim().to_owned();
        (!s.is_empty()).then_some(s)
    }

    fn uint(&self, kind: u16, count: u32, field: usize) -> Option<u32> {
        if count == 0 {
            return None;
        }
        let pos = self.value_pos(kind, count, field)?;
        match kind {
            3 => self.u16_at(pos).map(u32::from),
            4 => self.u32_at(pos),
            1 => self.data.get(pos).map(|b| u32::from(*b)),
            _ => None,
        }
    }

    fn rational_n(&self, kind: u16, count: u32, field: usize, i: usize) -> Option<f64> {
        if !(kind == 5 || kind == 10) || (count as usize) <= i {
            return None;
        }
        let pos = self.value_pos(kind, count, field)? + i * 8;
        let (n, d) = (self.u32_at(pos)?, self.u32_at(pos + 4)?);
        let (n, d) = if kind == 10 {
            (f64::from(n as i32), f64::from(d as i32))
        } else {
            (f64::from(n), f64::from(d))
        };
        (d != 0.0).then(|| n / d)
    }
}

fn gps_coord(
    t: &Tiff<'_>,
    entry: Option<(u16, u32, usize)>,
    reference: Option<String>,
    negative: &str,
) -> Option<f64> {
    let (kind, count, field) = entry?;
    let deg = t.rational_n(kind, count, field, 0)?;
    let min = t.rational_n(kind, count, field, 1).unwrap_or(0.0);
    let sec = t.rational_n(kind, count, field, 2).unwrap_or(0.0);
    let v = deg + min / 60.0 + sec / 3600.0;
    Some(if reference.as_deref() == Some(negative) {
        -v
    } else {
        v
    })
}

/// Reads metadata from a raw EXIF block (with or without the `Exif\0\0`
/// prefix of the JPEG segment).
pub fn parse(raw: &[u8]) -> Metadata {
    let mut m = Metadata::default();
    let Some(t) = Tiff::parse(raw) else {
        return m;
    };
    let Some(ifd0) = t.first_ifd() else {
        return m;
    };
    let mut exif_ifd = None;
    let mut gps_ifd = None;
    for (tag, kind, count, field) in t.entries(ifd0) {
        match tag {
            0x010F => m.make = t.ascii(kind, count, field),
            0x0110 => m.model = t.ascii(kind, count, field),
            0x0131 => m.software = t.ascii(kind, count, field),
            0x0132 => m.taken = m.taken.take().or_else(|| t.ascii(kind, count, field)),
            TAG_ORIENTATION => {
                m.orientation = t
                    .uint(kind, count, field)
                    .and_then(|v| u8::try_from(v).ok())
                    .and_then(Orientation::from_exif)
            }
            0x8769 => exif_ifd = t.uint(kind, count, field).map(|v| v as usize),
            0x8825 => gps_ifd = t.uint(kind, count, field).map(|v| v as usize),
            _ => {}
        }
    }
    if let Some(off) = exif_ifd.filter(|o| *o != ifd0) {
        for (tag, kind, count, field) in t.entries(off) {
            match tag {
                0x829A => m.exposure_time = t.rational_n(kind, count, field, 0),
                0x829D => m.f_number = t.rational_n(kind, count, field, 0),
                0x8827 => m.iso = t.uint(kind, count, field),
                0x9003 => {
                    if let Some(s) = t.ascii(kind, count, field) {
                        m.taken = Some(s);
                    }
                }
                0x9209 => m.flash_fired = t.uint(kind, count, field).map(|v| v & 1 == 1),
                0x920A => m.focal_length = t.rational_n(kind, count, field, 0),
                0xA405 => m.focal_length_35mm = t.uint(kind, count, field).filter(|v| *v > 0),
                0xA434 => m.lens = t.ascii(kind, count, field),
                _ => {}
            }
        }
    }
    if let Some(off) = gps_ifd.filter(|o| *o != ifd0 && Some(*o) != exif_ifd) {
        let mut lat_ref = None;
        let mut lon_ref = None;
        let mut lat = None;
        let mut lon = None;
        for (tag, kind, count, field) in t.entries(off) {
            match tag {
                1 => lat_ref = t.ascii(kind, count, field),
                2 => lat = Some((kind, count, field)),
                3 => lon_ref = t.ascii(kind, count, field),
                4 => lon = Some((kind, count, field)),
                _ => {}
            }
        }
        if let (Some(a), Some(b)) = (
            gps_coord(&t, lat, lat_ref, "S"),
            gps_coord(&t, lon, lon_ref, "W"),
        ) {
            if a.is_finite() && b.is_finite() && a.abs() <= 90.0 && b.abs() <= 180.0 {
                m.gps = Some((a, b));
            }
        }
    }
    m
}

/// JPEG segments before the image data: (marker, start of the segment
/// including marker, payload range).
fn jpeg_segments(jpeg: &[u8]) -> Vec<(u8, usize, std::ops::Range<usize>)> {
    let mut out = Vec::new();
    if !jpeg.starts_with(&[0xFF, 0xD8]) {
        return out;
    }
    let mut i = 2;
    while i + 4 <= jpeg.len() && jpeg[i] == 0xFF {
        let marker = jpeg[i + 1];
        if marker == 0xFF {
            // Fill byte.
            i += 1;
            continue;
        }
        if marker == 0xDA || marker == 0xD9 {
            break;
        }
        let len = usize::from(u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]]));
        if len < 2 || i + 2 + len > jpeg.len() {
            break;
        }
        out.push((marker, i, i + 4..i + 2 + len));
        i += 2 + len;
    }
    out
}

/// Outcome of [`set_jpeg_orientation`].
#[derive(Debug, PartialEq, Eq)]
pub enum OrientationEdit {
    /// The file with the new orientation.
    Done(Vec<u8>),
    /// EXIF exists but has no orientation tag; adding one would mean
    /// rewriting the whole EXIF block.
    NoTag,
    /// Not a JPEG this function can edit.
    NotJpeg,
}

/// Sets the EXIF orientation of a JPEG without touching the image data:
/// the tag is patched in place, or a minimal EXIF segment holding only the
/// orientation is inserted when the file has none.
pub fn set_jpeg_orientation(jpeg: &[u8], o: Orientation) -> OrientationEdit {
    let segments = jpeg_segments(jpeg);
    if segments.is_empty() && !jpeg.starts_with(&[0xFF, 0xD8]) {
        return OrientationEdit::NotJpeg;
    }
    let exif = segments
        .iter()
        .find(|(m, _, r)| *m == 0xE1 && jpeg[r.clone()].starts_with(b"Exif\0\0"));
    if let Some((_, _, range)) = exif {
        let tiff_start = range.start + 6;
        let Some(t) = Tiff::parse(&jpeg[tiff_start..range.end]) else {
            return OrientationEdit::NoTag;
        };
        let Some(ifd0) = t.first_ifd() else {
            return OrientationEdit::NoTag;
        };
        let found = t
            .entries(ifd0)
            .find(|(tag, kind, count, _)| *tag == TAG_ORIENTATION && *kind == 3 && *count >= 1);
        let Some((_, _, _, field)) = found else {
            return OrientationEdit::NoTag;
        };
        let mut out = jpeg.to_vec();
        let v = u16::from(o.to_exif());
        let bytes = match t.endian {
            Endian::Little => v.to_le_bytes(),
            Endian::Big => v.to_be_bytes(),
        };
        let at = tiff_start + field;
        out[at..at + 2].copy_from_slice(&bytes);
        return OrientationEdit::Done(out);
    }
    // No EXIF: insert APP1 after SOI and a leading JFIF APP0 (which must
    // stay first for strict readers).
    let insert_at = segments
        .first()
        .filter(|(m, _, _)| *m == 0xE0)
        .map_or(2, |(_, _, r)| r.end);
    let mut tiff = Vec::new();
    tiff.extend_from_slice(b"MM\0*");
    tiff.extend_from_slice(&8u32.to_be_bytes());
    tiff.extend_from_slice(&1u16.to_be_bytes());
    tiff.extend_from_slice(&TAG_ORIENTATION.to_be_bytes());
    tiff.extend_from_slice(&3u16.to_be_bytes());
    tiff.extend_from_slice(&1u32.to_be_bytes());
    tiff.extend_from_slice(&u16::from(o.to_exif()).to_be_bytes());
    tiff.extend_from_slice(&[0, 0]);
    tiff.extend_from_slice(&0u32.to_be_bytes());
    let mut seg = vec![0xFF, 0xE1];
    let len = (2 + 6 + tiff.len()) as u16;
    seg.extend_from_slice(&len.to_be_bytes());
    seg.extend_from_slice(b"Exif\0\0");
    seg.extend_from_slice(&tiff);
    let mut out = Vec::with_capacity(jpeg.len() + seg.len());
    out.extend_from_slice(&jpeg[..insert_at]);
    out.extend_from_slice(&seg);
    out.extend_from_slice(&jpeg[insert_at..]);
    OrientationEdit::Done(out)
}

/// The raw EXIF payload of a JPEG, for reading the orientation of a file
/// that was edited.
pub fn jpeg_exif(jpeg: &[u8]) -> Option<&[u8]> {
    jpeg_segments(jpeg)
        .into_iter()
        .find(|(m, _, r)| *m == 0xE1 && jpeg[r.clone()].starts_with(b"Exif\0\0"))
        .map(|(_, _, r)| &jpeg[r])
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Builds a little-endian EXIF block with IFD0 (make, model,
    /// orientation, Exif pointer), an Exif IFD and a GPS IFD.
    pub(crate) fn sample_exif(orientation: u16) -> Vec<u8> {
        let mut d: Vec<u8> = Vec::new();
        let le16 = |d: &mut Vec<u8>, v: u16| d.extend_from_slice(&v.to_le_bytes());
        let le32 = |d: &mut Vec<u8>, v: u32| d.extend_from_slice(&v.to_le_bytes());
        d.extend_from_slice(b"II*\0");
        le32(&mut d, 8);
        // IFD0 at 8 with 5 entries: 2 + 5*12 + 4 = 66 bytes -> data at 74.
        let data_at = 8 + 2 + 5 * 12 + 4;
        let make = b"Pinkcam\0";
        let model = b"Star 1\0";
        let exif_ifd = data_at + make.len() + model.len();
        let gps_ifd = exif_ifd + 2 + 4 * 12 + 4 + 16;
        le16(&mut d, 5);
        for (tag, kind, count, value) in [
            (0x010Fu16, 2u16, make.len() as u32, data_at as u32),
            (0x0110, 2, model.len() as u32, (data_at + make.len()) as u32),
            (0x0112, 3, 1, u32::from(orientation)),
            (0x8769, 4, 1, exif_ifd as u32),
            (0x8825, 4, 1, gps_ifd as u32),
        ] {
            le16(&mut d, tag);
            le16(&mut d, kind);
            le32(&mut d, count);
            le32(&mut d, value);
        }
        le32(&mut d, 0);
        d.extend_from_slice(make);
        d.extend_from_slice(model);
        // Exif IFD: exposure 1/250 (rational, out of line), f/2.8 (out of
        // line), ISO 400, flash fired.
        let rationals_at = exif_ifd + 2 + 4 * 12 + 4;
        le16(&mut d, 4);
        for (tag, kind, count, value) in [
            (0x829Au16, 5u16, 1u32, rationals_at as u32),
            (0x829D, 5, 1, (rationals_at + 8) as u32),
            (0x8827, 3, 1, 400),
            (0x9209, 3, 1, 1),
        ] {
            le16(&mut d, tag);
            le16(&mut d, kind);
            le32(&mut d, count);
            le32(&mut d, value);
        }
        le32(&mut d, 0);
        le32(&mut d, 1);
        le32(&mut d, 250);
        le32(&mut d, 28);
        le32(&mut d, 10);
        // GPS IFD: 52°30'0" N, 13°24'0" E.
        let gps_data = gps_ifd + 2 + 4 * 12 + 4;
        le16(&mut d, 4);
        for (tag, kind, count, value) in [
            (1u16, 2u16, 2u32, u32::from_le_bytes(*b"N\0\0\0")),
            (2, 5, 3, gps_data as u32),
            (3, 2, 2, u32::from_le_bytes(*b"E\0\0\0")),
            (4, 5, 3, (gps_data + 24) as u32),
        ] {
            le16(&mut d, tag);
            le16(&mut d, kind);
            le32(&mut d, count);
            le32(&mut d, value);
        }
        le32(&mut d, 0);
        for (n, den) in [(52, 1), (30, 1), (0, 1), (13, 1), (24, 1), (0, 1)] {
            le32(&mut d, n);
            le32(&mut d, den);
        }
        d
    }

    #[test]
    fn parses_sample() {
        let m = parse(&sample_exif(6));
        assert_eq!(m.make.as_deref(), Some("Pinkcam"));
        assert_eq!(m.model.as_deref(), Some("Star 1"));
        assert_eq!(m.orientation, Some(Orientation::Rotate90));
        assert_eq!(m.exposure_time, Some(1.0 / 250.0));
        assert_eq!(m.f_number, Some(2.8));
        assert_eq!(m.iso, Some(400));
        assert_eq!(m.flash_fired, Some(true));
        let (lat, lon) = m.gps.unwrap_or_default();
        assert!((lat - 52.5).abs() < 1e-9 && (lon - 13.4).abs() < 1e-9);
        let mut prefixed = b"Exif\0\0".to_vec();
        prefixed.extend(sample_exif(1));
        assert_eq!(parse(&prefixed).orientation, Some(Orientation::Normal));
    }

    #[test]
    fn hostile_data_is_harmless() {
        assert_eq!(parse(b""), Metadata::default());
        assert_eq!(parse(b"II*\0\xff\xff\xff\xff"), Metadata::default());
        // Truncations and every single-byte corruption must not panic.
        let good = sample_exif(3);
        for len in 0..good.len() {
            let _ = parse(&good[..len]);
        }
        for i in 0..good.len() {
            let mut bad = good.clone();
            bad[i] ^= 0xFF;
            let _ = parse(&bad);
        }
        // IFD pointing at itself.
        let mut d = b"II*\0\x08\0\0\0\x01\0\x69\x87\x04\0\x01\0\0\0\x08\0\0\0\0\0\0\0".to_vec();
        d.extend_from_slice(&[0; 8]);
        let _ = parse(&d);
    }

    fn minimal_jpeg(with_exif: Option<Vec<u8>>) -> Vec<u8> {
        let mut j = vec![0xFF, 0xD8];
        // APP0 JFIF
        j.extend_from_slice(&[0xFF, 0xE0, 0, 16]);
        j.extend_from_slice(b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
        if let Some(exif) = with_exif {
            j.extend_from_slice(&[0xFF, 0xE1]);
            j.extend_from_slice(&((exif.len() + 8) as u16).to_be_bytes());
            j.extend_from_slice(b"Exif\0\0");
            j.extend_from_slice(&exif);
        }
        // SOS and fake data, EOI
        j.extend_from_slice(&[0xFF, 0xDA, 0, 2, 1, 2, 3, 0xFF, 0xD9]);
        j
    }

    #[test]
    fn edits_orientation_in_place() {
        let jpeg = minimal_jpeg(Some(sample_exif(1)));
        let OrientationEdit::Done(out) = set_jpeg_orientation(&jpeg, Orientation::Rotate270) else {
            panic!("not edited");
        };
        assert_eq!(out.len(), jpeg.len());
        let m = parse(jpeg_exif(&out).unwrap_or_default());
        assert_eq!(m.orientation, Some(Orientation::Rotate270));
        // Everything but the two bytes is untouched, including the scan.
        let diff = out.iter().zip(&jpeg).filter(|(a, b)| a != b).count();
        assert_eq!(diff, 1);
        assert!(out.ends_with(&[0xFF, 0xDA, 0, 2, 1, 2, 3, 0xFF, 0xD9]));
    }

    #[test]
    fn inserts_exif_when_missing() {
        let jpeg = minimal_jpeg(None);
        let OrientationEdit::Done(out) = set_jpeg_orientation(&jpeg, Orientation::FlipHorizontal)
        else {
            panic!("not edited");
        };
        // JFIF stays the first segment.
        assert_eq!(&out[2..4], &[0xFF, 0xE0]);
        let m = parse(jpeg_exif(&out).unwrap_or_default());
        assert_eq!(m.orientation, Some(Orientation::FlipHorizontal));
        assert!(out.ends_with(&jpeg[20..]));
        assert_eq!(
            set_jpeg_orientation(b"\x89PNG", Orientation::Normal),
            OrientationEdit::NotJpeg
        );
        // EXIF without an orientation tag is reported, not rewritten.
        let mut no_tag = b"MM\0*\0\0\0\x08\0\0".to_vec();
        no_tag.extend_from_slice(&[0; 4]);
        assert_eq!(
            set_jpeg_orientation(&minimal_jpeg(Some(no_tag)), Orientation::Normal),
            OrientationEdit::NoTag
        );
    }
}
