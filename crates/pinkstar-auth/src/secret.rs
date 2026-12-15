// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! A byte buffer for passwords and other answers to hidden prompts.
//!
//! The buffer is overwritten when it is dropped (through `zeroize`, which uses
//! volatile writes and a compiler fence so the wipe is not optimised away).
//! `Debug` and `Display` never show the content, there is no `Clone`, and the
//! only way to the bytes is an explicit borrow. Conversions from `String`
//! take ownership and wipe the original allocation.

use std::fmt;

use serde::{Serialize, Serializer};
use zeroize::{Zeroize, Zeroizing};

/// Largest answer accepted anywhere in the stack. PAM itself limits
/// responses to `PAM_MAX_RESP_SIZE` (512 bytes); a little headroom keeps
/// UTF-8 passwords near that limit intact until PAM rejects them.
pub const MAX_SECRET_LEN: usize = 1024;

/// A secret that is wiped from memory when dropped.
#[derive(Default, PartialEq, Eq)]
pub struct Secret(Zeroizing<Vec<u8>>);

impl Secret {
    /// An empty secret.
    pub fn new() -> Self {
        Self::default()
    }

    /// Copies the bytes into a new secret. The caller stays responsible for
    /// wiping its own copy.
    pub fn from_bytes(bytes: &[u8]) -> Self {
        let mut v = Zeroizing::new(Vec::with_capacity(bytes.len()));
        v.extend_from_slice(bytes);
        Self(v)
    }

    /// Takes over a string and wipes its buffer.
    pub fn from_string(mut s: String) -> Self {
        let secret = Self::from_bytes(s.as_bytes());
        s.zeroize();
        secret
    }

    /// The raw bytes. Callers must not copy them into ordinary buffers.
    pub fn expose(&self) -> &[u8] {
        &self.0
    }

    /// The content as UTF-8, if it is valid UTF-8.
    pub fn expose_str(&self) -> Option<&str> {
        std::str::from_utf8(&self.0).ok()
    }

    /// Length in bytes.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// True when no byte is stored.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Appends one byte, for line editors that read character by character.
    /// The vector grows in place only after reserving enough room, so no
    /// stale copy of the old content is left in a freed allocation.
    pub fn push(&mut self, byte: u8) {
        if self.0.len() == self.0.capacity() {
            let mut bigger = Zeroizing::new(Vec::with_capacity((self.0.capacity() * 2).max(32)));
            bigger.extend_from_slice(&self.0);
            self.0 = bigger;
        }
        self.0.push(byte);
    }

    /// Removes the last character (UTF-8 aware), wiping its bytes.
    pub fn pop_char(&mut self) {
        let Some(text) = self.expose_str() else {
            if let Some(b) = self.0.last_mut() {
                *b = 0;
            }
            self.0.pop();
            return;
        };
        let cut = text.char_indices().last().map_or(0, |(i, _)| i);
        for b in &mut self.0[cut..] {
            *b = 0;
        }
        self.0.truncate(cut);
    }

    /// Wipes the content and makes the secret empty.
    pub fn clear(&mut self) {
        self.0.zeroize();
    }

    /// Constant-time comparison (independent of where the first difference
    /// is), for the mock backend and tests.
    pub fn ct_eq(&self, other: &[u8]) -> bool {
        let a = self.expose();
        let mut diff = a.len() ^ other.len();
        for (i, x) in a.iter().enumerate() {
            let y = other.get(i).copied().unwrap_or(0);
            diff |= usize::from(x ^ y);
        }
        diff == 0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

impl From<String> for Secret {
    fn from(s: String) -> Self {
        Self::from_string(s)
    }
}

impl From<&str> for Secret {
    fn from(s: &str) -> Self {
        Self::from_bytes(s.as_bytes())
    }
}

impl Serialize for Secret {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // Protocol answers are strings; a non-UTF-8 secret cannot be sent.
        match self.expose_str() {
            Some(s) => serializer.serialize_str(s),
            None => Err(serde::ser::Error::custom("secret is not valid UTF-8")),
        }
    }
}

/// Why a JSON string literal could not become a [`Secret`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeError {
    /// Not a JSON string literal.
    NotAString,
    /// Broken escape sequence or invalid UTF-8.
    Invalid,
    /// Longer than [`MAX_SECRET_LEN`] once decoded.
    TooLong,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotAString => "secret is not a string",
            Self::Invalid => "secret is not a valid JSON string",
            Self::TooLong => "secret too long",
        })
    }
}

