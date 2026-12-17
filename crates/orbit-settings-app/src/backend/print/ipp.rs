// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The Internet Printing Protocol as far as the settings need it: building
//! requests, reading answers (RFC 8010) and sending them to the print
//! service over its local socket.

use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::os::unix::net::UnixStream;
use std::time::Duration;

const SOCKET: &str = "/run/cups/cups.sock";
const TIMEOUT: Duration = Duration::from_secs(15);
/// A printer answers at once or not at all.
const PRINTER_TIMEOUT: Duration = Duration::from_secs(4);
/// More than any honest answer has; the list of drivers is the longest.
const LARGEST: usize = 32 << 20;

const OPERATION: u8 = 0x01;
const END: u8 = 0x03;
const FIRST_VALUE: u8 = 0x10;
const INTEGER: u8 = 0x21;
const BOOLEAN: u8 = 0x22;
const ENUM: u8 = 0x23;
const TEXT_WITH_LANGUAGE: u8 = 0x35;
const NAME_WITH_LANGUAGE: u8 = 0x36;
const NAME: u8 = 0x42;
const KEYWORD: u8 = 0x44;
const URI: u8 = 0x45;
const CHARSET: u8 = 0x47;
const LANGUAGE: u8 = 0x48;
const MIME: u8 = 0x49;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Number(i32),
    Bool(bool),
    Text(String),
}

/// One printer or job of an answer: its attributes by name.
pub type Group = BTreeMap<String, Vec<Value>>;

/// The first value of `name` as text.
pub fn text(group: &Group, name: &str) -> String {
    match group.get(name).and_then(|v| v.first()) {
        Some(Value::Text(t)) => t.clone(),
        _ => String::new(),
    }
}

