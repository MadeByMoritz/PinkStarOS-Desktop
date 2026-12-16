// SPDX-License-Identifier: LicenseRef-MOL-1.0
//! `org.freedesktop.impl.portal.Settings`: the desktop's look for
//! applications.
//!
//! - `org.freedesktop.appearance`: `color-scheme` 1 (dark preferred, the
//!   desktop is dark by design), `accent-color` from
//!   `[appearance] accent` (pink by default), `contrast` 0 and
//!   `reduced-motion` from `[appearance] animations`.
//! - `org.gnome.desktop.interface`, which GTK and many other toolkits read
//!   through the portal: the fonts and cursor theme of the design,
//!   `text-scaling-factor` from `[appearance] font_scale`, `color-scheme`
//!   `prefer-dark`, `enable-animations`, the icon theme.
//!
//! Changes in `desktop.toml` are announced with `SettingChanged` for every
//! value that differs.

use std::collections::BTreeMap;

use pinkstar_settings::DesktopSettings;
use zbus::{OwnedVariant, Variant};

/// Namespace of the freedesktop.org appearance keys.
pub const APPEARANCE: &str = "org.freedesktop.appearance";
/// Namespace of the GNOME interface keys.
pub const GNOME_INTERFACE: &str = "org.gnome.desktop.interface";

/// Fonts and themes fixed by the design (docs/DESIGN.md).
const UI_FONT: &str = "Moritz Beat 10.5";
const MONO_FONT: &str = "Moritz Code 10.5";
const CURSOR_THEME: &str = "PinkStarOS";
const CURSOR_SIZE: i32 = 24;
const ICON_THEME: &str = "PinkStarOS";

/// One plain setting value; kept as data so tests and change detection can
/// compare without D-Bus types.
#[derive(Clone, Debug, PartialEq)]
pub enum SettingValue {
    /// `u`
    U32(u32),
    /// `i`
    I32(i32),
    /// `b`
    Bool(bool),
    /// `d`
    F64(f64),
    /// `s`
    Str(String),
    /// `(ddd)`
    Rgb(f64, f64, f64),
}

impl SettingValue {
    /// As a D-Bus value.
    pub fn to_variant(&self) -> Option<OwnedVariant> {
        let v: Variant<'_> = match self {
            Self::U32(v) => Variant::from(*v),
            Self::I32(v) => Variant::from(*v),
            Self::Bool(v) => Variant::from(*v),
            Self::F64(v) => Variant::from(*v),
            Self::Str(s) => Variant::from(s.as_str()),
            Self::Rgb(r, g, b) => Variant::from((*r, *g, *b)),
        };
        OwnedVariant::try_from(v).ok()
    }
}

/// All settings: namespace → key → value.
pub type SettingsTable = BTreeMap<&'static str, BTreeMap<&'static str, SettingValue>>;

/// The table for the given desktop settings.
pub fn table(s: &DesktopSettings) -> SettingsTable {
    let a = &s.appearance;
    let mut t = SettingsTable::new();
    let accent = SettingValue::Rgb(
        f64::from(a.accent.r) / 255.0,
        f64::from(a.accent.g) / 255.0,
        f64::from(a.accent.b) / 255.0,
    );
    t.insert(
        APPEARANCE,
        BTreeMap::from([
            ("color-scheme", SettingValue::U32(1)),
            ("accent-color", accent),
            ("contrast", SettingValue::U32(0)),
            (
                "reduced-motion",
                SettingValue::U32(u32::from(!a.animations)),
            ),
        ]),
    );
    t.insert(
        GNOME_INTERFACE,
        BTreeMap::from([
            ("color-scheme", SettingValue::Str("prefer-dark".into())),
            ("font-name", SettingValue::Str(UI_FONT.into())),
            ("document-font-name", SettingValue::Str(UI_FONT.into())),
            ("monospace-font-name", SettingValue::Str(MONO_FONT.into())),
            ("cursor-theme", SettingValue::Str(CURSOR_THEME.into())),
            ("cursor-size", SettingValue::I32(CURSOR_SIZE)),
            ("icon-theme", SettingValue::Str(ICON_THEME.into())),
            ("text-scaling-factor", SettingValue::F64(a.font_scale)),
            ("enable-animations", SettingValue::Bool(a.animations)),
        ]),
    );
    t
}

/// Whether a namespace matches a `ReadAll` pattern: equal, or a prefix
/// ending in `*`; the empty pattern matches all.
pub fn matches(pattern: &str, namespace: &str) -> bool {
    if pattern.is_empty() {
        return true;
    }
    match pattern.strip_suffix('*') {
        Some(prefix) => namespace.starts_with(prefix),
        None => pattern == namespace,
    }
}

/// Values that differ between two tables, as `(namespace, key, new)`.
pub fn changes(
    old: &SettingsTable,
    new: &SettingsTable,
) -> Vec<(&'static str, &'static str, SettingValue)> {
    let mut out = Vec::new();
    for (ns, keys) in new {
        for (key, value) in keys {
            if old.get(ns).and_then(|k| k.get(key)) != Some(value) {
                out.push((*ns, *key, value.clone()));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinkstar_settings::Rgb;

    #[test]
    fn defaults_are_dark_and_pink() {
        let t = table(&DesktopSettings::default());
        assert_eq!(t[APPEARANCE]["color-scheme"], SettingValue::U32(1));
        assert_eq!(
            t[APPEARANCE]["accent-color"],
            SettingValue::Rgb(1.0, 61.0 / 255.0, 129.0 / 255.0)
        );
        assert_eq!(t[APPEARANCE]["reduced-motion"], SettingValue::U32(0));
        assert_eq!(
            t[GNOME_INTERFACE]["font-name"],
            SettingValue::Str("Moritz Beat 10.5".into())
        );
        assert!(t
            .values()
            .flat_map(|k| k.values())
            .all(|v| v.to_variant().is_some()));
    }

    #[test]
    fn patterns() {
        assert!(matches("", APPEARANCE));
        assert!(matches("org.freedesktop.*", APPEARANCE));
        assert!(matches(APPEARANCE, APPEARANCE));
        assert!(!matches("org.gnome.*", APPEARANCE));
        assert!(!matches("org.freedesktop", APPEARANCE));
    }

    #[test]
    fn detects_changes() {
        let mut s = DesktopSettings::default();
        let old = table(&s);
        assert!(changes(&old, &table(&s)).is_empty());
        s.appearance.animations = false;
        s.appearance.accent = Rgb::new(0, 0, 255);
        let c = changes(&old, &table(&s));
        let keys: Vec<_> = c.iter().map(|(ns, k, _)| (*ns, *k)).collect();
        assert_eq!(
            keys,
            [
                (APPEARANCE, "accent-color"),
                (APPEARANCE, "reduced-motion"),
                (GNOME_INTERFACE, "enable-animations")
            ]
        );
    }
}
