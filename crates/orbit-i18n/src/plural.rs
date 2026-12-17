// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! The two forms of a text with a count.

/// Singular and plural of one catalog entry; equal for plain texts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Forms {
    pub one: &'static str,
    pub other: &'static str,
}

impl Forms {
    /// German and English both use the singular for exactly one.
    pub fn pick(&self, n: u64) -> &'static str {
        if n == 1 {
            self.one
        } else {
            self.other
        }
    }
}

/// [`Forms`] as read from a catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owned {
    pub one: String,
    pub other: String,
}

impl Owned {
    /// Keep the texts for the rest of the process.
    pub(crate) fn leak(self) -> Forms {
        let one: &'static str = Box::leak(self.one.into_boxed_str());
        let other: &'static str = if self.other == one {
            one
        } else {
            Box::leak(self.other.into_boxed_str())
        };
        Forms { one, other }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_is_singular() {
        let f = Forms {
            one: "Datei",
            other: "Dateien",
        };
        assert_eq!(f.pick(1), "Datei");
        assert_eq!(f.pick(0), "Dateien");
        assert_eq!(f.pick(2), "Dateien");
    }

    #[test]
    fn plain_texts_share_one_allocation() {
        let f = Owned {
            one: "x".into(),
            other: "x".into(),
        }
        .leak();
        assert!(std::ptr::eq(f.one, f.other));
    }
}
