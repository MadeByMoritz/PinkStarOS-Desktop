// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! Reading and building the `a{sv}` option and result dictionaries.

use std::collections::HashMap;

use zbus::{OwnedVariant, Variant};

/// Options of a portal call.
pub(crate) type Options = HashMap<String, OwnedVariant>;
/// Results of a portal call.
pub(crate) type Results = HashMap<String, OwnedVariant>;

/// Strips nested variants.
pub(crate) fn inner<'a, 'b>(v: &'a Variant<'b>) -> &'a Variant<'b> {
    match v {
        Variant::Variant(b) => inner(b),
        other => other,
    }
}

pub(crate) fn str_of(v: &Variant<'_>) -> Option<String> {
    match inner(v) {
        Variant::Str(s) => Some(s.as_str().to_owned()),
        Variant::ObjectPath(p) => Some(p.as_str().to_owned()),
        _ => None,
    }
}

pub(crate) fn bool_of(v: &Variant<'_>) -> Option<bool> {
    match inner(v) {
        Variant::Bool(b) => Some(*b),
        _ => None,
    }
}

pub(crate) fn u32_of(v: &Variant<'_>) -> Option<u32> {
    match inner(v) {
        Variant::U32(n) => Some(*n),
        Variant::U8(n) => Some(u32::from(*n)),
        Variant::U16(n) => Some(u32::from(*n)),
        Variant::I32(n) => u32::try_from(*n).ok(),
        _ => None,
    }
}

pub(crate) fn array<'a, 'b>(v: &'a Variant<'b>) -> &'a [Variant<'b>] {
    match inner(v) {
        Variant::Array(a) => a.inner(),
        _ => &[],
    }
}

pub(crate) fn fields<'a, 'b>(v: &'a Variant<'b>) -> &'a [Variant<'b>] {
    match inner(v) {
        Variant::Structure(s) => s.fields(),
        _ => &[],
    }
}

/// A byte string (`ay`), with the terminating NUL the portal convention
/// adds removed.
pub(crate) fn bytes_of(v: &Variant<'_>) -> Option<Vec<u8>> {
    match inner(v) {
        Variant::Array(_) => {
            let mut out: Vec<u8> = array(v)
                .iter()
                .filter_map(|b| match b {
                    Variant::U8(x) => Some(*x),
                    _ => None,
                })
                .collect();
            if out.last() == Some(&0) {
                out.pop();
            }
            Some(out)
        }
        _ => None,
    }
}

pub(crate) fn opt<'a>(o: &'a Options, key: &str) -> Option<&'a Variant<'static>> {
    o.get(key).map(|v| &**v)
}

/// Puts a value into a result dictionary; values that cannot be owned
/// (never the case for the plain types used here) are left out.
pub(crate) fn put<'a>(r: &mut Results, key: &str, v: impl Into<Variant<'a>>) {
    if let Ok(v) = OwnedVariant::try_from(v.into()) {
        r.insert(key.to_owned(), v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_values() {
        let v = Variant::from("x");
        assert_eq!(str_of(&v).as_deref(), Some("x"));
        let nested = Variant::Variant(Box::new(Variant::from(true)));
        assert_eq!(bool_of(&nested), Some(true));
        assert_eq!(u32_of(&Variant::from(5u32)), Some(5));
        assert_eq!(u32_of(&Variant::from(-1i32)), None);
        let b = Variant::from(vec![b'/', b'a', 0u8]);
        assert_eq!(bytes_of(&b), Some(b"/a".to_vec()));
        let mut r = Results::new();
        put(&mut r, "k", 7u32);
        assert_eq!(r.get("k").and_then(|v| u32_of(v)), Some(7));
    }
}
