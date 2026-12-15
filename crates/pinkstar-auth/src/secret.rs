// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! A byte buffer for passwords and other answers to hidden prompts.
//!
//! The buffer is overwritten when it is dropped (through `zeroize`, which uses
//! volatile writes and a compiler fence so the wipe is not optimised away).
//! `Debug` and `Display` never show the content, there is no `Clone`, and the
//! only way to the bytes is an explicit borrow. Conversions from `String`
//! take ownership and wipe the original allocation.

use std::fmt;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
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

impl<'de> Deserialize<'de> for Secret {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct SecretVisitor;
        impl<'de> Visitor<'de> for SecretVisitor {
            type Value = Secret;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a string")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Secret, E> {
                if v.len() > MAX_SECRET_LEN {
                    return Err(E::custom("secret too long"));
                }
                Ok(Secret::from_bytes(v.as_bytes()))
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<Secret, E> {
                if v.len() > MAX_SECRET_LEN {
                    let mut v = v;
                    v.zeroize();
                    return Err(E::custom("secret too long"));
                }
                Ok(Secret::from_string(v))
            }
        }
        deserializer.deserialize_str(SecretVisitor)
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

    #[test]
    fn serde_round_trip() {
        let s = Secret::from("pa\"ss");
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(json, "\"pa\\\"ss\"");
        let back: Secret = serde_json::from_str(&json).unwrap();
        assert_eq!(back.expose(), b"pa\"ss");
    }

    #[test]
    fn deserialize_rejects_huge_input() {
        let big = format!("\"{}\"", "x".repeat(MAX_SECRET_LEN + 1));
        assert!(serde_json::from_str::<Secret>(&big).is_err());
    }

    #[test]
    fn clear_empties() {
        let mut s = Secret::from("abc");
        s.clear();
        assert!(s.is_empty());
    }
}
