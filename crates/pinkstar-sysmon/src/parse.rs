// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Allocation-free helpers for the whitespace-separated number formats of
//! `/proc`.

/// Parses an unsigned decimal number, ignoring surrounding whitespace.
pub(crate) fn u64_of(s: &[u8]) -> Option<u64> {
    let s = trim(s);
    if s.is_empty() {
        return None;
    }
    let mut v: u64 = 0;
    for &b in s {
        if !b.is_ascii_digit() {
            return None;
        }
        v = v.checked_mul(10)?.checked_add(u64::from(b - b'0'))?;
    }
    Some(v)
}

/// Parses a signed decimal number.
pub(crate) fn i64_of(s: &[u8]) -> Option<i64> {
    let s = trim(s);
    match s.split_first() {
        Some((b'-', rest)) => u64_of(rest).and_then(|v| i64::try_from(v).ok()).map(|v| -v),
        _ => u64_of(s).and_then(|v| i64::try_from(v).ok()),
    }
}

/// Trims ASCII whitespace on both ends.
pub(crate) fn trim(mut s: &[u8]) -> &[u8] {
    while let Some((first, rest)) = s.split_first() {
        if first.is_ascii_whitespace() {
            s = rest;
        } else {
            break;
        }
    }
    while let Some((last, rest)) = s.split_last() {
        if last.is_ascii_whitespace() {
            s = rest;
        } else {
            break;
        }
    }
    s
}

/// Splits on runs of ASCII whitespace.
pub(crate) fn fields(s: &[u8]) -> impl Iterator<Item = &[u8]> {
    s.split(|b| b.is_ascii_whitespace())
        .filter(|f| !f.is_empty())
}

/// Iterates the lines of a buffer.
pub(crate) fn lines(s: &[u8]) -> impl Iterator<Item = &[u8]> {
    s.split(|&b| b == b'\n').filter(|l| !l.is_empty())
}

/// Looks up `Key:   value kB` style lines (meminfo, status) and returns the
/// first number after the key.
pub(crate) fn keyed_number(buf: &[u8], key: &[u8]) -> Option<u64> {
    for line in lines(buf) {
        if let Some(rest) = line.strip_prefix(key) {
            if let Some(rest) = rest.strip_prefix(b":") {
                return fields(rest).next().and_then(u64_of);
            }
        }
    }
    None
}

/// Copies `bytes` into `dst` as lossy UTF-8, reusing its allocation.
pub(crate) fn set_string(dst: &mut String, bytes: &[u8]) {
    dst.clear();
    match std::str::from_utf8(bytes) {
        Ok(s) => dst.push_str(s),
        Err(_) => dst.push_str(&String::from_utf8_lossy(bytes)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!(u64_of(b" 42\n"), Some(42));
        assert_eq!(u64_of(b""), None);
        assert_eq!(u64_of(b"4x"), None);
        assert_eq!(u64_of(b"99999999999999999999999"), None);
        assert_eq!(i64_of(b"-20"), Some(-20));
        assert_eq!(i64_of(b"19"), Some(19));
    }

    #[test]
    fn keyed() {
        let buf = b"MemTotal:       16000 kB\nMemFree: 12 kB\nSwapTotal:   0 kB\n";
        assert_eq!(keyed_number(buf, b"MemTotal"), Some(16000));
        assert_eq!(keyed_number(buf, b"MemFree"), Some(12));
        assert_eq!(keyed_number(buf, b"Mem"), None);
        assert_eq!(keyed_number(buf, b"Cached"), None);
    }

    #[test]
    fn strings_reuse() {
        let mut s = String::with_capacity(64);
        set_string(&mut s, b"bash");
        assert_eq!(s, "bash");
        set_string(&mut s, b"\xffx");
        assert_eq!(s, "\u{fffd}x");
    }
}
