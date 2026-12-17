// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The data of the Media Transfer Protocol (PTP, ISO 15740, with the
//! extensions of Microsoft and Android): containers, texts, descriptions
//! of storages and objects.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const HEADER: usize = 12;

pub mod op {
    pub const DEVICE_INFO: u16 = 0x1001;
    pub const OPEN_SESSION: u16 = 0x1002;
    pub const CLOSE_SESSION: u16 = 0x1003;
    pub const STORAGE_IDS: u16 = 0x1004;
    pub const STORAGE_INFO: u16 = 0x1005;
    pub const OBJECT_HANDLES: u16 = 0x1007;
    pub const OBJECT_INFO: u16 = 0x1008;
    pub const DELETE: u16 = 0x100B;
    pub const SEND_INFO: u16 = 0x100C;
    pub const SEND: u16 = 0x100D;
    pub const MOVE: u16 = 0x1019;
    pub const PARTIAL: u16 = 0x101B;
    pub const PROPERTY: u16 = 0x9803;
    pub const SET_PROPERTY: u16 = 0x9804;
    pub const PROPERTY_LIST: u16 = 0x9805;
    /// With an offset of 64 bits, an extension of Android.
    pub const PARTIAL_64: u16 = 0x95C1;
}

pub mod prop {
    pub const STORAGE: u16 = 0xDC01;
    pub const FORMAT: u16 = 0xDC02;
    pub const SIZE: u16 = 0xDC04;
    pub const NAME: u16 = 0xDC07;
    pub const MODIFIED: u16 = 0xDC09;
    pub const PARENT: u16 = 0xDC0B;
}

pub mod answer {
    pub const OK: u16 = 0x2001;
    pub const SESSION_NOT_OPEN: u16 = 0x2003;
    pub const BAD_HANDLE: u16 = 0x2009;
    pub const FULL: u16 = 0x200C;
    pub const PROTECTED: u16 = 0x200D;
    pub const READ_ONLY: u16 = 0x200E;
    pub const DENIED: u16 = 0x200F;
    pub const BUSY: u16 = 0x2019;
    pub const SESSION_OPEN: u16 = 0x201E;
}

/// Objects that are folders.
pub const FOLDER: u16 = 0x3001;
pub const PLAIN: u16 = 0x3000;
/// "No folder", for what lies at the top of a storage.
pub const TOP: u32 = 0xFFFF_FFFF;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Command = 1,
    Data = 2,
    Response = 3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub length: u32,
    pub kind: u16,
    pub code: u16,
    pub transaction: u32,
}

impl Header {
    pub fn read(bytes: &[u8]) -> Option<Self> {
        let mut r = Reader::new(bytes);
        Some(Self {
            length: r.u32()?,
            kind: r.u16()?,
            code: r.u16()?,
            transaction: r.u32()?,
        })
    }

    pub fn write(kind: Kind, code: u16, transaction: u32, payload: u64) -> Vec<u8> {
        // What does not fit into 32 bits is said to be endless.
        let length = u32::try_from(payload + HEADER as u64).unwrap_or(u32::MAX);
        let mut out = length.to_le_bytes().to_vec();
        out.extend((kind as u16).to_le_bytes());
        out.extend(code.to_le_bytes());
        out.extend(transaction.to_le_bytes());
        out
    }
}

pub struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { rest: bytes }
    }

    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (first, rest) = self.rest.split_first_chunk::<N>()?;
        self.rest = rest;
        Some(*first)
    }

    pub fn skip(&mut self, n: usize) -> Option<()> {
        self.rest = self.rest.get(n..)?;
        Some(())
    }

    pub fn u8(&mut self) -> Option<u8> {
        self.take::<1>().map(|[b]| b)
    }

    pub fn u16(&mut self) -> Option<u16> {
        self.take().map(u16::from_le_bytes)
    }

    pub fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_le_bytes)
    }

    pub fn u64(&mut self) -> Option<u64> {
        self.take().map(u64::from_le_bytes)
    }

    /// A count of characters, then UTF-16 with a zero at the end.
    pub fn text(&mut self) -> Option<String> {
        let n = usize::from(self.u8()?);
        let units: Vec<u16> = (0..n).map(|_| self.u16()).collect::<Option<_>>()?;
        let end = units.iter().position(|u| *u == 0).unwrap_or(units.len());
        Some(String::from_utf16_lossy(&units[..end]))
    }

    pub fn u16s(&mut self) -> Option<Vec<u16>> {
        let n = self.u32()? as usize;
        (0..n.min(1 << 16)).map(|_| self.u16()).collect()
    }

    pub fn u32s(&mut self) -> Option<Vec<u32>> {
        let n = self.u32()? as usize;
        (n <= self.rest.len() / 4).then_some(())?;
        (0..n).map(|_| self.u32()).collect()
    }
}

pub fn text(value: &str) -> Vec<u8> {
    // The count is one byte, the zero at the end included.
    let units: Vec<u16> = value.encode_utf16().take(254).collect();
    if units.is_empty() {
        return vec![0];
    }
    let mut out = vec![units.len() as u8 + 1];
    for u in units.into_iter().chain([0]) {
        out.extend(u.to_le_bytes());
    }
    out
}

