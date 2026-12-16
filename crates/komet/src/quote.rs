// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Dropped files become shell-quoted paths.

use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// Quotes `bytes` for a POSIX shell. Plain names stay as they are; anything
/// else goes into single quotes, with `'` written as `'\''`.
pub fn shell_quote(bytes: &[u8]) -> Vec<u8> {
    let plain = !bytes.is_empty()
        && bytes.iter().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'/' | b'.' | b'_' | b'-' | b'+' | b',' | b':' | b'@' | b'%'
                )
        })
        && bytes[0] != b'-';
    if plain {
        return bytes.to_vec();
    }
    let mut out = Vec::with_capacity(bytes.len() + 2);
    out.push(b'\'');
    for &b in bytes {
        if b == b'\'' {
            out.extend_from_slice(b"'\\''");
        } else {
            out.push(b);
        }
    }
    out.push(b'\'');
    out
}

/// The paths of a `text/uri-list` (RFC 2483): one URI per line, `#` starts
/// a comment. URIs that are not local files are kept as text.
pub fn uri_list_items(list: &str) -> Vec<Vec<u8>> {
    list.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|uri| match pinkstar_xdg::uri::uri_to_path(uri) {
            Some(path) => path.as_os_str().as_bytes().to_vec(),
            None => uri.as_bytes().to_vec(),
        })
        .collect()
}

/// What to type for a drop: the quoted paths separated and followed by a
/// space, so several drops in a row form one argument list.
pub fn drop_text(mime: &str, data: &str) -> Vec<u8> {
    let items = if mime == "text/uri-list" {
        uri_list_items(data)
    } else {
        return data.as_bytes().to_vec();
    };
    let mut out = Vec::new();
    for item in items {
        out.extend(shell_quote(&item));
        out.push(b' ');
    }
    out
}

/// Quoted form of a path, for tests and callers that have a [`Path`].
pub fn quote_path(path: &Path) -> Vec<u8> {
    shell_quote(path.as_os_str().as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_paths_are_not_quoted() {
        assert_eq!(shell_quote(b"/home/a/b-c_d.txt"), b"/home/a/b-c_d.txt");
    }

    #[test]
    fn special_characters_are_quoted() {
        assert_eq!(shell_quote(b"a b"), b"'a b'");
        assert_eq!(shell_quote(b"it's"), b"'it'\\''s'");
        assert_eq!(shell_quote(b""), b"''");
        assert_eq!(shell_quote(b"-rf"), b"'-rf'");
        assert_eq!(shell_quote("größe$".as_bytes()), "'größe$'".as_bytes());
        assert_eq!(quote_path(Path::new("/a/$b")), b"'/a/$b'");
    }

    #[test]
    fn uri_lists_become_paths() {
        let list = "# Kommentar\r\nfile:///tmp/a%20b.txt\r\nfile:///tmp/c\r\n";
        assert_eq!(drop_text("text/uri-list", list), b"'/tmp/a b.txt' /tmp/c ");
        assert_eq!(drop_text("text/plain", "hallo"), b"hallo");
    }

    #[test]
    fn foreign_uris_stay_text() {
        assert_eq!(
            drop_text("text/uri-list", "https://example.org/a?b=c\n"),
            b"'https://example.org/a?b=c' "
        );
    }
}
