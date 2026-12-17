// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `file://` URIs and percent-encoding as freedesktop specs use them.
//!
//! The set of characters left unescaped matches what GLib produces for file
//! URIs. That matters beyond aesthetics: the Thumbnail Managing Standard keys
//! its cache on the MD5 of the URI, so a different escaping would miss
//! thumbnails that other programs already created.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

fn keep_in_path(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(
            b,
            b'-' | b'_'
                | b'.'
                | b'!'
                | b'~'
                | b'*'
                | b'\''
                | b'('
                | b')'
                | b'/'
                | b'$'
                | b'&'
                | b'+'
                | b','
                | b'='
                | b':'
                | b'@'
        )
}

/// Percent-encodes bytes, keeping the characters allowed in a URI path.
pub fn encode_path_bytes(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        if keep_in_path(b) {
            out.push(char::from(b));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(b >> 4)]));
            out.push(char::from(HEX[usize::from(b & 0x0f)]));
        }
    }
    out
}

/// Decodes `%XX` sequences. Returns `None` on a malformed escape.
pub fn percent_decode(s: &str) -> Option<Vec<u8>> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hi = bytes.get(i + 1).and_then(|c| char::from(*c).to_digit(16))?;
            let lo = bytes.get(i + 2).and_then(|c| char::from(*c).to_digit(16))?;
            out.push(u8::try_from(hi * 16 + lo).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Some(out)
}

/// `file://` URI of an absolute path. Relative paths are rejected because a
/// URI without a base is meaningless.
pub fn path_to_uri(path: &Path) -> Option<String> {
    if !path.is_absolute() {
        return None;
    }
    Some(format!(
        "file://{}",
        encode_path_bytes(path.as_os_str().as_bytes())
    ))
}

/// Local path of a `file://` URI (with empty or `localhost` host).
pub fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    // Query and fragment are not part of a file path.
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let bytes = percent_decode(rest)?;
    if bytes.contains(&0) {
        return None;
    }
    Some(PathBuf::from(OsStr::from_bytes(&bytes)))
}

/// True if the string looks like a URI with a scheme (`scheme:...`).
pub fn has_scheme(s: &str) -> bool {
    match s.split_once(':') {
        Some((scheme, _)) => {
            let mut chars = scheme.chars();
            chars.next().is_some_and(|c| c.is_ascii_alphabetic())
                && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        }
        None => false,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn matches_glib_escaping() {
        let p = Path::new("/a b/ä!$&'()*+,;=:@~#?%[]");
        assert_eq!(
            path_to_uri(p).unwrap(),
            "file:///a%20b/%C3%A4!$&'()*+,%3B=:@~%23%3F%25%5B%5D"
        );
        assert_eq!(uri_to_path(&path_to_uri(p).unwrap()).unwrap(), p);
    }

    #[test]
    fn decode_edge_cases() {
        assert_eq!(
            uri_to_path("file://localhost/x%2Fy").unwrap(),
            Path::new("/x/y")
        );
        assert!(uri_to_path("file://host/x").is_none());
        assert!(uri_to_path("file:///a%zz").is_none());
        assert!(uri_to_path("file:///a%00").is_none());
        assert!(uri_to_path("http://x/y").is_none());
        assert!(path_to_uri(Path::new("rel")).is_none());
        assert!(has_scheme("sftp://h/x"));
        assert!(!has_scheme("/tmp/a:b"));
        assert!(!has_scheme("1x:y"));
    }
}