/// `YYYYMMDDThhmmss`, perhaps with a fraction and a zone, which is taken
/// for the time here.
pub fn date(text: &str) -> Option<SystemTime> {
    let digits = |from: usize, to: usize| text.get(from..to)?.parse::<i64>().ok();
    let (y, m, d) = (digits(0, 4)?, digits(4, 6)?, digits(6, 8)?);
    (text.get(8..9)? == "T").then_some(())?;
    let (h, min, s) = (digits(9, 11)?, digits(11, 13)?, digits(13, 15)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || y < 1970 {
        return None;
    }
    // Days since 1970 (after Howard Hinnant).
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y / 400;
    let of_era = y - era * 400;
    let of_year = (153 * m + 2) / 5 + d - 1;
    let days = era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468;
    let local = days * 86_400 + h * 3600 + min * 60 + s;
    let utc =
        local - offset(text.get(15..).unwrap_or_default()).unwrap_or_else(|| local_offset(local));
    u64::try_from(utc)
        .ok()
        .map(|s| UNIX_EPOCH + Duration::from_secs(s))
}

/// Seconds a zone is ahead of UTC: `Z`, `+0200`; `None` if none is named.
fn offset(text: &str) -> Option<i64> {
    let zone = text.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    if zone == "Z" {
        return Some(0);
    }
    let sign = match zone.chars().next()? {
        '+' => 1,
        '-' => -1,
        _ => return None,
    };
    let n: i64 = zone.get(1..5)?.parse().ok()?;
    Some(sign * (n / 100 * 3600 + n % 100 * 60))
}

fn local_offset(local: i64) -> i64 {
    // SAFETY: `tm` is plain data that localtime_r fills; both pointers are
    // valid for the call.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&local, &mut tm).is_null() {
            return 0;
        }
        tm.tm_gmtoff
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DeviceInfo {
    pub operations: Vec<u16>,
    pub maker: String,
    pub model: String,
}

impl DeviceInfo {
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let mut r = Reader::new(bytes);
        r.skip(8)?; // versions
        r.text()?;
        r.u16()?;
        let operations = r.u16s()?;
        for _ in 0..4 {
            r.u16s()?; // events, properties, formats
        }
        Some(Self {
            operations,
            maker: r.text()?,
            model: r.text()?,
        })
    }

    pub fn can(&self, op: u16) -> bool {
        self.operations.contains(&op)
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct StorageInfo {
    pub size: u64,
    pub free: u64,
    pub writable: bool,
    pub name: String,
}

impl StorageInfo {
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let mut r = Reader::new(bytes);
        r.skip(4)?;
        let access = r.u16()?;
        let (size, free) = (r.u64()?, r.u64()?);
        r.u32()?;
        let description = r.text()?;
        let label = r.text().unwrap_or_default();
        Some(Self {
            size,
            free,
            writable: access == 0,
            name: if description.is_empty() {
                label
            } else {
                description
            },
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Object {
    pub handle: u32,
    pub storage: u32,
    pub name: String,
    pub folder: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

impl Object {
    /// From `GetObjectInfo`. A size of 32 bits says nothing about files of
    /// four gigabytes and more.
    pub fn parse(handle: u32, bytes: &[u8]) -> Option<Self> {
        let mut r = Reader::new(bytes);
        let storage = r.u32()?;
        let format = r.u16()?;
        r.u16()?;
        let size = u64::from(r.u32()?);
        r.skip(2 + 4 * 6 + 4 + 2 + 4 + 4)?;
        let name = r.text()?;
        let created = r.text().unwrap_or_default();
        let modified = r.text().unwrap_or_default();
        Some(Self {
            handle,
            storage,
            name,
            folder: format == FOLDER,
            size,
            modified: date(&modified).or_else(|| date(&created)),
        })
    }

    /// The dataset that announces a new object.
    pub fn announce(storage: u32, parent: u32, name: &str, size: u64, folder: bool) -> Vec<u8> {
        let mut out = storage.to_le_bytes().to_vec();
        out.extend(if folder { FOLDER } else { PLAIN }.to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out.extend(u32::try_from(size).unwrap_or(u32::MAX).to_le_bytes());
        out.extend([0; 2 + 4 * 6]);
        // At the top the parent is named by 0 here.
        out.extend(if parent == TOP { 0 } else { parent }.to_le_bytes());
        out.extend(u16::from(folder).to_le_bytes());
        out.extend([0; 8]);
        out.extend(text(name));
        out.extend([0; 3]);
        out
    }
}

/// The objects of a `GetObjectPropList`: lines of handle, property, type
/// and value.
pub fn objects(bytes: &[u8]) -> Option<Vec<(Object, u32)>> {
    let mut r = Reader::new(bytes);
    let count = r.u32()?;
    let mut out: Vec<(Object, u32)> = Vec::new();
    for _ in 0..count {
        let handle = r.u32()?;
        let property = r.u16()?;
        let value = Value::read(&mut r)?;
        if out.last().is_none_or(|(o, _)| o.handle != handle) {
            out.push((
                Object {
                    handle,
                    storage: 0,
                    name: String::new(),
                    folder: false,
                    size: 0,
                    modified: None,
                },
                0,
            ));
        }
        let (object, parent) = out.last_mut()?;
        match (property, value) {
            (prop::STORAGE, Value::Number(n)) => object.storage = n as u32,
            (prop::FORMAT, Value::Number(n)) => object.folder = n == u64::from(FOLDER),
            (prop::SIZE, Value::Number(n)) => object.size = n,
            (prop::NAME, Value::Text(t)) => object.name = t,
            (prop::MODIFIED, Value::Text(t)) => object.modified = date(&t),
            (prop::PARENT, Value::Number(n)) => *parent = n as u32,
            _ => {}
        }
    }
    Some(out)
}

enum Value {
    Number(u64),
    Text(String),
    Other,
}

impl Value {
    fn read(r: &mut Reader<'_>) -> Option<Self> {
        let kind = r.u16()?;
        let width = |k: u16| match k {
            1 | 2 => Some(1),
            3 | 4 => Some(2),
            5 | 6 => Some(4),
            7 | 8 => Some(8),
            9 | 10 => Some(16),
            _ => None,
        };
        Some(match kind {
            0xFFFF => Value::Text(r.text()?),
            1 | 2 => Value::Number(u64::from(r.u8()?)),
            3 | 4 => Value::Number(u64::from(r.u16()?)),
            5 | 6 => Value::Number(u64::from(r.u32()?)),
            7 | 8 => Value::Number(r.u64()?),
            k if k & 0x4000 != 0 => {
                let n = r.u32()? as usize;
                r.skip(n.checked_mul(width(k & 0xFFF)?)?)?;
                Value::Other
            }
            k => {
                r.skip(width(k)?)?;
                Value::Other
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_go_there_and_back() {
        for t in ["", "Grüße.txt", "日本"] {
            assert_eq!(Reader::new(&text(t)).text().as_deref(), Some(t));
        }
        assert_eq!(Reader::new(&[5, 0]).text(), None);
        assert_eq!(text(&"x".repeat(400)).len(), 1 + 255 * 2);
    }

    #[test]
    fn dates_with_a_zone() {
        let at = |s| Some(UNIX_EPOCH + Duration::from_secs(s));
        assert_eq!(date("20240229T120000Z"), at(1_709_208_000));
        assert_eq!(date("20240229T140000.0+0200"), at(1_709_208_000));
        assert_eq!(date("19700101T000000Z"), at(0));
        assert!(date("20240101T101010").is_some());
        for bad in ["", "20241301T000000Z", "2024", "20240101 000000"] {
            assert_eq!(date(bad), None, "{bad}");
        }
    }

    #[test]
    fn an_announced_object_reads_back() {
        let data = Object::announce(0x10001, TOP, "Bild.jpg", 5_000, false);
        let o = Object::parse(7, &data);
        assert_eq!(
            o,
            Some(Object {
                handle: 7,
                storage: 0x10001,
                name: "Bild.jpg".into(),
                folder: false,
                size: 5_000,
                modified: None,
            })
        );
        let folder = Object::parse(8, &Object::announce(1, 5, "Neu", 0, true));
        assert!(folder.is_some_and(|o| o.folder));
    }

    #[test]
    fn a_property_list_becomes_objects() {
        let mut data = 6u32.to_le_bytes().to_vec();
        let mut line = |handle: u32, property: u16, kind: u16, value: &[u8]| {
            data.extend(handle.to_le_bytes());
            data.extend(property.to_le_bytes());
            data.extend(kind.to_le_bytes());
            data.extend(value);
        };
        line(3, prop::NAME, 0xFFFF, &text("DCIM"));
        line(3, prop::FORMAT, 4, &FOLDER.to_le_bytes());
        line(3, 0xDC41, 10, &[0; 16]);
        line(9, prop::SIZE, 8, &6_000_000_000u64.to_le_bytes());
        line(9, prop::PARENT, 6, &3u32.to_le_bytes());
        line(9, prop::NAME, 0xFFFF, &text("Film.mp4"));
        let found = objects(&data).unwrap_or_default();
        assert_eq!(found.len(), 2);
        assert!(found[0].0.folder && found[0].0.name == "DCIM");
        assert_eq!((found[1].0.size, found[1].1), (6_000_000_000, 3));
        for n in 0..data.len() {
            assert_eq!(objects(&data[..n]), None);
        }
    }

    #[test]
    fn headers() {
        let h = Header::write(Kind::Command, op::DELETE, 5, 4);
        assert_eq!(
            Header::read(&h),
            Some(Header {
                length: 16,
                kind: 1,
                code: op::DELETE,
                transaction: 5
            })
        );
        let huge = Header::write(Kind::Data, op::SEND, 5, 5 << 30);
        assert_eq!(Header::read(&huge).map(|h| h.length), Some(u32::MAX));
    }
}