/// All values of `name` as texts.
pub fn texts(group: &Group, name: &str) -> Vec<String> {
    let values = group.get(name).into_iter().flatten();
    values
        .filter_map(|v| match v {
            Value::Text(t) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

pub fn number(group: &Group, name: &str) -> Option<i32> {
    match group.get(name).and_then(|v| v.first()) {
        Some(Value::Number(n)) => Some(*n),
        _ => None,
    }
}

/// A request under construction.
pub struct Request {
    bytes: Vec<u8>,
}

impl Request {
    /// A request for `operation`; texts of the answer come in English.
    pub fn new(operation: u16) -> Self {
        Self::version(operation, [2, 0])
    }

    /// The same in an older version of the protocol.
    pub fn version(operation: u16, version: [u8; 2]) -> Self {
        let mut bytes = version.to_vec();
        bytes.extend(operation.to_be_bytes());
        bytes.extend(1u32.to_be_bytes());
        bytes.push(OPERATION);
        let mut r = Self { bytes };
        r.put(CHARSET, "attributes-charset", b"utf-8");
        r.put(LANGUAGE, "attributes-natural-language", b"en");
        r
    }

    fn put(&mut self, tag: u8, name: &str, value: &[u8]) {
        let length = |n: usize| (n as u16).to_be_bytes();
        self.bytes.push(tag);
        self.bytes.extend(length(name.len()));
        self.bytes.extend(name.as_bytes());
        self.bytes.extend(length(value.len()));
        self.bytes.extend(value);
    }

    pub fn uri(mut self, name: &str, value: &str) -> Self {
        self.put(URI, name, value.as_bytes());
        self
    }

    pub fn name(mut self, name: &str, value: &str) -> Self {
        self.put(NAME, name, value.as_bytes());
        self
    }

    pub fn mime(mut self, name: &str, value: &str) -> Self {
        self.put(MIME, name, value.as_bytes());
        self
    }

    /// One attribute with several keywords.
    pub fn keywords(mut self, name: &str, values: &[&str]) -> Self {
        for (i, value) in values.iter().enumerate() {
            let name = if i == 0 { name } else { "" };
            self.put(KEYWORD, name, value.as_bytes());
        }
        self
    }

    fn finish(mut self, document: &[u8]) -> Vec<u8> {
        self.bytes.push(END);
        self.bytes.extend(document);
        self.bytes
    }
}

/// An answer: the status code and the groups after the first.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Answer {
    pub status: u16,
    pub groups: Vec<Group>,
}

impl Answer {
    pub fn ok(&self) -> bool {
        self.status < 0x0100
    }
}

/// The text of a value that names its language: two lengths with what they
/// count.
fn without_language(raw: &[u8]) -> Option<&[u8]> {
    let (length, rest) = raw.split_first_chunk::<2>()?;
    let rest = rest.get(usize::from(u16::from_be_bytes(*length))..)?;
    let (length, rest) = rest.split_first_chunk::<2>()?;
    rest.get(..usize::from(u16::from_be_bytes(*length)))
}

fn parse(bytes: &[u8]) -> Option<Answer> {
    let mut at = 8;
    let take = |at: &mut usize, n: usize| -> Option<&[u8]> {
        let part = bytes.get(*at..at.checked_add(n)?)?;
        *at += n;
        Some(part)
    };
    let length = |at: &mut usize| -> Option<usize> {
        let b = take(at, 2)?;
        Some(usize::from(u16::from_be_bytes([b[0], b[1]])))
    };
    let mut answer = Answer {
        status: u16::from_be_bytes([*bytes.get(2)?, *bytes.get(3)?]),
        groups: Vec::new(),
    };
    let mut group: Option<(u8, Group)> = None;
    let mut last = String::new();
    loop {
        let tag = *take(&mut at, 1)?.first()?;
        if tag < FIRST_VALUE {
            if let Some((kind, done)) = group.take() {
                if kind != OPERATION {
                    answer.groups.push(done);
                }
            }
            if tag == END {
                return Some(answer);
            }
            group = Some((tag, Group::new()));
            continue;
        }
        let n = length(&mut at)?;
        let name = take(&mut at, n)?;
        if !name.is_empty() {
            last = String::from_utf8_lossy(name).into_owned();
        }
        let n = length(&mut at)?;
        let raw = take(&mut at, n)?;
        let value = match (tag, raw) {
            (INTEGER | ENUM, [a, b, c, d]) => Value::Number(i32::from_be_bytes([*a, *b, *c, *d])),
            (BOOLEAN, [b]) => Value::Bool(*b != 0),
            // A text with its language in front.
            (TEXT_WITH_LANGUAGE | NAME_WITH_LANGUAGE, raw) => {
                Value::Text(String::from_utf8_lossy(without_language(raw)?).into_owned())
            }
            // Names and texts; structures nobody asks for end up here, too.
            _ => Value::Text(String::from_utf8_lossy(raw).into_owned()),
        };
        if let Some((_, g)) = &mut group {
            g.entry(last.clone()).or_default().push(value);
        }
    }
}

/// The body of an HTTP answer, whole or in chunks.
fn body(mut answer: &[u8]) -> Option<Vec<u8>> {
    loop {
        let end = answer.windows(4).position(|w| w == b"\r\n\r\n")?;
        let head = String::from_utf8_lossy(&answer[..end]).to_ascii_lowercase();
        let rest = &answer[end + 4..];
        // "100 Continue" comes before the real one.
        if head.starts_with("http/1.1 100") {
            answer = rest;
            continue;
        }
        if !head.contains(" 200 ") {
            return None;
        }
        if !head.contains("transfer-encoding: chunked") {
            return Some(rest.to_vec());
        }
        let mut out = Vec::new();
        let mut rest = rest;
        loop {
            let line = rest.windows(2).position(|w| w == b"\r\n")?;
            let size = std::str::from_utf8(&rest[..line]).ok()?;
            let size = usize::from_str_radix(size.split(';').next()?.trim(), 16).ok()?;
            if size == 0 {
                return Some(out);
            }
            let start = line + 2;
            out.extend(rest.get(start..start + size)?);
            rest = rest.get(start + size + 2..)?;
        }
    }
}

/// Sends `request` with `document` to the print service.
pub fn send(path: &str, request: Request, document: &[u8]) -> io::Result<Answer> {
    let stream = UnixStream::connect(SOCKET)?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    exchange(stream, "localhost", path, &request.finish(document))
}

/// Sends `request` to a printer itself.
pub fn send_over(
    stream: TcpStream,
    host: &str,
    path: &str,
    request: Request,
) -> io::Result<Answer> {
    stream.set_read_timeout(Some(PRINTER_TIMEOUT))?;
    stream.set_write_timeout(Some(PRINTER_TIMEOUT))?;
    exchange(stream, host, path, &request.finish(b""))
}

fn exchange(
    mut stream: impl Read + Write,
    host: &str,
    path: &str,
    message: &[u8],
) -> io::Result<Answer> {
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/ipp\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n",
        message.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(message)?;
    let mut answer = Vec::new();
    let mut part = [0u8; 4096];
    loop {
        match stream.read(&mut part) {
            Ok(0) => break,
            Ok(n) => answer.extend(&part[..n]),
            // Old printers forget to hang up after a whole answer.
            Err(_) if !answer.is_empty() => break,
            Err(e) => return Err(e),
        }
        if answer.len() > LARGEST {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    body(&answer)
        .and_then(|b| parse(&b))
        .ok_or_else(|| io::ErrorKind::InvalidData.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_and_answers_fit_together() {
        let bytes = Request::new(0x4002)
            .keywords("requested-attributes", &["printer-name", "printer-state"])
            .finish(b"");
        assert_eq!(&bytes[..8], &[2, 0, 0x40, 2, 0, 0, 0, 1]);
        assert_eq!(bytes.last(), Some(&END));

        // Status, then two printers.
        let mut answer = vec![2, 0, 0, 0, 0, 0, 0, 1, OPERATION];
        let mut put = |tag: u8, name: &str, value: &[u8]| {
            let mut r = Request { bytes: Vec::new() };
            r.put(tag, name, value);
            answer.extend(r.bytes);
        };
        put(CHARSET, "attributes-charset", b"utf-8");
        answer.push(4);
        let mut put = |tag: u8, name: &str, value: &[u8]| {
            let mut r = Request { bytes: Vec::new() };
            r.put(tag, name, value);
            answer.extend(r.bytes);
        };
        put(NAME, "printer-name", b"Buero");
        put(ENUM, "printer-state", &3i32.to_be_bytes());
        put(KEYWORD, "printer-state-reasons", b"none");
        put(KEYWORD, "", b"paused");
        answer.push(4);
        answer.push(END);
        let answer = parse(&answer).unwrap_or_default();
        assert!(answer.ok());
        assert_eq!(answer.groups.len(), 2);
        assert_eq!(text(&answer.groups[0], "printer-name"), "Buero");
        assert_eq!(number(&answer.groups[0], "printer-state"), Some(3));
        assert_eq!(answer.groups[0]["printer-state-reasons"].len(), 2);
    }

    #[test]
    fn texts_lose_their_language() {
        assert_eq!(
            without_language(b"\0\x05en-us\0\x05Laser"),
            Some(&b"Laser"[..])
        );
        assert_eq!(without_language(b"\0\x09en"), None);
    }

    #[test]
    fn broken_answers_are_refused() {
        assert_eq!(parse(&[2, 0, 0, 0]), None);
        assert_eq!(parse(&[2, 0, 0, 0, 0, 0, 0, 1, 1, 0x42, 0, 9, 1]), None);
    }

    #[test]
    fn chunks_are_put_together() {
        let whole = b"HTTP/1.1 200 OK\r\nX: y\r\n\r\nabc";
        assert_eq!(body(whole).as_deref(), Some(&b"abc"[..]));
        let parts = b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nab\r\n1\r\nc\r\n0\r\n\r\n";
        assert_eq!(body(parts).as_deref(), Some(&b"abc"[..]));
        assert_eq!(body(b"HTTP/1.1 401 Unauthorized\r\n\r\n"), None);
    }
}