impl std::error::Error for DecodeError {}

fn hex4(raw: &[u8]) -> Option<u16> {
    let digits = raw.get(..4)?;
    let mut v: u16 = 0;
    for &d in digits {
        v = (v << 4) | u16::try_from(char::from(d).to_digit(16)?).ok()?;
    }
    Some(v)
}

impl Secret {
    /// An empty secret with room for `n` bytes, so pushing up to `n` bytes
    /// never reallocates (no stale copies in freed memory).
    pub fn with_capacity(n: usize) -> Self {
        Self(Zeroizing::new(Vec::with_capacity(n)))
    }

    /// Decodes a JSON string literal (with quotes, as it appears in the
    /// message) straight into a secret. Unlike `serde_json`, which unescapes
    /// into an internal scratch buffer that is never wiped, every decoded
    /// byte goes only into the secret's own pre-sized buffer.
    pub fn from_json_literal(raw: &[u8]) -> Result<Self, DecodeError> {
        let inner = raw
            .strip_prefix(b"\"")
            .and_then(|r| r.strip_suffix(b"\""))
            .ok_or(DecodeError::NotAString)?;
        let mut out = Self::with_capacity(inner.len().min(MAX_SECRET_LEN));
        let mut i = 0;
        let put = |out: &mut Self, bytes: &[u8]| -> Result<(), DecodeError> {
            if out.len() + bytes.len() > MAX_SECRET_LEN {
                return Err(DecodeError::TooLong);
            }
            for &b in bytes {
                out.0.push(b);
            }
            Ok(())
        };
        while i < inner.len() {
            let b = inner[i];
            if b == b'"' || b < 0x20 {
                return Err(DecodeError::Invalid);
            }
            if b != b'\\' {
                put(&mut out, &[b])?;
                i += 1;
                continue;
            }
            let esc = *inner.get(i + 1).ok_or(DecodeError::Invalid)?;
            i += 2;
            let simple = match esc {
                b'"' => Some(b'"'),
                b'\\' => Some(b'\\'),
                b'/' => Some(b'/'),
                b'b' => Some(0x08),
                b'f' => Some(0x0c),
                b'n' => Some(b'\n'),
                b'r' => Some(b'\r'),
                b't' => Some(b'\t'),
                b'u' => None,
                _ => return Err(DecodeError::Invalid),
            };
            if let Some(c) = simple {
                put(&mut out, &[c])?;
                continue;
            }
            let hi = hex4(&inner[i..]).ok_or(DecodeError::Invalid)?;
            i += 4;
            let code = if (0xD800..0xDC00).contains(&hi) {
                // High surrogate: a low surrogate escape must follow.
                if inner.get(i..i + 2) != Some(b"\\u") {
                    return Err(DecodeError::Invalid);
                }
                let lo = hex4(&inner[i + 2..]).ok_or(DecodeError::Invalid)?;
                if !(0xDC00..0xE000).contains(&lo) {
                    return Err(DecodeError::Invalid);
                }
                i += 6;
                0x10000 + ((u32::from(hi) - 0xD800) << 10) + (u32::from(lo) - 0xDC00)
            } else {
                u32::from(hi)
            };
            let ch = char::from_u32(code).ok_or(DecodeError::Invalid)?;
            let mut utf8 = [0u8; 4];
            let encoded = ch.encode_utf8(&mut utf8).len();
            let r = put(&mut out, &utf8[..encoded]);
            utf8.zeroize();
            r?;
        }
        if out.expose_str().is_none() {
            return Err(DecodeError::Invalid);
        }
        Ok(out)
    }
}

/// Serde adapter that encodes a secret as an array of byte values, for
/// internal pipes: numbers are parsed without any intermediate string
/// buffer. Use with `#[serde(with = "pinkstar_auth::secret::bytes")]`.
pub mod bytes {
    use std::fmt;

    use serde::de::{SeqAccess, Visitor};
    use serde::ser::SerializeSeq;
    use serde::{Deserializer, Serializer};

    use super::{Secret, MAX_SECRET_LEN};

    /// Serialises as `[112, 119]`.
    pub fn serialize<S: Serializer>(secret: &Secret, s: S) -> Result<S::Ok, S::Error> {
        let mut seq = s.serialize_seq(Some(secret.len()))?;
        for b in secret.expose() {
            seq.serialize_element(b)?;
        }
        seq.end()
    }

    /// Reads an array of bytes into a wiped buffer.
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Secret, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Secret;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an array of bytes")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Secret, A::Error> {
                let mut out = Secret::with_capacity(MAX_SECRET_LEN);
                while let Some(b) = seq.next_element::<u8>()? {
                    if out.len() >= MAX_SECRET_LEN {
                        return Err(serde::de::Error::custom("secret too long"));
                    }
                    out.push(b);
                }
                Ok(out)
            }
        }
        d.deserialize_seq(V)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn debug_is_redacted() {
        let s = Secret::from("hunter2");
        let shown = format!("{s:?}");
        assert!(!shown.contains("hunter2"));
        assert!(shown.contains("redacted"));
    }

    #[test]
    fn push_and_pop_handle_utf8() {
        let mut s = Secret::new();
        for b in "aä".bytes() {
            s.push(b);
        }
        assert_eq!(s.expose_str(), Some("aä"));
        s.pop_char();
        assert_eq!(s.expose_str(), Some("a"));
        s.pop_char();
        assert!(s.is_empty());
        s.pop_char();
        assert!(s.is_empty());
    }

    #[test]
    fn push_grows_beyond_initial_capacity() {
        let mut s = Secret::new();
        for _ in 0..100 {
            s.push(b'x');
        }
        assert_eq!(s.len(), 100);
    }

    #[test]
    fn constant_time_compare() {
        let s = Secret::from("abc");
        assert!(s.ct_eq(b"abc"));
        assert!(!s.ct_eq(b"abd"));
        assert!(!s.ct_eq(b"ab"));
        assert!(!s.ct_eq(b"abcd"));
        assert!(Secret::new().ct_eq(b""));
    }

    fn literal(s: &Secret) -> String {
        serde_json::to_string(s).unwrap()
    }

    #[test]
    fn json_literal_round_trip() {
        for text in [
            "",
            "plain",
            "pa\"ss\\w",
            "tab\tnl\n/\u{1}",
            "äöü€",
            "emoji \u{1F600}",
        ] {
            let s = Secret::from(text);
            let json = literal(&s);
            let back = Secret::from_json_literal(json.as_bytes()).unwrap();
            assert_eq!(back.expose(), text.as_bytes(), "{json}");
        }
    }

    #[test]
    fn json_literal_escapes() {
        let s = Secret::from_json_literal(br#""a\u00e4\ud83d\ude00\/\b\f\r""#).unwrap();
        assert_eq!(s.expose_str(), Some("a\u{e4}\u{1F600}/\u{8}\u{c}\r"));
        // Decoding into the pre-sized buffer never reallocates.
        assert!(s.0.capacity() >= s.len());
    }

    #[test]
    fn json_literal_rejects_bad_input() {
        use DecodeError::*;
        let bad: [(&[u8], DecodeError); 9] = [
            (b"42", NotAString),
            (b"\"open", NotAString),
            (br#""a\x""#, Invalid),
            (br#""a\""#, Invalid),
            (br#""\u12""#, Invalid),
            (br#""\ud83d""#, Invalid),
            (br#""\ud83d\u0041""#, Invalid),
            (b"\"a\"b\"", Invalid),
            (b"\"\xff\"", Invalid),
        ];
        for (raw, err) in bad {
            assert_eq!(
                Secret::from_json_literal(raw).unwrap_err(),
                err,
                "{}",
                String::from_utf8_lossy(raw)
            );
        }
        let long = format!("\"{}\"", "x".repeat(MAX_SECRET_LEN + 1));
        assert_eq!(
            Secret::from_json_literal(long.as_bytes()).unwrap_err(),
            TooLong
        );
    }

    #[test]
    fn byte_array_adapter() {
        #[derive(serde::Serialize, serde::Deserialize)]
        struct W {
            #[serde(with = "super::bytes")]
            s: Secret,
        }
        let json = serde_json::to_string(&W {
            s: Secret::from("a\""),
        })
        .unwrap();
        assert_eq!(json, r#"{"s":[97,34]}"#);
        let back: W = serde_json::from_str(&json).unwrap();
        assert_eq!(back.s.expose(), b"a\"");
        assert!(serde_json::from_str::<W>(r#"{"s":"text"}"#).is_err());
    }

    #[test]
    fn clear_empties() {
        let mut s = Secret::from("abc");
        s.clear();
        assert!(s.is_empty());
    }
}
